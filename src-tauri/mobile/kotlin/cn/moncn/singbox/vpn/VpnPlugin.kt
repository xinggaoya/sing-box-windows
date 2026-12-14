package cn.moncn.singbox.vpn

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.activity.result.ActivityResult
import androidx.core.content.ContextCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

/**
 * 安卓端 Tauri 插件：VPN 与进程内内核的控制面。
 *
 * ## 职责边界
 *
 * 这个插件只负责**系统层**与**内核进程**的操作：
 *
 * - 申请 VPN 权限、建立 / 关闭 TUN；
 * - 启停进程内 libbox（`CommandServer`）；
 * - 汇报内核命令通道（unix socket）的位置。
 *
 * **所有数据都不经过这里**——状态、连接、日志、代理组都由 Rust 侧通过
 * `command.sock` 的原生 gRPC 直接读取（见 `crates/singbox-api` 的 `grpc_native`）。
 * 旧安卓项目里那份 Kotlin 版 gRPC 客户端（`DefaultCoreGateway`，约 400 行）
 * 因此被整体删除。
 *
 * ## 通信方向
 *
 * Tauri 的安卓插件只有 **Rust → Kotlin** 单向调用（`run_mobile_plugin`），
 * 没有反向消息通道。因此内核发起「重载配置」这类 Kotlin → Rust 的诉求，
 * 采用**标记 + Rust 轮询**：`[VpnConfigProvider]` 记录请求，Rust 在状态轮询
 * 时顺带消费。
 *
 * ## 字段命名契约（重要）
 *
 * Tauri 安卓侧用 Jackson 反序列化插件入参，**没有配置任何命名策略**
 * （见 tauri 的 `PluginManager`：只关掉了 `FAIL_ON_UNKNOWN_PROPERTIES`）。
 * 因此 JSON key 必须与 Kotlin 字段名**逐字一致**。
 *
 * 本工程统一使用 **snake_case**（与 Rust 侧的 serde 默认行为一致），
 * Rust ↔ Kotlin 的字段名集合由
 * `src-tauri/src/mobile/plugin_contract.rs` 的守护测试锁住。
 */
@TauriPlugin
class VpnPlugin(appActivity: Activity) : Plugin(appActivity) {

    // Plugin 基类的 activity 是 private，子类无法访问；这里自己留一份。
    private val activity: Activity = appActivity

    @InvokeArg
    class StartArgs {
        /** Rust 侧生成的配置文件绝对路径 */
        lateinit var config_path: String
    }

    @InvokeArg
    class ReloadArgs {
        /** 新配置内容 */
        lateinit var config_json: String
    }

    @InvokeArg
    class InstallApkArgs {
        /** 已下载 APK 的绝对路径 */
        lateinit var apk_path: String
    }

    /**
     * 启动 VPN 与内核。
     *
     * 先申请 VPN 权限（用户可见的系统授权弹窗），授权通过后再拉起
     * `AppVpnService`，由它建立 TUN 并启动进程内 libbox。
     */
    @Command
    fun start(invoke: Invoke) {
        val args = invoke.parseArgs(StartArgs::class.java)
        Log.i(TAG, "start: config_path=${args.config_path}")
        // Activity 可能已经销毁（此时申请 VPN 权限会崩），优先用基类的存活判定
        val host = presentingActivity(invoke) ?: activity
        val prepareIntent = VpnService.prepare(host)
        if (prepareIntent != null) {
            // 需要用户授权：走 Activity 回调，授权结果回来后继续
            Log.i(TAG, "start: VPN 权限未授予，弹出系统授权对话框")
            pendingConfigPath = args.config_path
            startActivityForResult(invoke, prepareIntent, "onVpnPermissionResult")
            return
        }
        Log.i(TAG, "start: 已有 VPN 权限，直接拉起服务")
        launchService(args.config_path)
        invoke.resolve()
    }

    /** 用户授权结果 */
    @ActivityCallback
    fun onVpnPermissionResult(invoke: Invoke, result: ActivityResult) {
        Log.i(TAG, "onVpnPermissionResult: resultCode=${result.resultCode}")
        if (result.resultCode == Activity.RESULT_OK) {
            val path = pendingConfigPath
            pendingConfigPath = null
            if (path.isNullOrBlank()) {
                invoke.reject("缺少配置文件路径")
                return
            }
            launchService(path)
            invoke.resolve()
        } else {
            invoke.reject("用户未授予 VPN 权限")
        }
    }

    /**
     * 关闭 VPN 与内核。
     *
     * 停止失败**不能**当成成功：否则前端会显示「已断开」，
     * 而隧道其实还在代理流量。因此只有「本来就没在跑」才算幂等成功。
     */
    @Command
    fun stop(invoke: Invoke) {
        val intent = Intent(activity, AppVpnService::class.java).apply {
            action = AppVpnService.ACTION_STOP
        }
        try {
            activity.startService(intent)
        } catch (error: Throwable) {
            // 后台启动受限（Android 8+）且服务不在前台时会抛 IllegalStateException。
            // 若本来就没在跑，按幂等成功处理；否则必须报错，不能让前端误判。
            val state = VpnStateStore.state
            if (state == VpnState.CONNECTED || state == VpnState.CONNECTING) {
                invoke.reject("停止 VPN 失败：${error.message ?: error.javaClass.simpleName}")
                return
            }
        }
        invoke.resolve()
    }

    /**
     * 用新配置重载内核（不重建 TUN）。
     *
     * 由 Rust 侧在「订阅更新 / 设置变更 / 内核请求重载」时调用。
     *
     * ## 为什么不能用 `future.get()`
     *
     * Tauri 的安卓插件命令是在 **Android 主线程**上同步执行的
     * （`PluginHandle.invoke` 用反射直调，整条链不切线程）。
     * 在这里 `future.get(30s)` 会直接堵住主线程：输入无响应（ANR 阈值 5s）、
     * WebView 停止渲染。而且 `get` 超时**不会取消**已入队的任务 ——
     * 前端收到「重载失败」，内核稍后却真的重载了，状态与事实相反。
     *
     * 这里改成回调式：提交到串行队列后立刻返回，结果在完成时回主线程 resolve。
     * 超时只由 Rust 侧的唯一闸门负责。
     */
    @Command
    fun reload(invoke: Invoke) {
        val args = invoke.parseArgs(ReloadArgs::class.java)
        // 走内核的**串行生命周期队列**：
        // 重载若与队列里的 stop / release / start 并发，会拿到已释放的
        // native 句柄（Kotlin 层的 runCatching 拦不住 native 崩溃）。
        try {
            SingBoxEngine.submitAsync {
                SingBoxEngine.reload(args.config_json)
            }.whenComplete { result, error ->
                // Invoke 的结果要经 JNI 回传，统一回到主线程再处理
                mainHandler.post {
                    when {
                        error != null -> invoke.reject(
                            "重载内核失败：${error.message ?: error.javaClass.simpleName}"
                        )
                        result.isFailure -> invoke.reject(
                            "重载内核失败：${result.exceptionOrNull()?.message}"
                        )
                        else -> invoke.resolve()
                    }
                }
            }
        } catch (error: Throwable) {
            invoke.reject("重载内核失败：${error.message ?: error.javaClass.simpleName}")
        }
    }

    /**
     * 用系统安装器打开已下载的 APK。
     *
     * Android 不允许静默自装，这里只把应用私有目录里的文件通过
     * `FileProvider` 暴露成 `content://` URI，再拉起系统安装界面
     *（用户仍需点「安装」，首次还会要求授予「安装未知应用」）。
     */
    @Command
    fun installApk(invoke: Invoke) {
        val args = invoke.parseArgs(InstallApkArgs::class.java)
        val file = java.io.File(args.apk_path)
        if (!file.isFile) {
            invoke.reject("APK 文件不存在：${args.apk_path}")
            return
        }
        try {
            Log.i(TAG, "installApk: ${file.absolutePath}")
            val uri = androidx.core.content.FileProvider.getUriForFile(
                activity,
                "${activity.packageName}.fileprovider",
                file
            )
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(intent)
            invoke.resolve()
        } catch (error: Throwable) {
            Log.e(TAG, "installApk failed", error)
            invoke.reject("打开系统安装器失败：${error.message ?: error.javaClass.simpleName}")
        }
    }

    /**
     * 汇报当前运行状态与内核命令通道的位置。
     *
     * Rust 侧据此构造原生 gRPC 传输（unix socket）。
     */
    @Command
    fun info(invoke: Invoke) {
        val filesDir = activity.filesDir.absolutePath
        val payload = JSObject()
            .put("state", VpnStateStore.state.name.lowercase())
            .put("last_error", VpnStateStore.lastError)
            .put("files_dir", filesDir)
            .put("command_socket", "$filesDir/command.sock")
            // kernel_running 报的是「内核实例在跑」，不是「命令服务在」——
            // 断开后命令服务会保留复用，若混用会导致 Rust 误判内核仍在运行。
            .put("kernel_running", SingBoxEngine.isCoreRunning)
        invoke.resolve(payload)
    }

    /**
     * 消费「内核请求重载配置」的标记。
     *
     * 返回 true 表示内核请求过重载，Rust 侧应重新生成配置并调用 [reload]。
     */
    @Command
    fun consumeReloadRequest(invoke: Invoke) {
        // resolve 只接受对象；布尔值用 resolveObject 走通用序列化
        invoke.resolveObject(VpnConfigProvider.consumeReloadRequested())
    }

    /**
     * 读取旧安卓应用的 SharedPreferences 设置。
     *
     * 旧应用把设置存在 `app_settings` / `app_appearance` 两个 prefs 里，
     * 键名与本应用模型不同 —— 这里直接产出**本应用的字段名**，
     * 由 Rust 侧落库（Rust 读 Android 的私有 XML 很脆）。
     */
    @Command
    fun readLegacySettings(invoke: Invoke) {
        val payload = JSObject()
        try {
            val settings = activity.getSharedPreferences("app_settings", Context.MODE_PRIVATE)
            val appearance = activity.getSharedPreferences("app_appearance", Context.MODE_PRIVATE)

            settings.getString("language", null)?.let { payload.put("language", it) }
            settings.getBoolean("isSystemProxyEnabled", false).let {
                payload.put("is_system_proxy_enabled", it)
            }
            appearance.getBoolean("darkMode", false).let { payload.put("dark_mode", it) }
            appearance.getString("accentColor", null)?.let { payload.put("accent_color", it) }
            appearance.getBoolean("compactMode", false).let { payload.put("compact_mode", it) }

            invoke.resolve(payload)
        } catch (error: Throwable) {
            // 读不到就返回空对象：迁移是尽力而为，不该阻断启动
            invoke.resolve(JSObject())
        }
    }

    private fun launchService(configPath: String) {
        val intent = Intent(activity, AppVpnService::class.java).apply {
            action = AppVpnService.ACTION_START
            putExtra(AppVpnService.EXTRA_CONFIG_PATH, configPath)
        }
        Log.i(TAG, "launchService: 拉起 AppVpnService")
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                ContextCompat.startForegroundService(activity, intent)
            } else {
                activity.startService(intent)
            }
        } catch (error: Throwable) {
            Log.e(TAG, "launchService 失败", error)
            throw error
        }
    }

    /** 等待 VPN 授权期间暂存的配置路径 */
    private var pendingConfigPath: String? = null

    /** 插件回调统一回主线程（Tauri 的 Invoke 结果经 JNI 回传） */
    private val mainHandler = Handler(Looper.getMainLooper())

    companion object {
        private const val TAG = "VpnPlugin"
    }
}
