//! Mihomo（Clash.Meta）内核适配器（Clash REST API + WebSocket，桌面端）。
//!
//! 控制面模型映射在 [`api`]，网络质量回退在 [`quality`]，事件中继在 [`relay`]。

mod api;
mod quality;
mod relay;

use super::super::adapter::{ApiProbe, KernelAdapter, LaunchContext, LaunchFailure};
use super::super::route_rule_reader::{parse_mihomo_route_rules, RouteRuleList};
use crate::constants::{common::messages, paths};
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::kernel_runtime::BoxFuture;
use crate::singbox_api::{
    ClashModeStatus, DeprecatedWarnings, Groups, LogLevel, NetworkQualityResult,
    NetworkQualityTestRequest, OutboundList, ServiceStatusSnapshot, StunTestResult,
};
use kernel_contract::KernelKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tracing::{info, warn};

struct MihomoAdapter;

static ADAPTER: MihomoAdapter = MihomoAdapter;

pub fn adapter() -> &'static dyn KernelAdapter {
    &ADAPTER
}

async fn urltest_url(app: &AppHandle) -> String {
    db_get_app_config(app.clone())
        .await
        .map(|config| config.singbox_urltest_url)
        .unwrap_or_else(|_| "http://cp.cloudflare.com/generate_204".to_string())
}

/// Mihomo 首次启动需下载 GeoSite / GeoIP 数据库，完成后目录下会出现这些文件。
fn geo_database_ready() -> bool {
    let work_dir = paths::get_kernel_work_dir_for(KernelKind::Mihomo);
    let Ok(entries) = std::fs::read_dir(&work_dir) else {
        return false;
    };
    let mut has_geo_site = false;
    let mut has_geo_ip = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name == "geosite.dat" {
            has_geo_site = true;
        }
        if name == "geoip.dat" || name == "country.mmdb" {
            has_geo_ip = true;
        }
    }
    has_geo_site && has_geo_ip
}

async fn read_route_rules(app: &AppHandle) -> Result<RouteRuleList, String> {
    let compiled = paths::get_kernel_config_path_for(KernelKind::Mihomo);
    if !compiled.exists() {
        let _ =
            crate::shared::system::mihomo_runtime_config::prepare_mihomo_runtime_preview(app).await;
    }
    let path = paths::get_kernel_config_path_for(KernelKind::Mihomo);
    if !path.exists() {
        return Err(format!(
            "Mihomo 编译配置不存在（请先启动 Mihomo 内核）: {}",
            path.display()
        ));
    }
    let content =
        std::fs::read_to_string(&path).map_err(|e| format!("读取 Mihomo 配置失败: {}", e))?;
    let config = mihomo_core::parse_yaml(&content)?;
    Ok(parse_mihomo_route_rules(&config))
}

impl KernelAdapter for MihomoAdapter {
    fn kind(&self) -> KernelKind {
        KernelKind::Mihomo
    }

    fn version<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(api::version(app))
    }

    fn groups<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<Groups, String>> {
        Box::pin(api::groups(app))
    }

    fn select_outbound<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
        proxy: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(api::select_outbound(app, group, proxy))
    }

    fn url_test<'a>(
        &'a self,
        app: &'a AppHandle,
        group: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let url = urltest_url(app).await;
            api::url_test(app, group, &url, 5_000).await
        })
    }

    fn proxy_delay<'a>(
        &'a self,
        app: &'a AppHandle,
        proxy: &'a str,
    ) -> BoxFuture<'a, Result<i32, String>> {
        Box::pin(async move {
            let url = urltest_url(app).await;
            api::proxy_delay(app, proxy, &url, 5_000).await
        })
    }

    fn close_all_connections<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(api::close_all_connections(app))
    }

    fn close_connection<'a>(
        &'a self,
        app: &'a AppHandle,
        id: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(api::close_connection(app, id))
    }

    fn clash_mode_status<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<ClashModeStatus, String>> {
        Box::pin(api::clash_mode_status(app))
    }

    fn set_clash_mode<'a>(
        &'a self,
        app: &'a AppHandle,
        mode: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(api::set_clash_mode(app, mode))
    }

    fn set_group_expand<'a>(
        &'a self,
        _app: &'a AppHandle,
        _group: &'a str,
        _is_expand: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        // Mihomo 的组展开状态由前端本地持久化，无需写入内核。
        Box::pin(async move { Ok(()) })
    }

    fn started_at<'a>(&'a self, _app: &'a AppHandle) -> BoxFuture<'a, Result<i64, String>> {
        Box::pin(async move { Ok(api::started_at()) })
    }

    fn outbounds<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<OutboundList, String>> {
        Box::pin(api::outbounds(app))
    }

    fn deprecated_warnings<'a>(
        &'a self,
        _app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<DeprecatedWarnings, String>> {
        Box::pin(async move { Ok(api::deprecated_warnings()) })
    }

    fn clear_logs<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<(), String>> {
        // Mihomo 无服务端日志缓冲，通知前端清空本地日志即可。
        Box::pin(async move {
            let _ = app.emit("log-reset", serde_json::json!({ "defaultLevel": "info" }));
            Ok(())
        })
    }

    fn default_log_level<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<LogLevel, String>> {
        Box::pin(api::default_log_level(app))
    }

    fn probe_service_status<'a>(
        &'a self,
        app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<ServiceStatusSnapshot, String>> {
        Box::pin(api::service_status(app))
    }

    fn probe_api<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Result<ApiProbe, String>> {
        Box::pin(async move {
            let version = api::version(app)
                .await
                .map_err(|e| format!("Mihomo API 探测失败: {}", e))?;
            Ok(ApiProbe {
                version,
                api_version: None,
            })
        })
    }

    fn probe_label(&self) -> &'static str {
        "Mihomo API"
    }

    fn network_quality_test<'a>(
        &'a self,
        app: &'a AppHandle,
        request: NetworkQualityTestRequest,
    ) -> BoxFuture<'a, Result<NetworkQualityResult, String>> {
        Box::pin(quality::network_quality_test(app, request))
    }

    fn stun_test<'a>(
        &'a self,
        _app: &'a AppHandle,
        _server: Option<String>,
        _outbound_tag: Option<String>,
    ) -> BoxFuture<'a, Result<StunTestResult, String>> {
        Box::pin(async move { Err("当前 Mihomo 内核不支持 STUN 测试".to_string()) })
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
        // Mihomo 实际运行的是原生 Clash YAML（订阅侧的 *.mihomo.yaml，或旧订阅
        // 首次切换时编译出的兼容副本）。订阅页的「查看/编辑当前配置」必须展示
        // 这份文件，否则用户看到并保存的是 sing-box JSON，和内核真正加载的配置无关。
        Box::pin(async move {
            let app_config = db_get_app_config(app.clone())
                .await
                .map_err(|e| format!("获取应用配置失败: {}", e))?;
            let primary_path = app_config
                .active_config_path
                .map(PathBuf::from)
                .unwrap_or_else(|| paths::get_config_dir().join("config.json"));
            let native_path =
                crate::shared::system::mihomo_runtime_config::mihomo_native_path_for(&primary_path);
            if native_path.exists() {
                return std::fs::read_to_string(&native_path)
                    .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e));
            }
            let runtime_path = paths::get_kernel_config_path_for(KernelKind::Mihomo);
            if runtime_path.exists() {
                return std::fs::read_to_string(&runtime_path)
                    .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e));
            }
            Err("Mihomo 配置不存在（请先启动 Mihomo 内核）".to_string())
        })
    }

    fn active_config_file<'a>(
        &'a self,
        _app: &'a AppHandle,
    ) -> BoxFuture<'a, Result<PathBuf, String>> {
        Box::pin(async move { Ok(paths::get_kernel_config_path_for(KernelKind::Mihomo)) })
    }

    fn is_api_ready<'a>(
        &'a self,
        app: &'a AppHandle,
        _api_port: u16,
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move { Ok(self.version(app).await.is_ok()) })
    }

    fn prepare_start<'a>(
        &'a self,
        _app: &'a AppHandle,
        _ctx: &'a LaunchContext,
    ) -> BoxFuture<'a, Result<(), LaunchFailure>> {
        // Mihomo 的启动前配置准备在 `resolve_start_config_path` 里完成（运行时叠加）。
        Box::pin(async move { Ok(()) })
    }

    fn resolve_start_config_path<'a>(
        &'a self,
        app: &'a AppHandle,
        ctx: &'a LaunchContext,
    ) -> BoxFuture<'a, Result<PathBuf, LaunchFailure>> {
        Box::pin(async move {
            crate::shared::system::mihomo_runtime_config::prepare_mihomo_runtime_config(
                app,
                ctx.proxy_port,
                ctx.api_port,
                ctx.allow_lan_access,
                ctx.prefer_ipv6,
                ctx.tun_enabled,
                &ctx.tun_options,
            )
            .await
            .map_err(|e| {
                LaunchFailure::new(
                    "KERNEL_CONFIG_INVALID",
                    "准备 Mihomo 配置失败",
                    "kernel.runtime.prepare_mihomo_config",
                    format!("准备 Mihomo 配置失败: {}", e),
                )
            })?;
            Ok(paths::get_kernel_config_path_for(KernelKind::Mihomo))
        })
    }

    fn startup_max_checks(&self) -> u8 {
        // 首次启动需要下载 GeoSite / GeoIP 数据库（经镜像可能耗时数十秒），
        // 此时放宽稳定窗口，避免把“正在下载地理库”误判成启动失败。
        if geo_database_ready() {
            10
        } else {
            90
        }
    }

    fn start_event_relay<'a>(
        &'a self,
        app: &'a AppHandle,
        api_port: u16,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(relay::start(app.clone(), api_port))
    }

    fn fallback_to_auto_group<'a>(&'a self, app: &'a AppHandle) -> BoxFuture<'a, Vec<String>> {
        // Mihomo 的分组名由订阅决定，不能假设存在「手动切换」/「自动选择」这类固定 tag；
        // 这里以第一个 `urltest` 组作为自动选择目标，遍历所有可选分组完成切换。
        Box::pin(async move {
            const ACTION_TIMEOUT: Duration = Duration::from_secs(8);
            let groups = match tokio::time::timeout(ACTION_TIMEOUT, api::groups(app)).await {
                Ok(Ok(groups)) => groups,
                Ok(Err(err)) => {
                    warn!("自愈 L2：获取 Mihomo 节点组失败: {}", err);
                    return Vec::new();
                }
                Err(_) => {
                    warn!("自愈 L2：获取 Mihomo 节点组超时");
                    return Vec::new();
                }
            };

            let Some(auto) = groups
                .group
                .iter()
                .find(|group| group.group_type == "urltest")
            else {
                return Vec::new();
            };
            let url = urltest_url(app).await;
            // 先触发自动选择组测速，确保切换过去时它已挑选出可用节点。
            if let Err(err) =
                tokio::time::timeout(ACTION_TIMEOUT, api::url_test(app, &auto.tag, &url, 5_000))
                    .await
            {
                warn!(
                    "自愈 L2：触发 Mihomo 自动选择测速失败（继续尝试切换）: {:?}",
                    err
                );
            }

            let mut previous = Vec::new();
            for group in groups.group.iter().filter(|group| {
                group.selectable
                    && group.items.iter().any(|item| item.tag == auto.tag)
                    && group.selected != auto.tag
            }) {
                match api::select_outbound(app, &group.tag, &auto.tag).await {
                    Ok(()) => {
                        info!(
                            "自愈 L2：Mihomo 分组 [{}] 已切换到自动选择 [{}]",
                            group.tag, auto.tag
                        );
                        previous.push(group.selected.clone());
                    }
                    Err(err) => {
                        warn!(
                            "自愈 L2：Mihomo 分组 [{}] 切换到 [{}] 失败: {}",
                            group.tag, auto.tag, err
                        );
                    }
                }
            }
            previous
        })
    }

    fn validate_config<'a>(
        &'a self,
        app: &'a AppHandle,
        _config_path: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let app_config = db_get_app_config(app.clone())
                .await
                .map_err(|e| format!("获取应用配置失败: {}", e))?;
            if !app_config
                .active_config_path
                .as_deref()
                .is_some_and(|path| Path::new(path).exists())
            {
                crate::shared::system::config_service::ensure_singbox_config(app)
                    .await
                    .map_err(|e| format!("准备基础配置失败: {}", e))?;
            }
            crate::shared::system::mihomo_runtime_config::prepare_mihomo_runtime_preview(app)
                .await?;
            let compiled = paths::get_kernel_config_path_for(KernelKind::Mihomo);
            let outcome = tokio::task::spawn_blocking(move || {
                crate::shared::config_validator::validate_mihomo_config(&compiled)
            })
            .await
            .map_err(|e| format!("配置校验任务异常: {}", e))??;
            match outcome {
                crate::shared::config_validator::ValidationOutcome::Invalid { summary, .. } => {
                    Err(format!("配置检查失败: {}", summary))
                }
                _ => Ok(()),
            }
        })
    }

    fn validate_config_file(
        &self,
        config_path: &std::path::Path,
    ) -> Result<crate::shared::config_validator::ValidationOutcome, String> {
        crate::shared::config_validator::validate_mihomo_config(config_path)
    }
}
