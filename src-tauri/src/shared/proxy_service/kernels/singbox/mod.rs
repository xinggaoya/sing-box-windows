//! sing-box 内核适配器（官方 1.14+ gRPC API，桌面与移动端共用）。
//!
//! 桌面端连接外置进程的 TCP 端口（gRPC-Web），移动端连接进程内 libbox 的
//! unix socket（原生 gRPC）；传输差异封装在 [`api::make_handle_async`]。

pub mod api;
pub(crate) mod relay;

pub use api::begin_api_drain;

use super::super::adapter::{ApiProbe, KernelAdapter, LaunchContext, LaunchFailure};
use super::super::route_rule_reader::{parse_route_rules, RouteRuleList};
use crate::constants::{common::messages, paths};
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::config_service;
use crate::shared::system::kernel_runtime::BoxFuture;
use crate::shared::system::proxy_runtime::{
    update_dns_strategy, write_inbounds_to_config, ProxyRuntimeState,
};
use crate::shared::utils::kernel_error::classify_runtime_start_failure;
use crate::singbox_api::{
    ClashModeStatus, DeprecatedWarnings, Groups, LogLevel, NetworkQualityResult,
    NetworkQualityTestRequest, OutboundList, ServiceStatusSnapshot, StunTestResult,
};
use api::make_handle_async;
use kernel_contract::KernelKind;
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;
use tauri::AppHandle;
use tracing::{debug, info, warn};

struct SingBoxAdapter;

static ADAPTER: SingBoxAdapter = SingBoxAdapter;

pub fn adapter() -> &'static dyn KernelAdapter {
    &ADAPTER
}

/// 活动配置路径（`active_config_path`，未设置时回落默认 `<work>/sing-box/config.json`）。
async fn resolve_active_config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let app_config = db_get_app_config(app.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    Ok(app_config
        .active_config_path
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::get_config_dir().join("config.json")))
}

async fn read_route_rules(app: &AppHandle) -> Result<RouteRuleList, String> {
    let app_config = db_get_app_config(app.clone())
        .await
        .map_err(|e| format!("读取应用配置失败: {}", e))?;
    let config_path = match app_config.active_config_path.as_deref() {
        Some(path) if !path.trim().is_empty() => PathBuf::from(path),
        _ => return Err("未找到活动配置文件路径".to_string()),
    };
    if !config_path.exists() {
        return Err(format!("活动配置文件不存在: {}", config_path.display()));
    }

    let content =
        std::fs::read_to_string(&config_path).map_err(|e| format!("读取活动配置失败: {}", e))?;
    let config: Value =
        serde_json::from_str(&content).map_err(|e| format!("解析活动配置失败: {}", e))?;

    // route.rules 缺失或不是数组 → 明确报错，而不是回一个空列表。
    // 常见原因：活动配置是订阅的原始配置（未经本程序渲染），或内核根本没启用路由模块。
    let rules = config
        .get("route")
        .and_then(|route| route.get("rules"))
        .filter(|rules| rules.is_array());
    match rules {
        Some(rules) => Ok(parse_route_rules(rules)),
        None => Err("当前活动配置中没有 route.rules（可能使用了订阅原始配置）".to_string()),
    }
}

impl KernelAdapter for SingBoxAdapter {
    fn kind(&self) -> KernelKind {
        KernelKind::SingBox
    }

    fn version<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_version()
                .await
                .map(|(v, _)| v)
                .map_err(|e| format!("获取内核版本失败: {}", e))
        })
    }

    fn groups<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<Groups, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_groups_snapshot()
                .await
                .map_err(|e| format!("获取节点组失败: {}", e))
        })
    }

    fn select_outbound<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
        proxy: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .select_outbound(group, proxy)
                .await
                .map_err(|e| format!("切换节点失败: {}", e))
        })
    }

    fn url_test<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .url_test(group)
                .await
                .map_err(|e| format!("触发测速失败: {}", e))
        })
    }

    fn proxy_delay<'a>(
        &'a self,
        _app: &'a AppHandle,
        _proxy: &'a str,
    ) -> BoxFuture<'a, Result<i32, String>> {
        // sing-box 1.14 gRPC 没有单节点测速 RPC；能力矩阵 `node_delay_test = false`
        // 让前端隐藏按钮，这里保留兜底错误。
        Box::pin(async move { Err("当前 sing-box 内核不支持单节点延迟测试".to_string()) })
    }

    fn close_all_connections<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .close_all_connections()
                .await
                .map_err(|e| format!("关闭所有连接失败: {}", e))
        })
    }

    fn close_connection<'a>(
        &'a self,
        app: &'a AppHandle,
        id: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .close_connection(id)
                .await
                .map_err(|e| format!("关闭连接失败: {}", e))
        })
    }

    fn clash_mode_status<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<ClashModeStatus, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_clash_mode_status()
                .await
                .map_err(|e| format!("获取 Clash 模式失败: {}", e))
        })
    }

    fn set_clash_mode<'a>(
        &'a self,
        app: &'a AppHandle,
        mode: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .set_clash_mode(mode)
                .await
                .map_err(|e| format!("切换 Clash 模式失败: {}", e))
        })
    }

    fn set_group_expand<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
        is_expand: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .set_group_expand(group, is_expand)
                .await
                .map_err(|e| format!("设置组展开状态失败: {}", e))
        })
    }

    fn started_at<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<i64, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_started_at()
                .await
                .map_err(|e| format!("获取启动时间失败: {}", e))
        })
    }

    fn outbounds<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<OutboundList, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_outbounds()
                .await
                .map_err(|e| format!("获取出站列表失败: {}", e))
        })
    }

    fn deprecated_warnings<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<DeprecatedWarnings, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_deprecated_warnings()
                .await
                .map_err(|e| format!("获取弃用告警失败: {}", e))
        })
    }

    fn clear_logs<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .clear_logs()
                .await
                .map_err(|e| format!("清空内核日志失败: {}", e))
        })
    }

    fn default_log_level<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<LogLevel, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .get_default_log_level()
                .await
                .map_err(|e| format!("获取默认日志级别失败: {}", e))
        })
    }

    fn probe_service_status<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<ServiceStatusSnapshot, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .probe_service_status()
                .await
                .map_err(|e| format!("探测服务状态失败: {}", e))
        })
    }

    fn probe_api<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<ApiProbe, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone())
                .await
                .map_err(|e| format!("gRPC 探测失败: {}", e))?;
            let (version, api) = handle
                .get_version()
                .await
                .map_err(|e| format!("gRPC 探测失败: {}", e))?;
            if !crate::singbox_api::is_supported_api_version(api) {
                warn!(
                    "内核 gRPC API 版本 {} 低于最低支持版本 {}，部分功能不可用",
                    api,
                    crate::singbox_api::MIN_API_VERSION
                );
            } else if api > crate::singbox_api::LATEST_VERIFIED_API_VERSION {
                warn!(
                    "内核 gRPC API 版本 {} 高于已核对版本 {}，可能存在尚未适配的变更",
                    api,
                    crate::singbox_api::LATEST_VERIFIED_API_VERSION
                );
            }
            Ok(ApiProbe {
                version,
                api_version: Some(api),
            })
        })
    }

    fn probe_label(&self) -> &'static str {
        "gRPC"
    }

    fn network_quality_test<'a>(
        &'a self,
        app: &'a AppHandle,
        request: NetworkQualityTestRequest,
    ) -> BoxFuture<'a, Result<NetworkQualityResult, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .network_quality_test_with_options(&request)
                .await
                .map_err(|e| format!("网络质量测试失败: {}", e))
        })
    }

    fn stun_test<'a>(
        &'a self,
        app: &'a AppHandle,
        server: Option<String>,
        outbound_tag: Option<String>,
    ) -> BoxFuture<'a, Result<StunTestResult, String>> {
        Box::pin(async move {
            let (handle, _, _guard) = make_handle_async(app.clone()).await?;
            handle
                .stun_test(
                    server.as_deref().unwrap_or_default(),
                    outbound_tag.as_deref().unwrap_or_default(),
                )
                .await
                .map_err(|e| format!("STUN 测试失败: {}", e))
        })
    }

    fn route_rules<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<RouteRuleList, String>> {
        Box::pin(read_route_rules(app))
    }

    fn current_config_text<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let primary_path = resolve_active_config_path(app).await?;
            if !primary_path.exists() {
                return Err(messages::ERR_CONFIG_READ_FAILED.to_string());
            }
            std::fs::read_to_string(&primary_path)
                .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e))
        })
    }

    fn active_config_file<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<PathBuf, String>> {
        Box::pin(resolve_active_config_path(app))
    }

    fn is_api_ready<'a>(
        &'a self,
        _app: &'a AppHandle,
        api_port: u16,
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let client = crate::shared::utils::http_client::get_client();
            let api_url = format!("http://127.0.0.1:{}/version", api_port);
            Ok(matches!(
                client
                    .get(&api_url)
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await,
                Ok(response) if response.status().is_success()
            ))
        })
    }

    fn prepare_start<'a>(
        &'a self,
        app: &'a AppHandle,
        ctx: &'a LaunchContext,
    ) -> BoxFuture<'a, Result<(), LaunchFailure>> {
        Box::pin(async move {
            config_service::ensure_singbox_config(app)
                .await
                .map_err(|e| {
                    let detail = format!("准备内核配置失败: {}", e);
                    LaunchFailure::new(
                        classify_runtime_start_failure(&detail),
                        "内核启动前配置准备失败",
                        "kernel.runtime.prepare_config",
                        detail,
                    )
                })?;
            if let Err(e) =
                config_service::update_singbox_ports(app.clone(), ctx.proxy_port, ctx.api_port)
                    .await
            {
                warn!("更新端口配置失败: {}", e);
            }

            // 启动前仅写入 inbound 配置，不开启 OS 系统代理。
            // OS 代理在内核端口真正监听后再开启，避免代理指向尚未就绪的端口。
            let state = ProxyRuntimeState {
                proxy_port: ctx.proxy_port,
                allow_lan_access: ctx.allow_lan_access,
                system_proxy_enabled: false,
                tun_enabled: ctx.tun_enabled,
                system_proxy_bypass: String::new(),
                tun_options: ctx.tun_options.clone(),
            };
            write_inbounds_to_config(app, &state).await.map_err(|e| {
                LaunchFailure::new(
                    "KERNEL_START_FAILED",
                    "应用代理配置失败",
                    "kernel.runtime.apply_proxy",
                    format!("应用代理配置失败: {}", e),
                )
            })?;

            if let Err(e) = update_dns_strategy(app, ctx.prefer_ipv6).await {
                warn!("更新DNS策略失败: {}", e);
            }

            // 启动内核前检查磁盘日志大小，超过阈值则滚动，避免 sing-box.log 无限增长。
            let log_path = PathBuf::from(singbox_core::config::common::kernel_log_output_path(
                &paths::get_kernel_work_dir_for(KernelKind::SingBox),
            ));
            crate::shared::utils::log_rotation::rotate_if_needed(&log_path);
            Ok(())
        })
    }

    fn resolve_start_config_path<'a>(
        &'a self,
        app: &'a AppHandle,
        _ctx: &'a LaunchContext,
    ) -> BoxFuture<'a, Result<PathBuf, LaunchFailure>> {
        Box::pin(async move {
            resolve_active_config_path(app).await.map_err(|e| {
                LaunchFailure::new(
                    "KERNEL_CONFIG_MISSING",
                    "无法解析当前生效配置",
                    "kernel.runtime.resolve_config_path",
                    format!("解析当前生效配置路径失败: {}", e),
                )
            })
        })
    }

    fn startup_max_checks(&self) -> u8 {
        10
    }

    fn start_event_relay<'a>(
        &'a self,
        app: &'a AppHandle,
        api_port: u16,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            #[cfg(desktop)]
            {
                let handle = crate::singbox_api::ApiClientHandle::new(
                    crate::singbox_api::ApiClientConfig::localhost(api_port),
                )
                .map_err(|e| format!("创建 sing-box gRPC 客户端失败: {}", e))?;
                relay::start(app.clone(), handle).await
            }
            #[cfg(not(desktop))]
            {
                let _ = (app, api_port);
                Err("移动端事件中继由原生传输层启动".to_string())
            }
        })
    }

    fn fallback_to_auto_group<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Vec<String>> {
        Box::pin(async move {
            const ACTION_TIMEOUT: Duration = Duration::from_secs(8);
            let Ok((handle, _, _guard)) = make_handle_async(app.clone()).await else {
                return Vec::new();
            };
            let groups =
                match tokio::time::timeout(ACTION_TIMEOUT, handle.get_groups_snapshot()).await {
                    Ok(Ok(groups)) => groups,
                    Ok(Err(err)) => {
                        warn!("自愈 L2：获取节点组失败: {}", err);
                        return Vec::new();
                    }
                    Err(_) => {
                        warn!("自愈 L2：获取节点组超时");
                        return Vec::new();
                    }
                };

            let Some(manual) = groups
                .group
                .iter()
                .find(|g| g.tag == singbox_core::config::common::TAG_MANUAL)
            else {
                return Vec::new();
            };
            if manual.selected == singbox_core::config::common::TAG_AUTO {
                debug!("自愈 L2：当前已是自动选择，跳过切换");
                return Vec::new();
            }

            let previous = manual.selected.clone();
            // 先触发自动选择组测速，确保切换过去时它已挑选出可用节点。
            if let Err(err) = tokio::time::timeout(
                ACTION_TIMEOUT,
                handle.url_test(singbox_core::config::common::TAG_AUTO),
            )
            .await
            {
                warn!("自愈 L2：触发自动选择测速失败（继续尝试切换）: {:?}", err);
            }
            match tokio::time::timeout(
                ACTION_TIMEOUT,
                handle.select_outbound(
                    singbox_core::config::common::TAG_MANUAL,
                    singbox_core::config::common::TAG_AUTO,
                ),
            )
            .await
            {
                Ok(Ok(())) => {
                    info!("自愈 L2：节点 [{}] 疑似不可用，已切换到自动选择", previous);
                    vec![previous]
                }
                Ok(Err(err)) => {
                    warn!("自愈 L2：切换到自动选择失败: {}", err);
                    Vec::new()
                }
                Err(_) => {
                    warn!("自愈 L2：切换到自动选择超时");
                    Vec::new()
                }
            }
        })
    }

    fn validate_config<'a>(
        &'a self,
        app: &'a AppHandle,
        config_path: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let app_config = db_get_app_config(app.clone())
                .await
                .map_err(|e| format!("获取应用配置失败: {}", e))?;
            let kernel_path = paths::get_kernel_path_for(KernelKind::SingBox);
            if !kernel_path.exists() {
                return Err(messages::ERR_KERNEL_NOT_FOUND.to_string());
            }

            let path = if config_path.is_empty() {
                if let Some(path_str) = app_config.active_config_path {
                    path_str
                } else {
                    paths::get_kernel_config_path_for(KernelKind::SingBox)
                        .to_string_lossy()
                        .to_string()
                }
            } else {
                config_path.to_string()
            };

            if !std::path::Path::new(&path).exists() {
                return Err(format!("配置文件不存在: {}", path));
            }

            let mut cmd = tokio::process::Command::new(kernel_path);
            cmd.arg("check").arg("--config").arg(path);

            #[cfg(target_os = "windows")]
            cmd.creation_flags(crate::constants::core::process::CREATE_NO_WINDOW);

            let output = cmd
                .output()
                .await
                .map_err(|e| format!("执行配置检查命令失败: {}", e))?;

            if !output.status.success() {
                let error = String::from_utf8_lossy(&output.stderr);
                return Err(format!("配置检查失败: {}", error));
            }

            Ok(())
        })
    }

    fn validate_config_file(
        &self,
        config_path: &std::path::Path,
    ) -> Result<crate::shared::config_validator::ValidationOutcome, String> {
        crate::shared::config_validator::validate_singbox_config(config_path)
    }
}
