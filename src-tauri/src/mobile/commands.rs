//! 移动端命令的**跨平台门面**。
//!
//! # 为什么需要这一层
//!
//! 移动端的具体实现是**平台特定**的：安卓走 Tauri 插件 → Kotlin 的
//! `VpnService` + 进程内 libbox；iOS 将来走 Network Extension + Swift。
//!
//! 但命令的**注册**必须跨平台统一：`lib.rs` 里用 `#[cfg(not(desktop))]`
//! 注册移动端命令，如果命令函数本身只在 `target_os = "android"` 下存在，
//! 那么 iOS target 直接编译不过——iOS 的落点就永远只是文档里的一句话。
//!
//! 这一层把「命令名与语义」固定下来，把「怎么做」交给平台实现：
//!
//! - 安卓：`mobile::android::*`；
//! - iOS：`mobile::ios::*`（尚未接入 VPN 扩展，返回明确错误而不是编译失败）；
//! - 其余平台：返回「该平台不支持」。
//!
//! 这样新增一个移动端平台时，只需实现该平台的模块，命令集与前端不用动。

use tauri::AppHandle;

/// 用系统安装器打开已下载的 APK（移动端）。
///
/// 不是 `#[tauri::command]`：它由共享层的应用内更新流程调用，
/// 共享层不得直接依赖 `mobile::android`（平台模块只能经本门面分派）。
pub async fn install_apk(app: &AppHandle, apk_path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        crate::mobile::android::install_apk(app, apk_path).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, apk_path);
        Err(crate::mobile::commands::unsupported_platform("安装 APK"))
    }
}

/// 启动内核（移动端）。
#[tauri::command]
pub async fn mobile_start_kernel(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        crate::mobile::android::mobile_start_kernel(app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err(crate::mobile::commands::unsupported_platform("启动内核"))
    }
}

/// 停止内核（移动端）。
#[tauri::command]
pub async fn mobile_stop_kernel(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        crate::mobile::android::mobile_stop_kernel(app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err(crate::mobile::commands::unsupported_platform("停止内核"))
    }
}

/// 查询内核运行状态（移动端）。
#[tauri::command]
pub async fn mobile_kernel_status(app: AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        crate::mobile::android::mobile_kernel_status(app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err(crate::mobile::commands::unsupported_platform(
            "查询内核状态",
        ))
    }
}

/// 若内核请求过重载配置，就用新配置重载它。
#[tauri::command]
pub async fn mobile_reload_if_requested(app: AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    {
        crate::mobile::android::mobile_reload_if_requested(app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err(crate::mobile::commands::unsupported_platform(
            "重载内核配置",
        ))
    }
}

/// 导入旧安卓应用的 SharedPreferences 设置。
#[tauri::command]
pub async fn mobile_import_legacy_settings(app: AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    {
        crate::mobile::android::mobile_import_legacy_settings(app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err(crate::mobile::commands::unsupported_platform("导入旧设置"))
    }
}

/// 该平台尚未接入时的统一错误文案。
///
/// 明确报错而不是静默返回默认值——「静默失败」会让人以为是内核的问题。
#[cfg(not(target_os = "android"))]
pub(crate) fn unsupported_platform(action: &str) -> String {
    format!("当前平台暂不支持：{}", action)
}

/// 移动端连接内核命令通道的传输层。
///
/// 安卓：进程内 libbox 的 `command.sock`（unix socket）+ 原生 gRPC。
/// iOS：尚未接入，返回明确错误。
///
/// 共享层（事件中继、代理查询、订阅模式切换）通过这个函数拿传输，
/// 因此**不需要**知道当前是哪个移动端平台。
#[cfg(not(desktop))]
pub async fn native_transport(
    app: &tauri::AppHandle,
) -> Result<std::sync::Arc<dyn singbox_api::transport::GrpcTransport>, String> {
    #[cfg(target_os = "android")]
    {
        let info = crate::mobile::android::info(app).await?;
        let transport = crate::mobile::android::native_transport(&info)?;
        Ok(std::sync::Arc::new(transport))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err(unsupported_platform("连接内核命令通道"))
    }
}
