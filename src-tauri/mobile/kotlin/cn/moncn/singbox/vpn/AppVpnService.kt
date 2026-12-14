package cn.moncn.singbox.vpn

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.net.ProxyInfo
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import androidx.core.app.NotificationCompat
import cn.moncn.singbox.MainActivity
import cn.moncn.singbox.R
import io.nekohasekai.libbox.Libbox
import io.nekohasekai.libbox.Notification as LibboxNotification
import io.nekohasekai.libbox.RoutePrefixIterator
import io.nekohasekai.libbox.TunOptions
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicBoolean

class AppVpnService : android.net.VpnService() {
    private var vpnInterface: android.os.ParcelFileDescriptor? = null
    private val platform by lazy { PlatformInterfaceBridge(this, this) }
    val wifiManager: WifiManager? by lazy { getSystemService(WifiManager::class.java) }
    private val mainHandler = Handler(Looper.getMainLooper())
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /**
     * 关闭内核专用的作用域。
     *
     * 内核关闭（`closeService` 内含 `runtimeDebug.FreeOSMemory`）是阻塞调用，
     * 放在主线程会有 ANR 风险；同时它不能随着 [serviceScope] 一起被取消，
     * 否则 `stopSelf()` 触发的 `onDestroy()` 会把正在进行的关闭流程打断。
     */
    private val shutdownScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val isStarting = AtomicBoolean(false)

    /**
     * 本服务实例的代次。
     *
     * 用于识别「过期的异步动作」：服务销毁时排进队列的 `release()`
     * 可能晚于新一次连接的 `start()`，若不校验代次，
     * 刚起来的内核会被整个拆掉。
     */
    private var serviceEpoch: Long = 0

    /**
     * 本服务实例内的「启动代次」。
     *
     * 每次 \`startTunnel\` 与 \`stopTunnel\` 都会推进它。
     *
     * 用途：识别**已作废的启动**。「连接中 → 立刻断开」时，启动流程可能
     * 在断开之后才结束（内核启动是阻塞的 native 调用），它的回调若照常写
     * \`CONNECTED\`，就会出现 \`state=connected\` 而 \`kernel_running=false\`
     * 的自相矛盾状态。
     *
     * 注意：\`serviceEpoch\` 抓不到这种情况——它只在服务实例被重建时变化，
     * 而「同一实例内断开再连」不会换实例。
     */
    private val startGeneration = java.util.concurrent.atomic.AtomicLong(0)

    /** 最近一次准备好的运行配置，供内核发起重载时同步取用 */
    @Volatile
    private var preparedConfig: String? = null

    /** Rust 侧生成的配置文件路径（由 VpnPlugin 通过 Intent 传入） */
    @Volatile
    private var pendingConfigPath: String? = null

    override fun onBind(intent: Intent?): IBinder? {
        return super.onBind(intent)
    }

    /**
     * 用户在系统设置里撤销 VPN 授权（或另一个 VPN 应用接管）时由系统回调。
     *
     * 不处理的话：系统会拆掉 TUN，但 `VpnStateStore` 仍停在 CONNECTED、
     * Rust 也报 `kernel_running=true` —— 前端一直显示「已连接」，
     * 而设备流量已经不再经过代理。
     */
    override fun onRevoke() {
        Log.w(TAG, "vpn revoked by system, stopping tunnel")
        mainHandler.post { stopTunnel() }
        super.onRevoke()
    }

    override fun onCreate() {
        super.onCreate()
        Log.i(TAG, "onCreate")
        LibboxBootstrap.initialize(this)
        DefaultNetworkMonitor.initialize(this)
        serviceEpoch = SingBoxEngine.nextEpoch()
    }

    override fun onDestroy() {
        super.onDestroy()
        serviceScope.cancel()
        // 兜底：服务销毁时 TUN 必须关闭。
        //
        // `stopTunnel` 已经会关，但「连接中 → 断开」时迟到的 openTun 可能在
        // `stopTunnel` **之后**才把 vpnInterface 建起来（见 startTunnel 的回调），
        // 那时 stopTunnel 的 `vpnInterface?.close()` 关的是 null。
        // 这里再关一次，避免 ParcelFileDescriptor 泄漏、
        // 以及「内核已停但设备流量仍被导进一条无人读取的 TUN」。
        runCatching { vpnInterface?.close() }
            .onFailure { Log.w(TAG, "close tun on destroy failed", it) }
        vpnInterface = null
        // 兜底：服务被系统销毁时内核也必须关闭，否则下次无法重新启动 VPN。
        shutdownScope.launch {
            // 服务销毁 = 进程内不再需要内核，彻底释放命令服务。
            //
            // 代次守卫：若这期间已经有**新的服务实例**接管（用户断开后立刻
            // 重连），旧实例的 release 不能把新实例刚起来的内核拆掉。
            runCatching {
                SingBoxEngine.submit {
                    SingBoxEngine.releaseIfEpoch(serviceEpoch)
                }
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // 进程被系统回收后，`START_STICKY` 会以 **null intent** 重启服务。
        // 此时 `pendingConfigPath` 已经随进程消失，重建不了隧道——
        // 若继续跑，服务是个空壳，而 VpnStateStore 仍是 CONNECTED、
        // Rust 也报 kernel_running=true：状态与事实完全相反。
        if (intent == null) {
            Log.w(TAG, "service restarted without intent, stopping empty shell")
            stopSelf()
            return START_NOT_STICKY
        }
        Log.i(TAG, "onStartCommand: action=${intent.action}, startId=$startId")
        when (intent.action) {
            ACTION_START -> {
                pendingConfigPath = intent.getStringExtra(EXTRA_CONFIG_PATH)
                Log.i(TAG, "onStartCommand: config_path=$pendingConfigPath")
                startTunnel()
            }
            ACTION_STOP -> stopTunnel()
        }
        // 不用 START_STICKY：没有 intent 就恢复不了隧道，让用户手动重连，
        // 比留一个「显示已连接、实际不代理」的空壳诚实。
        return START_NOT_STICKY
    }

    private fun startTunnel() {
        // `onStartCommand` 是由 `startForegroundService` 拉起的：系统要求
        // 5 秒内调用 `startForeground()`，否则抛
        // `ForegroundServiceDidNotStartInTimeException` **直接杀进程**。
        //
        // 所以它必须排在所有守卫**之前**——守卫命中（重复点击连接、
        // 已经在连接中）时提前 return，恰恰是最容易漏掉它的路径。
        val notification = buildNotification(
            if (VpnStateStore.state == VpnState.CONNECTED) "已连接" else "连接中"
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }

        // 守卫用「内核实例在跑」而不是「命令服务在」——断开后命令服务会保留复用，
        // 用后者会导致内核已停却仍被判定为运行中，连接请求被静默丢弃。
        //
        // 但服务实例被系统重建时，`isCoreRunning` 反映的是**旧实例**的内核：
        // 旧 TUN 已随旧服务销毁，内核却还在跑。此时必须继续往下走，
        // 让 `SingBoxEngine.start` 用新实例的平台桥接重建。
        val coreBelongsToOlderInstance = SingBoxEngine.currentEpoch() != serviceEpoch
        if (
            vpnInterface != null ||
            (SingBoxEngine.isCoreRunning && !coreBelongsToOlderInstance) ||
            isStarting.get()
        ) {
            Log.i(
                TAG,
                "startTunnel: 守卫命中，跳过（vpnInterface=${vpnInterface != null}, " +
                    "coreRunning=${SingBoxEngine.isCoreRunning}, isStarting=${isStarting.get()})"
            )
            return
        }
        if (!isStarting.compareAndSet(false, true)) {
            return
        }
        // 本次启动的代次；回调时若已被取代就丢弃结果
        val myGeneration = startGeneration.incrementAndGet()
        VpnStateStore.update(VpnState.CONNECTING)

        // 首次启动可能伴随规则下载，放到后台避免阻塞 UI。
        // 启停都排进内核的串行生命周期队列：用户「断开后立刻连接」时，
        // 关闭一定排在启动之前，不会把刚起来的内核又关掉。
        SingBoxEngine.submit {
            val result = try {
                // 配置由 Rust 侧生成并落盘（共享的配置生成逻辑只有一份），
                // 这里只负责读文件并交给内核。
                val configPath = pendingConfigPath
                if (configPath.isNullOrBlank()) {
                    error("缺少配置文件路径")
                }
                val appliedConfig = java.io.File(configPath).readText()
                preparedConfig = appliedConfig
                SingBoxEngine.start(appliedConfig, platform, serverCallbacks)
            } catch (error: Exception) {
                CoreStartResult(
                    ok = false,
                    error = error.message ?: "core start failed"
                )
            }
            mainHandler.post {
                isStarting.set(false)
                if (!result.ok) {
                    VpnStateStore.update(VpnState.ERROR, result.error)
                    stopTunnel(resetState = false)
                    return@post
                }
                // 「连接中 → 立刻断开」时序下，用户已经断开、状态已是 IDLE，
                // 这里再写 CONNECTED 会与「内核没在跑」自相矛盾
                // （state=connected 而 kernel_running=false）。
                //
                // 两个判据：
                // 1. 启动代次——同实例内的断开/重连会让本次启动作废；
                // 2. 服务代次——服务实例被重建过，本次启动同样作废。
                if (myGeneration != startGeneration.get()) {
                    Log.w(TAG, "连接完成时本次启动已被取代，丢弃过期的 CONNECTED 状态")
                    // 只丢弃状态是不够的：这次启动已经真的把内核和 TUN 建起来了
                    // （openTun 在阻塞的 start 里执行），而 stopTunnel 当时看到的
                    // vpnInterface 还是 null。
                    //
                    // 若用户是「连接中 → 断开」且之后没有新的启动（state=IDLE），
                    // 必须回滚；否则 TUN fd 泄漏，设备流量被导进一条无人读取的隧道。
                    // 若 state 是 CONNECTING/CONNECTED，说明已有更新的启动接管，
                    // 由它自己收敛（openTun 会先关掉旧 fd）。
                    if (VpnStateStore.state == VpnState.IDLE) {
                        rollbackStaleStart()
                    }
                    return@post
                }
                if (serviceEpoch != SingBoxEngine.currentEpoch()) {
                    Log.w(TAG, "连接完成时服务实例已更替，丢弃过期的 CONNECTED 状态")
                    return@post
                }
                VpnStateStore.update(VpnState.CONNECTED)
                notifyStatus("已连接")
            }
        }
    }

    /**
     * 回滚一次「迟到的启动」：把已经建起来的 TUN 与内核关掉。
     *
     * 只在用户已经断开且没有新的启动接管时调用（见 startTunnel 的回调）。
     */
    private fun rollbackStaleStart() {
        runCatching { vpnInterface?.close() }
            .onFailure { Log.w(TAG, "close stale tun failed", it) }
        vpnInterface = null
        preparedConfig = null
        SingBoxEngine.markStopped()
        // 排进串行队列：此刻可能还有一个 start 正在跑，必须让它先结束
        SingBoxEngine.submit {
            runCatching { SingBoxEngine.stop() }
                .onFailure { Log.w(TAG, "stop stale core failed", it) }
        }
        VpnStateStore.update(VpnState.IDLE)
    }

    private fun stopTunnel(resetState: Boolean = true) {
        Log.i(TAG, "stopTunnel: resetState=$resetState")
        isStarting.set(false)
        // 作废进行中的启动：它的回调不该再写 CONNECTED
        startGeneration.incrementAndGet()
        // 先同步把状态改成「内核已停」：真正的关闭是阻塞 native 调用，要排到后台，
        // 但若状态不及时更新，用户紧接着点连接会被守卫挡下（点了没反应）。
        SingBoxEngine.markStopped()
        // 关闭内核是阻塞 native 调用，必须离开主线程；
        // 且排进内核的串行队列，保证「断开→连接」的先后顺序。
        SingBoxEngine.submit {
            // 命令通道由 Rust 侧自行管理（原生 gRPC），这里只需关掉内核实例
            runCatching { SingBoxEngine.stop() }
        }
        vpnInterface?.close()
        vpnInterface = null
        preparedConfig = null
        if (resetState) {
            VpnStateStore.update(VpnState.IDLE)
        }
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    /**
     * 内核命令服务回调。
     *
     * 内核侧发起「停止服务 / 重载配置」时，通过该桥接回到应用层执行。
     */
    private val serverCallbacks = object : CoreServerCallbacks {
        override fun onStopRequested() {
            mainHandler.post { stopTunnel() }
        }

        override fun onReloadRequested(): String? {
            // 该回调运行在内核的 Go 线程上，不能在这里做阻塞 IO；
            // 直接返回已缓存的配置，并把刷新动作放到后台线程。
            // 内核线程要求同步返回配置：先给当前缓存配置（内核立即用旧配置继续跑），
            // 同时打标记让 Rust 侧重新生成配置后再重载一次。
            val cached = preparedConfig
            VpnConfigProvider.markReloadRequested()
            return cached
        }
    }

    private fun buildNotification(status: String): Notification {
        val channelId = ensureChannel()
        val intent = Intent(this, MainActivity::class.java)
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        } else {
            PendingIntent.FLAG_UPDATE_CURRENT
        }
        val pendingIntent = PendingIntent.getActivity(this, 0, intent, flags)
        return NotificationCompat.Builder(this, channelId)
            .setContentTitle("SingBox VPN")
            .setContentText(status)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentIntent(pendingIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .build()
    }

    private fun notifyStatus(status: String) {
        val manager = getSystemService(NotificationManager::class.java)
        manager?.notify(NOTIFICATION_ID, buildNotification(status))
    }

    private fun ensureChannel(): String {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val manager = getSystemService(NotificationManager::class.java)
            val channel = NotificationChannel(
                CHANNEL_ID,
                "VPN",
                NotificationManager.IMPORTANCE_DEFAULT
            )
            manager?.createNotificationChannel(channel)
        }
        return CHANNEL_ID
    }

    fun openTunForCore(options: TunOptions): Int {
        Log.i(TAG, "openTunForCore: mtu=${options.mtu}, state=${VpnStateStore.state}")
        // 「连接中 → 立刻断开」时，迟到的启动仍会回调到这里。
        // 状态是 IDLE 说明用户已经断开，此时建立 TUN 会留下一条
        // 「内核马上要被关掉、却已经建好的隧道」，fd 无人回收。
        if (VpnStateStore.state == VpnState.IDLE) {
            error("vpn 已断开，拒绝建立 TUN")
        }
        vpnInterface?.close()
        vpnInterface = null

        val builder = Builder()
            .setSession(VpnDefaults.SESSION_NAME)
            .setMtu(options.mtu)

        var addressCount = 0
        var tunInet4Address: String? = null
        var tunInet4Prefix = VpnDefaults.PREFIX
        val inet4 = options.inet4Address
        while (inet4.hasNext()) {
            val prefix = inet4.next()
            builder.addAddress(prefix.address(), prefix.prefix())
            addressCount++
            if (tunInet4Address == null) {
                tunInet4Address = prefix.address()
                tunInet4Prefix = prefix.prefix()
            }
        }
        addressCount += addAddresses(builder, options.inet6Address)
        if (addressCount == 0) {
            builder.addAddress(VpnDefaults.ADDRESS, VpnDefaults.PREFIX)
            tunInet4Address = VpnDefaults.ADDRESS
            tunInet4Prefix = VpnDefaults.PREFIX
        }

        // DNS 服务器地址有两条硬约束：
        //
        // 1) 地址必须可用。内核按「TUN 地址 + 1」派生，对 /30 前缀恰好可能落在
        //    子网广播地址上，而 Linux 会丢弃发往广播地址的报文 —— 系统 DNS 查询
        //    根本进不了 TUN，表现为 WiFi「无网络」感叹号、所有应用无法联网。
        //    `TunAddressPlan` 基于实际下发的 TUN 地址重新推导一个可用主机位。
        //
        // 2) 地址必须真的被路由进 TUN。默认 `route_exclude_address` 排除了
        //    172.16.0.0/12 等私网段，而 TUN 地址 / DNS 地址（172.19.0.2）恰好落在
        //    其中；VpnService 的 VPN 路由表里没有这条 /32 时，DNS 会从物理网络
        //    出去并超时 —— 表现为「域名解析全挂，只有自带 DoH 的浏览器能上网」。
        //    所以这里**始终**补一条主机路由，而不只在前缀 >= 31 时补。
        val dnsMode = runCatching { options.dnsMode?.value }.getOrNull()
        if (dnsMode != Libbox.DNSModeDisabled) {
            val suggestedDns = runCatching {
                val iterator = options.getDNSServerAddress()
                val candidates = mutableListOf<String>()
                while (iterator.hasNext()) {
                    candidates.add(iterator.next())
                }
                // 优先选 IPv4 地址：IPv6 在多数移动网络下不可用
                candidates.firstOrNull { TunAddressPlan.parseIpv4(it) != null }
                    ?: candidates.firstOrNull()
            }.getOrNull()
            val dnsAddress = TunAddressPlan
                .resolveDnsAddress(tunInet4Address, tunInet4Prefix, suggestedDns)
                .ifBlank { VpnDefaults.DNS }
            if (dnsAddress.isNotBlank()) {
                builder.addDnsServer(dnsAddress)
                addDnsHostRoute(builder, dnsAddress)
            }
        }

        var routeCount = 0
        routeCount += addRoutes(builder, options.inet4RouteAddress)
        routeCount += addRoutes(builder, options.inet6RouteAddress)
        routeCount += addRoutes(builder, options.inet4RouteRange)
        routeCount += addRoutes(builder, options.inet6RouteRange)
        if (routeCount == 0) {
            builder.addRoute("0.0.0.0", 0)
            builder.addRoute("::", 0)
        }

        logRouteExcludes(options)
        applyPackageRules(builder, options)
        applyHttpProxy(builder, options)
        applyUnderlyingNetworks(builder)

        vpnInterface = builder.establish()
        if (vpnInterface == null) {
            error("vpn establish failed")
        }

        return vpnInterface?.fd ?: error("tun fd unavailable")
    }

    fun notifyCoreNotification(notification: LibboxNotification) {
        Log.i("Libbox", "notification: ${notification.title} ${notification.body}")
    }

    /** 取消内核下发的通知（Android 端目前不落地内核通知，仅记录） */
    fun cancelCoreNotification(identifier: String, typeID: Int) {
        Log.i("Libbox", "cancel notification: $identifier (type=$typeID)")
    }

    /** 为 DNS 服务器地址补一条 /32（IPv4）或 /128（IPv6）主机路由。 */
    private fun addDnsHostRoute(builder: Builder, dnsAddress: String) {
        val prefix = if (TunAddressPlan.parseIpv4(dnsAddress) != null) 32 else 128
        runCatching { builder.addRoute(dnsAddress, prefix) }
            .onFailure { Log.w(TAG, "add dns host route failed: $dnsAddress/$prefix", it) }
    }

    private fun addAddresses(builder: Builder, iterator: RoutePrefixIterator): Int {
        var count = 0
        while (iterator.hasNext()) {
            val prefix = iterator.next()
            builder.addAddress(prefix.address(), prefix.prefix())
            count++
        }
        return count
    }

    private fun addRoutes(builder: Builder, iterator: RoutePrefixIterator): Int {
        var count = 0
        while (iterator.hasNext()) {
            val prefix = iterator.next()
            builder.addRoute(prefix.address(), prefix.prefix())
            count++
        }
        return count
    }

    private fun logRouteExcludes(options: TunOptions) {
        val entries = mutableListOf<String>()
        val ipv4 = options.inet4RouteExcludeAddress
        while (ipv4.hasNext()) {
            entries.add(ipv4.next().string())
        }
        val ipv6 = options.inet6RouteExcludeAddress
        while (ipv6.hasNext()) {
            entries.add(ipv6.next().string())
        }
        if (entries.isNotEmpty()) {
            Log.i("AppVpnService", "route excludes: ${entries.joinToString()}")
        }
    }

    private fun applyPackageRules(builder: Builder, options: TunOptions) {
        val include = options.includePackage
        if (include.hasNext()) {
            while (include.hasNext()) {
                runCatching { builder.addAllowedApplication(include.next()) }
                    .onFailure { Log.w("AppVpnService", "allow app failed", it) }
            }
            return
        }

        // 排除自身进程，避免核心连接被 VPN 回环捕获导致无法联网。
        runCatching { builder.addDisallowedApplication(packageName) }
            .onFailure { Log.w("AppVpnService", "disallow self failed", it) }

        val exclude = options.excludePackage
        while (exclude.hasNext()) {
            runCatching { builder.addDisallowedApplication(exclude.next()) }
                .onFailure { Log.w("AppVpnService", "disallow app failed", it) }
        }
    }

    private fun applyHttpProxy(builder: Builder, options: TunOptions) {
        if (!options.isHTTPProxyEnabled) {
            return
        }
        val host = options.httpProxyServer
        val port = options.httpProxyServerPort
        if (host.isNullOrBlank() || port <= 0) {
            return
        }

        val bypass = mutableListOf<String>()
        val bypassIterator = options.httpProxyBypassDomain
        while (bypassIterator.hasNext()) {
            bypass.add(bypassIterator.next())
        }

        val proxy = ProxyInfo.buildDirectProxy(host, port, bypass)
        builder.setHttpProxy(proxy)
    }

    private fun applyUnderlyingNetworks(builder: Builder) {
        // setUnderlyingNetworks 需要 API 33（Android 13），低版本调用会抛
        // UnsupportedOperationException，导致 VPN 直接起不来。
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return
        }
        val connectivity = getSystemService(ConnectivityManager::class.java) ?: return
        val networks = connectivity.allNetworksCompat().filter { network ->
            val caps = connectivity.getNetworkCapabilities(network) ?: return@filter false
            !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        }
        if (networks.isNotEmpty()) {
            runCatching { builder.setUnderlyingNetworks(networks.toTypedArray()) }
                .onFailure { Log.w(TAG, "set underlying networks failed", it) }
        }
    }

    companion object {
        const val ACTION_START = "cn.moncn.singbox.vpn.ACTION_START"
        const val ACTION_STOP = "cn.moncn.singbox.vpn.ACTION_STOP"

        /** Intent 附带的配置文件路径（Rust 侧生成） */
        const val EXTRA_CONFIG_PATH = "cn.moncn.singbox.vpn.CONFIG_PATH"
        private const val TAG = "AppVpnService"
        private const val CHANNEL_ID = "singbox_vpn"
        private const val NOTIFICATION_ID = 2001
    }
}
