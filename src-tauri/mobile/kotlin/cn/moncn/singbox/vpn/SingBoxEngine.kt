package cn.moncn.singbox.vpn

import android.util.Log
import io.nekohasekai.libbox.CommandServer
import io.nekohasekai.libbox.CommandServerHandler
import io.nekohasekai.libbox.Libbox
import io.nekohasekai.libbox.OverrideOptions
import io.nekohasekai.libbox.PlatformInterface
import io.nekohasekai.libbox.SystemProxyStatus

/**
 * 内核运行时引擎（进程内 libbox）。
 *
 * sing-box 1.11 起 libbox 不再暴露独立的 `BoxService`，
 * 内核实例由 `CommandServer` 托管：先 `start()` 拉起本地命令服务（gRPC），
 * 再 `startOrReloadService()` 启动 / 重载内核。
 *
 * ## 与桌面端的关系
 *
 * 这个命令服务**就是**桌面端 `sing-box-windows` 使用的同一套 sing-box 官方
 * gRPC daemon。区别只在接入方式：
 *
 * - 桌面端：外置进程 + TCP 端口 + gRPC-Web；
 * - 安卓端：进程内 libbox + `basePath/command.sock` unix socket + **原生 gRPC**。
 *
 * 因此安卓端的**所有数据**（状态 / 连接 / 日志 / 代理组）都由 Rust 侧
 * 通过 unix socket 用原生 gRPC 读取（见 `crates/singbox-api` 的 `grpc_native`
 * 传输），Kotlin 侧**不需要**任何 gRPC 客户端 —— 这是本次整合省掉的最大一块重复实现。
 */
object SingBoxEngine {
    private const val TAG = "SingBoxEngine"

    @Volatile
    private var server: CommandServer? = null

    @Volatile
    private var callbacks: CoreServerCallbacks? = null

    /**
     * 当前 CommandServer 绑定的平台桥接。
     *
     * `CommandServer` 在创建时就绑定了 `PlatformInterface`，没有运行时替换入口。
     * 服务实例被系统重建后，新实例的桥接对象是**另一个对象**，继续复用旧
     * CommandServer 会让 `openTun` 回调到已销毁的旧 Service（establish 失败）。
     * 因此复用前必须比对身份，不同就重建。
     */
    @Volatile
    private var boundPlatform: PlatformInterface? = null

    /**
     * 命令服务是否已被彻底关闭（`close()` 之后不可再用）。
     *
     * `close()` 之后的 native 句柄再用会崩，而 Kotlin 层的异常捕获拦不住。
     * 这里用一个显式标记，让「已释放」的句柄能被识别出来。
     */
    @Volatile
    private var serverClosed = false

    /**
     * 内核实例（box）是否在跑。
     *
     * 与 [isServiceRunning]（命令服务是否在）**必须区分**：
     * 断开连接时只关闭内核实例、保留命令服务以便下次复用，
     * 若把两者混为一谈，Rust 侧会误判「内核还在跑」而走重载分支，
     * 在没有 TUN 的情况下把内核拉起来。
     */
    @Volatile
    private var coreRunning = false

    /** 命令服务（gRPC daemon）是否还在 */
    val isServiceRunning: Boolean get() = server != null

    /** 内核实例是否在跑 */
    val isCoreRunning: Boolean get() = coreRunning

    /**
     * 内核生命周期操作的**串行执行器**。
     *
     * 断开（关闭内核）与连接（启动内核）都可能是阻塞的 native 调用，
     * 且必须**严格按调用顺序**执行：用户「断开后立刻连接」时，
     * 若关闭排在启动之后，刚起来的内核会被立刻关掉，表现为「点了连接没反应」。
     * 单线程执行器保证提交顺序 = 执行顺序。
     */
    private val lifecycle = java.util.concurrent.Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "singbox-lifecycle").apply { isDaemon = true }
    }

    /**
     * 把一个内核生命周期操作排进串行队列。
     *
     * 带返回值的版本：Rust 侧的命令调用需要拿到结果（例如 reload 的成败）。
     */
    fun <T> submitAsync(action: () -> T): java.util.concurrent.CompletableFuture<T> {
        val future = java.util.concurrent.CompletableFuture<T>()
        lifecycle.execute {
            try {
                future.complete(action())
            } catch (error: Throwable) {
                future.completeExceptionally(error)
            }
        }
        return future
    }

    /**
     * 把一个内核生命周期操作排进串行队列（无返回值）。
     *
     * 失败必须**打日志**：否则 `start` / `stop` / `release` 出错时
     * 日志里什么都没有，线上排障会瞎。
     */
    fun submit(action: () -> Unit) {
        submitAsync {
            action()
            Unit
        }.whenComplete { _, error ->
            if (error != null) {
                Log.e(TAG, "lifecycle action failed", error)
            }
        }
    }

    /**
     * 当前「代次」。
     *
     * 在**服务实例创建**（[nextEpoch]）与**成功释放**（[releaseIfEpoch]）时推进。
     *
     * 用途是识别**过期的异步动作**：服务销毁时的 `release()` 排进队列的时刻
     * 由线程池决定，可能晚于新一次连接的 `start()` —— 若不校验代次，
     * 队列会变成 `[start, release]`，把刚起来的内核整个拆掉。
     *
     * 注意：代次**不覆盖**「同一服务实例内断开再连」——
     * 那种情况由 `AppVpnService` 的启动代次（startGeneration）负责。
     */
    @Volatile
    private var epoch: Long = 0

    /** 领一个新的代次（服务实例创建时调用） */
    fun nextEpoch(): Long {
        synchronized(this) {
            epoch += 1
            return epoch
        }
    }

    /** 取当前代次 */
    fun currentEpoch(): Long = epoch

    /**
     * 仅当代次仍是 [expected] 时才释放内核。
     *
     * 返回是否真的执行了释放。
     *
     * 代次不匹配意味着**已经有更新的服务实例接管**了。此时不释放是正确的：
     * 命令服务是全局单例，新实例会复用它（这是刻意的设计——
     * 每次连接都重建 CommandServer 会让内核侧的 observer / 日志缓冲
     * 反复重建，实测 Go 堆净增 2~3MB 且不回落）。
     * 所以这里**不会**造成命令服务泄漏：它被新实例接着用了。
     */
    fun releaseIfEpoch(expected: Long): Boolean {
        synchronized(this) {
            if (epoch != expected) {
                // 已经有更新的实例接管了，这个旧实例不该再拆它
                return false
            }
            epoch += 1
        }
        release()
        return true
    }

    /**
     * 断开时**同步**标记内核已停。
     *
     * 真正的关闭是阻塞 native 调用，放后台线程做；但「已断开」这个状态
     * 必须立刻生效，否则用户紧接着点连接会被守卫挡下（静默失败）。
     */
    fun markStopped() {
        coreRunning = false
    }

    /**
     * 启动内核。
     *
     * @param configJson 已应用用户设置后的完整 sing-box 配置
     * @param platform 平台桥接（提供 TUN / 网络信息等）
     * @param callbacks 内核回调
     */
    fun start(
        configJson: String,
        platform: PlatformInterface,
        callbacks: CoreServerCallbacks
    ): CoreStartResult {
        var instance: CommandServer? = null
        return try {
            // 平台桥接换了（服务实例被系统重建）→ 旧 CommandServer 绑的是
            // 已销毁的 Service，openTun 会打到旧实例上。必须重建。
            //
            // 注意顺序：`release()` 会清空 `callbacks`，所以赋值必须在它之后，
            // 否则重建后的内核发起 stop / reload 请求时会被静默忽略。
            if (server != null && boundPlatform !== platform) {
                Log.w(TAG, "platform bridge changed, recreating command server")
                release()
            }
            this.callbacks = callbacks

            // 先用内核自身的校验器检查配置，把精确的解码错误直接抛给用户，
            // 而不是等到服务启动失败后只看到一句模糊的提示。
            runCatching { Libbox.checkConfig(configJson) }
                .onFailure { error ->
                    Log.e(TAG, "config validation failed", error)
                }
                .getOrElse { error ->
                    return CoreStartResult(
                        ok = false,
                        error = "配置校验失败：${error.message ?: error.javaClass.simpleName}"
                    )
                }

            // 命令服务（gRPC daemon）在进程内**常驻复用**：
            // 每次连接/断开都销毁重建 CommandServer，会让内核侧的
            // observer / subscriber / 日志缓冲等全局状态反复重建，
            // 旧实例的存活引用无法被 FreeOSMemory 回收，
            // 实测每次「连接→断开」Go 堆净增 2~3MB 且不回落（内存暴涨）。
            // 这里只在首次启动时创建命令服务，之后仅重载内核实例。
            val existing = server
            if (existing != null) {
                try {
                    existing.startOrReloadService(configJson, OverrideOptions())
                    coreRunning = true
                    return CoreStartResult(ok = true)
                } catch (error: Exception) {
                    // 复用失败：可能是内核实例已崩（native 句柄失效）、
                    // 配置不兼容，或者服务实例更替后桥接过期。
                    //
                    // 直接失败会让用户卡在「必须手动断开再连接」——
                    // 这里彻底关掉旧句柄，**继续往下重建一次**再试。
                    Log.e(TAG, "reload on existing command server failed, recreating", error)
                    runCatching { existing.closeService() }
                        .onFailure { Log.w(TAG, "close service failed", it) }
                    runCatching { existing.close() }
                        .onFailure { Log.w(TAG, "close command server failed", it) }
                    server = null
                    serverClosed = true
                    coreRunning = false
                    boundPlatform = null
                }
            }

            instance = Libbox.newCommandServer(handler, platform)
            serverClosed = false
            // 拉起本地命令服务（未配置端口时使用 basePath 下的 unix socket）
            instance.start()
            // 启动内核
            instance.startOrReloadService(configJson, OverrideOptions())
            server = instance
            boundPlatform = platform
            coreRunning = true
            CoreStartResult(ok = true)
        } catch (error: Exception) {
            Log.e(TAG, "core start failed", error)
            // 启动失败时必须关闭已拉起的命令服务，否则 gRPC Server 与 socket 会残留泄漏
            runCatching { instance?.closeService() }
                .onFailure { Log.w(TAG, "close service failed", it) }
            runCatching { instance?.close() }
                .onFailure { Log.w(TAG, "close command server failed", it) }
            server = null
            coreRunning = false
            boundPlatform = null
            this.callbacks = null
            CoreStartResult(ok = false, error = error.message ?: "core start failed")
        }
    }

    /**
     * 停止内核实例（断开连接）。
     *
     * 只关闭 box service，**保留命令服务**以便下次连接复用；
     * 彻底释放命令服务请使用 [release]。
     */
    fun stop() {
        coreRunning = false
        val instance = server ?: return
        runCatching { instance.closeService() }
            .onFailure { Log.w(TAG, "close service failed", it) }
    }

    /**
     * 彻底释放命令服务与内核（进程退出 / 服务销毁时调用）。
     */
    fun release() {
        val instance = server
        server = null
        coreRunning = false
        callbacks = null
        serverClosed = true
        boundPlatform = null
        if (instance == null) return
        runCatching { instance.closeService() }
            .onFailure { Log.w(TAG, "close service failed", it) }
        runCatching { instance.close() }
            .onFailure { Log.w(TAG, "close command server failed", it) }
    }

    /**
     * 使用新配置重载内核。
     * 供 `CommandServerHandler.serviceReload()` 与设置变更使用。
     */
    fun reload(configJson: String): Result<Unit> {
        val instance = server
        if (instance == null || serverClosed) {
            // 命令服务已被释放 → 不能拿已关闭的 native 句柄去重载（会崩）
            return Result.failure(IllegalStateException("内核未运行"))
        }
        // 内核实例已经停了（用户在排队期间断开）→ 不能把内核重新拉起来。
        // 否则用户刚点的「断开」会被一个排在队列后面的 reload 静默撤销。
        if (!coreRunning) {
            return Result.failure(IllegalStateException("内核未运行"))
        }
        return runCatching { instance.startOrReloadService(configJson, OverrideOptions()) }
            .onFailure { error ->
                Log.e(TAG, "reload failed, marking core as stopped", error)
                // 重载失败通常意味着内核实例已经不在了（Go 侧崩溃 / native
                // 句柄失效）。若继续报 `coreRunning = true`，Rust 侧的
                // auto_manage 会永远走 reload 分支、永远失败，用户只能手动
                // 「断开 → 连接」。置为 false 后 `info` 会报「内核未运行」，
                // 下一次管理动作会走 start —— 而 start 的复用分支失败时会
                // 彻底重建命令服务（见 start()），自愈链路才闭合。
                coreRunning = false
            }
    }

    private val handler = object : CommandServerHandler {
        override fun serviceStop() {
            callbacks?.onStopRequested()
        }

        override fun serviceReload() {
            val config = callbacks?.onReloadRequested() ?: return
            val result = reload(config)
            if (result.isFailure) {
                Log.e(TAG, "service reload failed", result.exceptionOrNull())
            }
        }

        /** Android 端不提供系统代理能力 */
        override fun getSystemProxyStatus(): SystemProxyStatus {
            return SystemProxyStatus().apply {
                available = false
                enabled = false
            }
        }

        /** Android 端不提供系统代理能力 */
        override fun setSystemProxyEnabled(isEnabled: Boolean) {
            Log.i(TAG, "setSystemProxyEnabled ignored on Android: $isEnabled")
        }

        /** 触发原生崩溃用于定位内核问题，App 侧不开放 */
        override fun triggerNativeCrash() {
            throw UnsupportedOperationException("triggerNativeCrash is not supported")
        }

        override fun writeDebugMessage(message: String) {
            Log.d(TAG, "core: $message")
        }

        /** Android 端不提供 SSH Agent */
        override fun connectSSHAgent(): Int {
            throw UnsupportedOperationException("connectSSHAgent is not supported")
        }
    }
}

/**
 * 内核启动结果。
 */
data class CoreStartResult(val ok: Boolean, val error: String? = null)

/**
 * 内核命令服务回调。
 *
 * 内核侧发起「停止服务 / 重载配置」时，通过该接口回到应用层执行。
 */
interface CoreServerCallbacks {
    /** 内核请求停止服务 */
    fun onStopRequested()

    /**
     * 内核请求重载配置。
     *
     * @return 立即可用的配置（必须是**不阻塞**的：回调运行在内核的 Go 线程上）
     */
    fun onReloadRequested(): String?
}
