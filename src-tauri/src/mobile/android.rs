//! 安卓端：Tauri 插件（Rust → Kotlin）+ 进程内内核控制。
//!
//! ## 分工
//!
//! | 方向 | 通道 | 用途 |
//! | --- | --- | --- |
//! | Rust → Kotlin | `PluginHandle::run_mobile_plugin` | 启停 VPN / 内核、重载配置、读状态 |
//! | Rust → 内核 | unix socket 原生 gRPC | 全部数据（状态 / 连接 / 日志 / 代理组） |
//! | Kotlin → Rust | 标记 + Rust 轮询 | 内核请求重载配置 |
//!
//! Kotlin 侧**没有任何 gRPC 客户端**——旧安卓项目那份约 400 行的
//! `DefaultCoreGateway` 被整体删除，数据链路只剩一条。

use std::sync::Arc;

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};

use crate::shared::system::kernel_health::KernelHealth;
use crate::shared::system::kernel_installation::{InstallState, KernelInstallation};
use crate::shared::system::kernel_runtime::{BoxFuture, KernelRuntime, KernelSelectionOutcome};
use crate::singbox_api::transport::grpc_native::{Endpoint, GrpcNativeTransport};
use kernel_contract::KernelKind;

/// 安卓插件名（Rust 与 Kotlin 两侧共用）。
pub const PLUGIN_NAME: &str = "vpn";

/// Kotlin 插件所在的**包名**。
///
/// ⚠️ `register_android_plugin(name, class)` 内部会拼成
/// `"{name 里的点换成斜杠}/{class}"` 再用 `Class.forName` 加载 ——
/// 所以第一个参数必须是**包名**，不能是全限定类名。
/// 传全类名会拼出 `...vpn.VpnPlugin.VpnPlugin`，App 启动即
/// `ClassNotFoundException` 崩溃（模拟器实测）。
pub const PLUGIN_PACKAGE: &str = "cn.moncn.singbox.vpn";

/// Kotlin 插件类名（`register_android_plugin` 的第二个参数）。
pub const PLUGIN_CLASS_NAME: &str = "VpnPlugin";

/// 全限定类名（仅用于日志/文档；**不要**传给 `register_android_plugin`）。
pub const PLUGIN_CLASS_FULL: &str = concat!("cn.moncn.singbox.vpn", ".", "VpnPlugin");

/// 普通插件调用的超时上限（`info` / `stop` / `consumeReloadRequest`）。
///
/// Tauri 的 `run_mobile_plugin` 内部是**无超时**的阻塞等待
/// （`std::sync::mpsc::recv()`）——Kotlin 侧若卡在某个 native 调用上，
/// 这里会永久挂住，并占住一个 tokio worker（两核设备上等于少一半吞吐）。
/// 所以 Rust 侧必须自己兜一层超时。
const PLUGIN_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(35);

/// `start` 的超时上限。
///
/// 首次连接会弹出**系统 VPN 授权对话框**，`invoke` 在用户点「确定」之前
/// 不会返回。授权思考几十秒甚至几分钟都正常——用普通超时会出现
/// 「前端报启动超时，用户随后授权、VPN 真的连上了」的状态错位。
///
/// 这个上限只防「对话框永远没人处理」的极端情况。
const START_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// `reload` 的超时上限。
///
/// 重载会重新加载规则集（首次要下载），比普通命令慢得多。
/// Kotlin 侧已经改成回调式（不再自己 `future.get`），这里是**唯一**的超时闸门，
/// 所以要给足余量。
const RELOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

// 数据契约（VpnInfo / StartArgs / ReloadArgs / InstallApkArgs / LegacySettings）
// 定义在 `plugin_contract` 模块 —— 那里有把 Rust 与 Kotlin 字段名逐字比对的守护测试。
pub use super::plugin_contract::{InstallApkArgs, LegacySettings, ReloadArgs, StartArgs, VpnInfo};

/// 注册安卓插件。
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new(PLUGIN_NAME)
        .setup(|app, api| {
            // 注册安卓插件并保存句柄：Rust → Kotlin 的调用必须走这个句柄。
            //
            // 第一个参数是**包名**：Tauri 内部会拼 `包名/类名` 再加载。
            let handle = api.register_android_plugin(PLUGIN_PACKAGE, PLUGIN_CLASS_NAME)?;
            app.manage(Arc::new(handle));
            Ok(())
        })
        .build()
}

/// 拿到插件句柄。
fn plugin_handle<R: Runtime>(app: &AppHandle<R>) -> Result<tauri::plugin::PluginHandle<R>, String> {
    app.try_state::<Arc<tauri::plugin::PluginHandle<R>>>()
        .map(|state| Arc::clone(state.inner()).as_ref().clone())
        .ok_or_else(|| "安卓 VPN 插件未注册".to_string())
}

/// 查询 VPN 与内核状态。
pub async fn info<R: Runtime>(app: &AppHandle<R>) -> Result<VpnInfo, String> {
    let handle = plugin_handle(app)?;
    match tokio::time::timeout(
        PLUGIN_CALL_TIMEOUT,
        handle.run_mobile_plugin_async::<VpnInfo>("info", serde_json::json!({})),
    )
    .await
    {
        Ok(result) => result.map_err(|e| format!("读取 VPN 状态失败: {}", e)),
        Err(_) => Err(format!(
            "读取 VPN 状态超时（{}s）",
            PLUGIN_CALL_TIMEOUT.as_secs()
        )),
    }
}

/// 启动 VPN 与内核（`config_path` 为 Rust 生成的配置文件路径）。
pub async fn start<R: Runtime>(app: &AppHandle<R>, config_path: &str) -> Result<(), String> {
    let handle = plugin_handle(app)?;
    match tokio::time::timeout(
        START_TIMEOUT,
        handle.run_mobile_plugin_async::<serde_json::Value>(
            "start",
            StartArgs {
                config_path: config_path.to_string(),
            },
        ),
    )
    .await
    {
        Ok(result) => result
            .map(|_| ())
            .map_err(|e| format!("启动 VPN 失败: {}", e)),
        Err(_) => Err(format!("启动 VPN 超时（{}s）", START_TIMEOUT.as_secs())),
    }
}

/// 停止 VPN 与内核。
pub async fn stop<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let handle = plugin_handle(app)?;
    match tokio::time::timeout(
        PLUGIN_CALL_TIMEOUT,
        handle.run_mobile_plugin_async::<serde_json::Value>("stop", serde_json::json!({})),
    )
    .await
    {
        Ok(result) => result
            .map(|_| ())
            .map_err(|e| format!("停止 VPN 失败: {}", e)),
        Err(_) => Err(format!(
            "停止 VPN 超时（{}s）",
            PLUGIN_CALL_TIMEOUT.as_secs()
        )),
    }
}

/// 用新配置重载内核。
///
/// 用异步版插件调用：Kotlin 侧的重载会走内核的串行生命周期队列
/// （重载可能排队几秒），同步版会占住调用线程。
pub async fn reload<R: Runtime>(app: &AppHandle<R>, config_json: &str) -> Result<(), String> {
    let handle = plugin_handle(app)?;
    match tokio::time::timeout(
        RELOAD_TIMEOUT,
        handle.run_mobile_plugin_async::<serde_json::Value>(
            "reload",
            ReloadArgs {
                config_json: config_json.to_string(),
            },
        ),
    )
    .await
    {
        Ok(result) => result
            .map(|_| ())
            .map_err(|e| format!("重载内核失败: {}", e)),
        Err(_) => Err(format!("重载内核超时（{}s）", RELOAD_TIMEOUT.as_secs())),
    }
}

/// 用系统安装器打开已下载的 APK。
///
/// Android 不允许应用静默自装：这里只负责把文件通过 `FileProvider`
/// 暴露成 `content://` URI 并拉起系统安装界面，用户仍需确认。
pub async fn install_apk(app: &AppHandle, apk_path: &std::path::Path) -> Result<(), String> {
    let path = apk_path
        .to_str()
        .ok_or_else(|| "APK 路径包含非 UTF-8 字符".to_string())?
        .to_string();
    let iface = plugin_handle(app)?;
    match tokio::time::timeout(
        PLUGIN_CALL_TIMEOUT,
        iface.run_mobile_plugin_async::<serde_json::Value>(
            "installApk",
            InstallApkArgs { apk_path: path },
        ),
    )
    .await
    {
        Ok(result) => result
            .map(|_| ())
            .map_err(|e| format!("打开系统安装器失败: {}", e)),
        Err(_) => Err(format!(
            "打开系统安装器超时（{}s）",
            PLUGIN_CALL_TIMEOUT.as_secs()
        )),
    }
}

/// 是否收到内核的「重载配置」请求。
pub async fn consume_reload_request<R: Runtime>(app: &AppHandle<R>) -> bool {
    let Ok(handle) = plugin_handle(app) else {
        return false;
    };
    match tokio::time::timeout(
        PLUGIN_CALL_TIMEOUT,
        handle.run_mobile_plugin_async::<bool>("consumeReloadRequest", serde_json::json!({})),
    )
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            tracing::warn!("消费内核的重载请求失败: {}", error);
            false
        }
        Err(_) => {
            tracing::warn!(
                "消费内核的重载请求超时（{}s）",
                PLUGIN_CALL_TIMEOUT.as_secs()
            );
            false
        }
    }
}

/// 按当前内核 socket 路径构造原生 gRPC 传输。
///
/// 桌面端用 gRPC-Web（TCP 端口），移动端用原生 gRPC（unix socket）——
/// 协议层、方法名、订阅循环完全共用。
pub fn native_transport(info: &VpnInfo) -> Result<GrpcNativeTransport, String> {
    if info.command_socket.is_empty() {
        return Err("内核命令 socket 路径为空".to_string());
    }
    Ok(GrpcNativeTransport::with_endpoint(Endpoint::Unix(
        std::path::PathBuf::from(&info.command_socket),
    )))
}

/// 启动移动端的事件中继（状态 / 日志 / 连接 / 代理组 → Tauri event）。
///
/// 中继逻辑在共享层（`shared::proxy_service::event_relay`），两端共用；
/// 这里只负责按移动端的方式建连（原生 gRPC over unix socket）。
pub async fn start_event_relay(app: &AppHandle) -> Result<(), String> {
    use std::sync::Arc;

    let info = info(app).await?;
    let transport = native_transport(&info)?;
    let config = crate::singbox_api::ApiClientConfig::localhost(0);
    let handle = crate::singbox_api::ApiClientHandle::with_transport(config, Arc::new(transport))
        .map_err(|e| format!("创建内核 gRPC 客户端失败: {}", e))?;
    crate::shared::proxy_service::event_relay::start_event_relay(app.clone(), handle).await
}

/// 停止移动端的事件中继。
pub async fn stop_event_relay() {
    crate::shared::proxy_service::event_relay::cleanup_event_relay_tasks().await;
}

/// 移动端（安卓）的内核运行时实现。
///
/// 与桌面端的差别只有一处：**内核在进程内**（libbox），没有外置进程可管。
/// 因此：
/// - 健康快照来自 Kotlin 侧汇报的 VPN 状态 + 原生 gRPC 的端口探测；
/// - 安装态永远是「已安装」（内核以 AAR 形式打进 APK，不存在「文件丢失」）；
/// - 自动管理 = 让 Kotlin 侧启动 / 停止进程内内核。
#[derive(Debug, Default, Clone, Copy)]
pub struct MobileKernelRuntime;

impl KernelRuntime for MobileKernelRuntime {
    fn health(&self, app: &AppHandle) -> BoxFuture<'_, Option<KernelHealth>> {
        // 克隆成 owned：future 不再借用入参，生命周期与 &self 解耦
        let app = app.clone();
        Box::pin(async move {
            let info = info(&app).await.ok()?;
            // 进程内内核没有「端口探测」这回事：进程内服务的可达性由
            // Kotlin 侧汇报的状态 + gRPC 通道是否可用共同决定。
            let connected = info.state == "connected" && info.kernel_running;
            Some(KernelHealth {
                process_running: connected,
                api_ready: connected,
                proxy_port_open: connected,
                source: if connected {
                    crate::shared::system::kernel_health::HealthSource::ManagedProcess
                } else {
                    crate::shared::system::kernel_health::HealthSource::None
                },
            })
        })
    }

    fn installation(&self, _app: &AppHandle) -> BoxFuture<'_, KernelInstallation> {
        Box::pin(async move {
            // 内核以 AAR 形式打进 APK：不存在「文件被删了」「文件读不出版本」这两种状态。
            KernelInstallation {
                state: InstallState::Installed,
                version: None,
                detail: None,
                kernel_path: "libbox.aar (进程内)".to_string(),
            }
        })
    }

    fn auto_manage(&self, app: &AppHandle, force_restart: bool, reason: &str) -> BoxFuture<'_, ()> {
        let app = app.clone();
        let reason = reason.to_string();
        Box::pin(async move {
            // 语义与桌面端一致：内核没跑就启动，跑着就按新配置重载。
            // 桌面端是「拉起外置进程」，移动端是「进程内 libbox + VPN」。
            let running = info(&app).await.map(|i| i.kernel_running).unwrap_or(false);

            let result = if running {
                // 内核已在跑：用新配置重载，不重建 TUN、不打断现有连接
                reload_kernel(&app).await
            } else {
                // 内核没跑：完整启动（含 VPN 权限申请与 TUN 建立）
                mobile_start_kernel(app.clone()).await
            };

            if let Err(e) = result {
                tracing::warn!("内核自动管理({})失败: {}", reason, e);
            }
            let _ = force_restart;
        })
    }

    fn select_kernel(
        &self,
        _app: &AppHandle,
        target: KernelKind,
    ) -> BoxFuture<'_, Result<KernelSelectionOutcome, String>> {
        Box::pin(async move {
            // 移动端只有进程内 sing-box，Mihomo 偏好保持当前内核并用兼容配置运行。
            let active_kernel = if target == KernelKind::SingBox {
                KernelKind::SingBox
            } else {
                crate::shared::system::kernel_selection::cached_kind()
            };
            if target == KernelKind::SingBox {
                crate::shared::system::kernel_selection::set_cached_kind(KernelKind::SingBox);
            }
            Ok(KernelSelectionOutcome {
                active_kernel,
                switched: false,
            })
        })
    }
}

/// 移动端启动期准备：注入工作目录（应用私有目录）。
///
/// ## 为什么工作目录必须是 `filesDir`
///
/// 先澄清一个容易搞错的事实（实测于 Android 17 模拟器）：
/// Tauri 的 `app_data_dir()` 在 Android 上是
/// **`/data/user/0/<包名>`**（= `Context.getApplicationInfo().dataDir`），
/// 不是 `filesDir`，也不是 `filesDir/{identifier}`。
///
/// 而 libbox 的 `basePath` 与旧安卓应用的数据目录都是
/// `Context.getFilesDir()` = **`<dataDir>/files`**：
///
/// - `filesDir/singbox.json` —— sing-box 配置
/// - `filesDir/subscriptions.json` —— 订阅列表
///
/// 所以工作目录取 `<dataDir>/files`：
///
/// - 与 libbox 的 `basePath` 同一棵树；
/// - 旧应用的数据原地可见，迁移只需「读旧文件 → 写新存储」；
/// - 目录由系统创建、应用可写。
///
/// ⚠️ 曾经写成 `app_data_dir().parent()`，得到的是 `/data/user/0` ——
/// 那是**所有应用共享的父目录**，不可写：
/// 配置被写到 `/data/user/0/sing-box/config.json` → `Permission denied`，
/// 内核永远启动不了（模拟器实测）。
pub fn setup<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager;

    match app.path().app_data_dir() {
        Ok(dir) => {
            // `app_data_dir()` = `<dataDir>`；`filesDir` = `<dataDir>/files`。
            //
            // ⚠️ 不能只判断 `is_dir()`：Android 的 `files/` 是**惰性创建**的
            // （第一次调用 `Context.getFilesDir()` 时才建）。应用刚安装、
            // 还没人碰过 filesDir 时它并不存在——实测新装后启动，
            // `is_dir()` 为 false 会回落到 `<dataDir>`，于是：
            // - 配置写到 `<dataDir>/sing-box/`（与 libbox 的 basePath 分家）；
            // - **旧安卓应用放在 `files/` 根下的订阅/配置看不见，迁移静默漏掉**。
            //
            // 所以这里主动建一次（应用对 `<dataDir>` 有写权限），
            // 建不出来才退回 `<dataDir>`。
            let files_dir = dir.join("files");
            let work_dir = if files_dir.is_dir() || std::fs::create_dir_all(&files_dir).is_ok() {
                files_dir
            } else {
                tracing::warn!("无法创建 filesDir，回落到应用数据目录: {}", dir.display());
                dir
            };
            if crate::shared::utils::app_util::set_work_dir_override(work_dir.clone()) {
                tracing::info!("移动端工作目录已注入: {}", work_dir.display());
            } else {
                tracing::warn!(
                    "移动端工作目录已被注入过，忽略本次设置: {}",
                    work_dir.display()
                );
            }
        }
        Err(e) => {
            tracing::error!("解析移动端应用数据目录失败: {}", e);
        }
    }
}

/// 移动端的「连接」命令：生成配置 → 让 Kotlin 建立 TUN 并启动进程内内核。
///
/// 桌面端对应的是 `kernel_start_enhanced`（外置进程），
/// 两者的**配置生成逻辑完全共用**（`shared::system::config_service`），
/// 差别只在最后一步「谁来启动内核」。
pub async fn mobile_start_kernel(app: AppHandle) -> Result<(), String> {
    // 1) 生成并落盘配置（共享逻辑，与桌面端同一条路径）
    let config_path = prepare_config(&app).await?;

    // 2) 让 Kotlin 申请 VPN 权限、建立 TUN、启动内核
    start(&app, &config_path.to_string_lossy()).await?;

    // 3) 启动事件中继：状态 / 日志 / 连接 / 代理组 → Tauri event（与桌面端同一份实现）
    //    内核刚起来时 socket 可能还没就绪，失败只告警——前端的状态轮询会兜底。
    if let Err(e) = start_event_relay(&app).await {
        tracing::warn!("启动事件中继失败（状态轮询仍可用）: {}", e);
    }
    Ok(())
}

/// 生成并落盘活动配置，返回配置路径。
///
/// 与桌面端同一条路径（`shared::system::config_service::ensure_singbox_config`），
/// 因此两端生成的配置语义完全一致。
async fn prepare_config(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    crate::shared::system::config_service::ensure_singbox_config(app).await?;

    let app_config =
        crate::shared::storage::enhanced_storage_service::db_get_app_config(app.clone())
            .await
            .map_err(|e| format!("获取应用配置失败: {}", e))?;
    Ok(app_config
        .active_config_path
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| crate::constants::paths::get_config_dir().join("config.json")))
}

/// 用新配置**重载**运行中的内核（不重建 TUN，不打断现有连接）。
///
/// 订阅更新、设置变更、内核主动请求重载都走这里。
async fn reload_kernel(app: &AppHandle) -> Result<(), String> {
    let config_path = prepare_config(app).await?;
    let content = std::fs::read_to_string(&config_path)
        .map_err(|e| format!("读取配置失败 ({}): {}", config_path.display(), e))?;
    reload(app, &content).await
}

/// 移动端的「断开」命令。
pub async fn mobile_stop_kernel(app: AppHandle) -> Result<(), String> {
    stop(&app).await
}

/// 移动端的内核运行状态（供前端展示）。
pub async fn mobile_kernel_status(app: AppHandle) -> Result<serde_json::Value, String> {
    let info = info(&app).await?;
    Ok(serde_json::json!({
        "state": info.state,
        "last_error": info.last_error,
        "kernel_running": info.kernel_running,
        "command_socket": info.command_socket,
        "files_dir": info.files_dir,
    }))
}

/// 若内核请求过重载配置，就用新配置重载它。
///
/// 内核的 `serviceReload()` 回调运行在 Go 线程上且要求同步返回，
/// 因此 Kotlin 侧只能**打标记**（`VpnConfigProvider.markReloadRequested`），
/// 由这里在轮询时消费并真正执行重载。
///
/// 返回是否执行了重载。
pub async fn mobile_reload_if_requested(app: AppHandle) -> Result<bool, String> {
    if !consume_reload_request(&app).await {
        return Ok(false);
    }
    match reload_kernel(&app).await {
        Ok(()) => Ok(true),
        Err(e) => {
            tracing::warn!("按内核请求重载配置失败: {}", e);
            Ok(false)
        }
    }
}

/// 读取旧安卓应用的设置（SharedPreferences）。
///
/// Android 的私有 XML 格式只有 Kotlin 侧读得稳，因此由插件取出，
/// 再交给 Rust 落库。
pub async fn read_legacy_settings(app: &AppHandle) -> Result<LegacySettings, String> {
    let handle = plugin_handle(app)?;
    // 必须用结构体接收：Kotlin 侧 resolve 的是 JSON **对象**，
    // 用 `String` 接收会报 `invalid type: map, expected a string`。
    //
    // 用异步版 + 超时：同步版是**无超时**的阻塞等待，插件无响应时会永久
    // 占住一个 tokio worker（启动链上因此卡死）。
    match tokio::time::timeout(
        PLUGIN_CALL_TIMEOUT,
        handle
            .run_mobile_plugin_async::<LegacySettings>("readLegacySettings", serde_json::json!({})),
    )
    .await
    {
        Ok(result) => result.map_err(|e| format!("读取旧设置失败: {}", e)),
        Err(_) => Err(format!(
            "读取旧设置超时（{}s）",
            PLUGIN_CALL_TIMEOUT.as_secs()
        )),
    }
}

/// 把旧设置导入本应用的数据库。
pub async fn mobile_import_legacy_settings(app: AppHandle) -> Result<bool, String> {
    let settings = read_legacy_settings(&app).await?;
    if settings.is_empty() {
        return Ok(false);
    }
    crate::mobile::legacy_migration::apply_legacy_settings(&app, &settings).await?;
    Ok(true)
}
