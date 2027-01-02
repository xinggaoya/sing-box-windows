//! 内核适配器契约：按活跃内核分派控制面、诊断与启动生命周期。
//!
//! 背景：多内核支持初期，每个 Tauri 命令都在函数内写
//! `if mihomo_api::is_active(&app).await { return mihomo_api::xxx(...) } ...`，
//! `else` 默认落到 sing-box。新增第三个内核时这些分支不会编译报错，只会静默走错。
//!
//! 现在改为：
//! - 每个内核在 `kernels/<id>/` 下实现 [`KernelAdapter`]；
//! - [`adapter_for`] 用穷尽 `match` 把内核映射到实现，新增 `KernelKind` 变体时
//!   编译器会强制补全；
//! - Tauri 命令只做「取活跃适配器 → 转发」，不再包含内核判断。
//!
//! 平台差异（桌面外置进程 / 移动端进程内 libbox）继续由
//! [`crate::shared::system::kernel_runtime::KernelRuntime`] 承接；本契约只描述
//! 「这个内核的控制 API、诊断与启动配置怎么操作」。

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::kernel_runtime::BoxFuture;
use crate::shared::system::kernel_selection;
use crate::singbox_api::{
    ClashModeStatus, DeprecatedWarnings, Groups, LogLevel, NetworkQualityResult,
    NetworkQualityTestRequest, OutboundList, ServiceStatusSnapshot, StunTestResult,
};
use kernel_contract::KernelKind;
use singbox_core::tun_profile::TunProxyOptions;
use std::path::PathBuf;
use tauri::AppHandle;

use super::kernels;
use super::route_rule_reader::RouteRuleList;

/// 启动前配置准备所需的运行态上下文（由平台壳在启动流程中构造）。
#[derive(Debug, Clone)]
pub struct LaunchContext {
    pub api_port: u16,
    pub proxy_port: u16,
    pub allow_lan_access: bool,
    pub prefer_ipv6: bool,
    pub tun_enabled: bool,
    pub tun_options: TunProxyOptions,
}

/// 控制 API 就绪探测结果。
#[derive(Debug, Clone)]
pub struct ApiProbe {
    pub version: String,
    /// sing-box gRPC 协议版本；该内核没有对应概念时为 `None`。
    pub api_version: Option<i32>,
}

/// 启动配置准备失败（由适配器给出诊断字段，平台壳原样上报）。
#[derive(Debug, Clone)]
pub struct LaunchFailure {
    pub code: &'static str,
    pub message: &'static str,
    pub source: &'static str,
    pub detail: String,
}

impl LaunchFailure {
    pub fn new(
        code: &'static str,
        message: &'static str,
        source: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message,
            source,
            detail: detail.into(),
        }
    }
}

/// 单个内核的控制面、状态诊断与启动生命周期适配器。
pub trait KernelAdapter: Send + Sync {
    fn kind(&self) -> KernelKind;

    // ------------------------------------------------------------------
    // 控制面（对应前端代理 / 连接 / 日志 / 出站等命令）
    // ------------------------------------------------------------------

    fn version<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<String, String>>;

    fn groups<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<Groups, String>>;

    fn select_outbound<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
        proxy: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn url_test<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn proxy_delay<'a>(
        &'a self,
        app: &'a AppHandle,
        proxy: &'a str,
    ) -> BoxFuture<'a, Result<i32, String>>;

    fn close_all_connections<'a>(&'a self, app: &'a AppHandle)
        -> BoxFuture<'a, Result<(), String>>;

    fn close_connection<'a>(
        &'a self,
        app: &'a AppHandle,
        id: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn clash_mode_status<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<ClashModeStatus, String>>;

    fn set_clash_mode<'a>(
        &'a self,
        app: &'a AppHandle,
        mode: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn set_group_expand<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
        is_expand: bool,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn started_at<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<i64, String>>;

    fn outbounds<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<OutboundList, String>>;

    fn deprecated_warnings<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<DeprecatedWarnings, String>>;

    fn clear_logs<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<(), String>>;

    fn default_log_level<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<LogLevel, String>>;

    fn probe_service_status<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<ServiceStatusSnapshot, String>>;

    // ------------------------------------------------------------------
    // 状态 / 诊断
    // ------------------------------------------------------------------

    /// 探测控制 API 是否就绪（超时由调用方控制，错误文案由适配器给出）。
    fn probe_api<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<ApiProbe, String>>;

    /// 探测超时文案里的 API 名称（例如 `gRPC` / `Mihomo API`）。
    fn probe_label(&self) -> &'static str;

    fn network_quality_test<'a>(
        &'a self,
        app: &'a AppHandle,
        request: NetworkQualityTestRequest,
    ) -> BoxFuture<'a, Result<NetworkQualityResult, String>>;

    fn stun_test<'a>(
        &'a self,
        app: &'a AppHandle,
        server: Option<String>,
        outbound_tag: Option<String>,
    ) -> BoxFuture<'a, Result<StunTestResult, String>>;

    /// 读活动配置里的路由规则（失败必须返回 `Err`，不能伪装成空列表）。
    fn route_rules<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<RouteRuleList, String>>;

    /// 订阅页「查看/编辑当前配置」展示的配置文本（Mihomo 为原生 YAML）。
    fn current_config_text<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<String, String>>;

    /// 健康检查使用的配置文件路径。
    fn active_config_file<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<PathBuf, String>>;

    /// 健康巡检使用的 API 就绪探测。
    fn is_api_ready<'a>(
        &'a self,
        app: &'a AppHandle,
        api_port: u16,
    ) -> BoxFuture<'a, Result<bool, String>>;

    // ------------------------------------------------------------------
    // 启动生命周期（桌面编排器使用；移动端只走控制面与状态）
    // ------------------------------------------------------------------

    /// 启动前配置准备（只写配置，不启动进程 / 不开 OS 代理）。
    fn prepare_start<'a>(
        &'a self,
        app: &'a AppHandle,
        ctx: &'a LaunchContext,
    ) -> BoxFuture<'a, Result<(), LaunchFailure>>;

    /// 解析本次启动实际传给内核的配置文件路径（必要时生成运行时配置）。
    fn resolve_start_config_path<'a>(
        &'a self,
        app: &'a AppHandle,
        ctx: &'a LaunchContext,
    ) -> BoxFuture<'a, Result<PathBuf, LaunchFailure>>;

    /// 启动稳定性校验的最多尝试次数（首次启动需要下载地理库等场景会放宽）。
    fn startup_max_checks(&self) -> u8;

    /// 启动该内核的事件中继（把内核事件映射为统一 Tauri 事件）。
    fn start_event_relay<'a>(
        &'a self,
        app: &'a AppHandle,
        api_port: u16,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// 守护自愈 L2：把手动选择切到自动选择组，返回被切掉的原节点 tag 列表。
    fn fallback_to_auto_group<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Vec<String>>;

    /// 启动前配置门禁：按当前活跃内核校验配置文件。
    fn validate_config<'a>(
        &'a self,
        app: &'a AppHandle,
        config_path: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// 进程管理器 spawn 前对具体配置文件做一次同步校验。
    fn validate_config_file(
        &self,
        config_path: &std::path::Path,
    ) -> Result<crate::shared::config_validator::ValidationOutcome, String>;
}

/// 按内核类型取适配器（穷尽 `match`，新增内核时编译器强制补全）。
pub fn adapter_for(kind: KernelKind) -> Result<&'static dyn KernelAdapter, String> {
    match kind {
        KernelKind::SingBox => Ok(kernels::singbox::adapter()),
        #[cfg(desktop)]
        KernelKind::Mihomo => Ok(kernels::mihomo::adapter()),
        #[cfg(not(desktop))]
        KernelKind::Mihomo => Err("当前平台不支持 Mihomo 内核".to_string()),
    }
}

/// 当前活跃内核的适配器。
///
/// 正常路径读取进程内缓存（不读库）；若缓存尚未由存储加载 / 内核切换流程赋值
/// （例如前端命令早于异步存储初始化到达），先等待一次配置读取再解析，
/// 避免把 Mihomo 用户误判成默认的 sing-box。
pub async fn active_adapter(app: &AppHandle) -> Result<&'static dyn KernelAdapter, String> {
    if !kernel_selection::is_initialized() {
        if let Ok(config) = db_get_app_config(app.clone()).await {
            kernel_selection::set_cached_kind(KernelKind::parse(&config.active_kernel));
        }
    }
    adapter_for(kernel_selection::cached_kind())
}
