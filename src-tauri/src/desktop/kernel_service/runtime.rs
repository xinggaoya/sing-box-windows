use crate::constants::common::messages;
use crate::desktop::inbound_writer::{apply_proxy_runtime_state, DesktopOsProxyController};
use crate::desktop::kernel_service::guard::{disable_kernel_guard, enable_kernel_guard};
use crate::desktop::kernel_service::orchestrator::execute_kernel_operation;
use crate::desktop::kernel_service::status::is_kernel_running_ref;
use crate::desktop::kernel_service::utils::{
    emit_kernel_error_with_context, emit_kernel_started, emit_kernel_starting, emit_kernel_status,
    emit_kernel_stopped, is_permission_failure_detail, resolve_config_path, KernelStatusPayload,
};
use crate::desktop::kernel_service::PROCESS_MANAGER;
use crate::shared::proxy_service::event_relay::{cleanup_event_relay_tasks, start_event_relay};
use crate::shared::proxy_service::platform_policy;
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::kernel_state::{KernelState, KERNEL_STATE};
use crate::shared::system::os_proxy::OsProxyController;
use crate::shared::system::proxy_runtime::{
    update_dns_strategy, write_inbounds_to_config, ProxyRuntimeState,
};
use crate::singbox_api::{ApiClientConfig, ApiClientHandle};
use futures::FutureExt;
use serde_json::json;
use singbox_core::tun_profile::TunProxyOptions;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tracing::{error, info, warn};

#[derive(Debug, Clone, Default)]
pub struct ProxyOverrides {
    pub proxy_mode: Option<String>,
    pub api_port: Option<u16>,
    pub proxy_port: Option<u16>,
    pub prefer_ipv6: Option<bool>,
    pub system_proxy_bypass: Option<String>,
    pub tun_options: Option<TunProxyOptions>,
    pub system_proxy_enabled: Option<bool>,
    pub tun_enabled: Option<bool>,
    pub keep_alive: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct ResolvedProxyState {
    pub proxy: ProxyRuntimeState,
    pub api_port: u16,
    pub prefer_ipv6: bool,
    /// 当前环境无法以所需权限运行 TUN，需要用户一次性授权。
    ///
    /// TUN-02：不再静默降级，而是显式上报给前端。
    pub elevation_required: bool,
}

impl ResolvedProxyState {
    fn derived_mode(&self) -> String {
        self.proxy.derived_mode()
    }
}

fn classify_startup_stability_failure(
    detail: &str,
    stderr: Option<&str>,
) -> (&'static str, &'static str) {
    // TUN-05：权限类失败优先判定。内核因无权创建 TUN 设备而“秒退”时，
    // 表面症状是「进程立即退出」，但真实原因是权限不足 —— 不区分开的话，
    // 用户只会看到「内核启动失败」，不知道该提权。
    let permission_denied =
        stderr.is_some_and(is_permission_failure_detail) || is_permission_failure_detail(detail);
    if permission_denied {
        return (
            "KERNEL_PERMISSION_DENIED",
            "内核启动失败：权限不足，TUN 模式需要以管理员权限运行内核",
        );
    }

    if detail.contains("API status") {
        (
            "KERNEL_API_HTTP_ERROR",
            "内核启动失败：内核 API 返回了错误状态码",
        )
    } else if detail.contains("exited immediately") {
        (
            "KERNEL_PROCESS_EXITED_EARLY",
            "内核启动失败：内核进程启动后立即退出",
        )
    } else {
        (
            "KERNEL_API_TIMEOUT",
            "内核启动失败：内核 API 在稳定窗口内未就绪",
        )
    }
}

fn classify_runtime_start_failure(detail: &str) -> &'static str {
    // TUN-05：权限类失败单独归类，前端才能提示「需要管理员权限」
    if is_permission_failure_detail(detail) {
        return "KERNEL_PERMISSION_DENIED";
    }
    if detail.contains("内核文件不存在") {
        "KERNEL_BINARY_MISSING"
    } else if detail.contains("配置文件不存在") {
        "KERNEL_CONFIG_MISSING"
    } else if detail.contains("配置")
        || detail.contains("legacy DNS servers")
        || detail.contains("domain strategy")
    {
        "KERNEL_CONFIG_INVALID"
    } else {
        "KERNEL_START_FAILED"
    }
}

fn mihomo_geo_database_ready() -> bool {
    let work_dir =
        crate::constants::paths::get_kernel_work_dir_for(kernel_contract::KernelKind::Mihomo);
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

async fn verify_kernel_startup_stability(
    app_handle: &AppHandle,
    api_port: u16,
    proxy_port: u16,
    active_kernel: kernel_contract::KernelKind,
) -> Result<(), String> {
    // stability window: detect false-positive "started then crashed" scenarios.
    // first run may need to download metacubexd UI / rule sets,
    // use exponential backoff for cold starts; success returns quickly.
    //
    // sing-box 1.14 把 experimental.clash_api 替换为 route.services: [{type: "api"}],
    // 该服务是 gRPC over HTTP/2,不再暴露 HTTP REST 端点(/version 等)。
    // 因此这里只做 TCP 端口探测 —— api_port 监听中即视为 gRPC services 已就绪,
    // proxy_port 监听中即视为 mixed inbound 已对外 accept。
    const INITIAL_RETRY_INTERVAL_MS: u64 = 300;
    const MAX_RETRY_INTERVAL_MS: u64 = 2000;
    const PORT_PROBE_MS: u64 = 300;
    // Mihomo 首次启动需要下载 GeoSite / GeoIP 数据库（经镜像可能耗时数十秒），
    // 此时放宽稳定窗口，避免把“正在下载地理库”误判成启动失败。
    let max_checks: u8 =
        if active_kernel == kernel_contract::KernelKind::Mihomo && !mihomo_geo_database_ready() {
            90
        } else {
            10
        };

    let mut last_error = String::new();

    for attempt in 1..=max_checks {
        if !is_kernel_running_ref(app_handle).await.unwrap_or(false) {
            return Err("kernel process exited immediately after startup".to_string());
        }

        // 1) gRPC API 端口:route.services 块监听即认为就绪
        let api_ready = match tokio::time::timeout(
            Duration::from_millis(PORT_PROBE_MS),
            tokio::net::TcpStream::connect(("127.0.0.1", api_port)),
        )
        .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(format!("api port {} not ready: {}", api_port, e)),
            Err(_) => Err(format!("api port {} probe timed out", api_port)),
        };

        // 2) mixed inbound 端口:对外 accept 即认为就绪
        let proxy_ready = match tokio::time::timeout(
            Duration::from_millis(PORT_PROBE_MS),
            tokio::net::TcpStream::connect(("127.0.0.1", proxy_port)),
        )
        .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(format!("proxy port {} not ready: {}", proxy_port, e)),
            Err(_) => Err(format!("proxy port {} probe timed out", proxy_port)),
        };

        match (api_ready, proxy_ready) {
            (Ok(()), Ok(())) => {
                info!(
                    "kernel stability check passed (attempt {}/{}, api_port={}, proxy_port={})",
                    attempt, max_checks, api_port, proxy_port
                );
                return Ok(());
            }
            (api, proxy) => {
                last_error = format!(
                    "stability check attempt {} failed: api={:?}, proxy={:?}",
                    attempt, api, proxy
                );
            }
        }

        if attempt < max_checks {
            // exponential backoff: 300 -> 600 -> 1200 -> 2000 -> 2000 -> ...
            let exp_shift = (attempt as u64).min(3);
            let delay = INITIAL_RETRY_INTERVAL_MS
                .saturating_mul(1 << exp_shift)
                .min(MAX_RETRY_INTERVAL_MS);
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
    }

    if last_error.is_empty() {
        last_error = "API not ready within stability window".to_string();
    }

    Err(last_error)
}

async fn try_cleanup_conflicting_kernel(app_handle: &AppHandle) -> Result<(), String> {
    let kernel_name = crate::desktop::platform::get_kernel_executable_name();
    let details = format!(
        "检测到非托管内核进程 {} 正在运行，尝试强制停止后继续启动",
        kernel_name
    );

    warn!("{}", details);
    emit_kernel_error_with_context(
        app_handle,
        "KERNEL_CONFLICT_DETECTED",
        "检测到旧内核正在运行，正在尝试强制停止后继续",
        Some(&details),
        Some("kernel.runtime.conflict"),
        true,
    );

    PROCESS_MANAGER
        .force_kill_kernel_processes_by_name(Some(app_handle))
        .await
}

pub async fn resolve_proxy_runtime_state(
    app_handle: &AppHandle,
    overrides: ProxyOverrides,
) -> Result<ResolvedProxyState, String> {
    let mut app_config = db_get_app_config(app_handle.clone()).await?;

    if let Some(api_port) = overrides.api_port {
        app_config.api_port = api_port;
    }
    if let Some(proxy_port) = overrides.proxy_port {
        app_config.proxy_port = proxy_port;
    }
    if let Some(prefer_ipv6) = overrides.prefer_ipv6 {
        app_config.prefer_ipv6 = prefer_ipv6;
    }

    if let Some(proxy_mode) = overrides.proxy_mode {
        match proxy_mode.as_str() {
            "system" => {
                app_config.system_proxy_enabled = true;
                app_config.tun_enabled = false;
            }
            "tun" => {
                app_config.system_proxy_enabled = false;
                app_config.tun_enabled = true;
            }
            _ => {
                app_config.system_proxy_enabled = false;
                app_config.tun_enabled = false;
            }
        }
    }

    if let Some(enabled) = overrides.system_proxy_enabled {
        app_config.system_proxy_enabled = enabled;
    }
    if let Some(enabled) = overrides.tun_enabled {
        app_config.tun_enabled = enabled;
    }

    // TUN-02：用户意图保留在 `app_config.tun_enabled`；运行态是否真的启用 TUN
    // 由平台策略判定。无法满足权限时不再静默降级，而是上报 `elevation_required`。
    let policy = platform_policy::apply_tun_policy(
        app_config.clone(),
        crate::desktop::system::elevation::can_run_tun_kernel(),
    );

    let tun_options = overrides.tun_options.unwrap_or_else(|| TunProxyOptions {
        ipv4_address: app_config.tun_ipv4.clone(),
        ipv6_address: app_config.tun_ipv6.clone(),
        mtu: app_config.tun_mtu,
        auto_route: app_config.tun_auto_route,
        strict_route: app_config.tun_strict_route,
        stack: app_config.tun_stack.clone(),
        enable_ipv6: app_config.tun_enable_ipv6,
        route_exclude_address: app_config.tun_route_exclude_address.clone(),
        interface_name: None,
        dns_mode: app_config.tun_dns_mode.clone(),
    });

    let proxy_state = ProxyRuntimeState {
        proxy_port: app_config.proxy_port,
        allow_lan_access: app_config.allow_lan_access,
        system_proxy_enabled: app_config.system_proxy_enabled,
        tun_enabled: policy.runtime_tun_enabled,
        system_proxy_bypass: overrides
            .system_proxy_bypass
            .unwrap_or_else(|| app_config.system_proxy_bypass.clone()),
        tun_options,
    };

    Ok(ResolvedProxyState {
        proxy: proxy_state,
        api_port: app_config.api_port,
        prefer_ipv6: app_config.prefer_ipv6,
        elevation_required: policy.elevation_required,
    })
}

pub async fn start_kernel_with_state(
    app_handle: AppHandle,
    resolved: &ResolvedProxyState,
) -> Result<serde_json::Value, String> {
    start_kernel_impl(app_handle, resolved, true).await
}

/// 内核启动实现。
///
/// `reactivate_guard` 控制是否在启动成功后调用 `enable_kernel_guard`：
/// - 普通启动（true）：建立守护任务；
/// - 守护/自愈调用（false）：守护循环已在运行，避免重建自身，也避免非 Send future 链。
pub(super) async fn start_kernel_impl(
    app_handle: AppHandle,
    resolved: &ResolvedProxyState,
    reactivate_guard: bool,
) -> Result<serde_json::Value, String> {
    // 已运行时沿用实际活动端口；否则先为本次新内核选一个可绑定的 API 端口
    //（上一内核退出后的 TIME_WAIT 可能阻塞用户配置端口，临时换端口避免重启失败）。
    let mut resolved_owned = resolved.clone();
    if PROCESS_MANAGER.is_running().await {
        resolved_owned.api_port =
            crate::shared::system::proxy_runtime::active_api_port(resolved.api_port);
    } else {
        let effective = crate::shared::system::proxy_runtime::resolve_available_api_port(
            resolved.api_port,
            resolved.proxy.proxy_port,
        );
        resolved_owned.api_port = effective;
        crate::shared::system::proxy_runtime::set_active_api_port(effective);
    }
    let resolved = &resolved_owned;

    let _attempt_id = KERNEL_STATE.begin_attempt("kernel-start");
    KERNEL_STATE.set_state(KernelState::Starting);
    KERNEL_STATE.update_readiness(|readiness| {
        *readiness = crate::shared::system::kernel_state::KernelReadinessSnapshot::default();
    });

    info!(
        "🚀 启动内核增强版，代理模式: {}, API端口: {}, 代理端口: {}",
        resolved.derived_mode(),
        resolved.api_port,
        resolved.proxy.proxy_port
    );

    emit_kernel_starting(
        &app_handle,
        &resolved.derived_mode(),
        resolved.api_port,
        resolved.proxy.proxy_port,
    );

    let active_kernel =
        crate::shared::storage::enhanced_storage_service::db_get_app_config(app_handle.clone())
            .await
            .map(|config| kernel_contract::KernelKind::parse(&config.active_kernel))
            .unwrap_or_else(|_| crate::shared::system::kernel_selection::cached_kind());
    crate::shared::system::kernel_selection::set_cached_kind(active_kernel);

    // sing-box 继续走原有的 JSON 生成 / 端口 / 入站补丁；
    // Mihomo 使用原生 YAML（订阅侧直接保存），启动前只做运行时叠加，不触碰 sing-box JSON。
    if active_kernel == kernel_contract::KernelKind::SingBox {
        if let Err(e) =
            crate::shared::system::config_service::ensure_singbox_config(&app_handle).await
        {
            KERNEL_STATE.mark_failed();
            let detail = format!("准备内核配置失败: {}", e);
            let code = classify_runtime_start_failure(&detail);
            emit_kernel_error_with_context(
                &app_handle,
                code,
                "内核启动前配置准备失败",
                Some(&detail),
                Some("kernel.runtime.prepare_config"),
                true,
            );
            return Ok(json!({
                "success": false,
                "message": detail
            }));
        }
        if let Err(e) = crate::shared::system::config_service::update_singbox_ports(
            app_handle.clone(),
            resolved.proxy.proxy_port,
            resolved.api_port,
        )
        .await
        {
            warn!("更新端口配置失败: {}", e);
        }

        // 启动前仅写入 inbound 配置，不开启 OS 系统代理。
        // OS 代理在内核端口真正监听后再开启（见下方），避免代理指向尚未就绪的端口。
        if let Err(e) = write_inbounds_to_config(&app_handle, &resolved.proxy).await {
            KERNEL_STATE.mark_failed();
            let detail = format!("应用代理配置失败: {}", e);
            emit_kernel_error_with_context(
                &app_handle,
                "KERNEL_START_FAILED",
                "应用代理配置失败",
                Some(&detail),
                Some("kernel.runtime.apply_proxy"),
                true,
            );
            return Ok(json!({
                "success": false,
                "message": detail
            }));
        }

        if let Err(e) = update_dns_strategy(&app_handle, resolved.prefer_ipv6).await {
            warn!("更新DNS策略失败: {}", e);
        }

        // 启动内核前检查磁盘日志大小，超过阈值则滚动，避免 sing-box.log 无限增长。
        let log_path =
            std::path::PathBuf::from(singbox_core::config::common::kernel_log_output_path(
                &crate::constants::paths::get_kernel_work_dir_for(active_kernel),
            ));
        crate::desktop::kernel_service::log_rotation::rotate_if_needed(&log_path);
    }

    if PROCESS_MANAGER.is_running().await {
        KERNEL_STATE.mark_running(resolved.api_port);
        KERNEL_STATE.update_readiness(|readiness| {
            readiness.relay_ready = true;
        });
        // 内核已在运行（端口已监听），安全地应用 OS 代理设置。
        DesktopOsProxyController.apply(&resolved.proxy);
        if reactivate_guard {
            enable_kernel_guard(
                app_handle.clone(),
                resolved.api_port,
                resolved.proxy.proxy_port,
                resolved.proxy.tun_enabled,
            )
            .await;
        }
        info!("内核已在运行中");
        return Ok(serde_json::json!({
            "success": true,
            "message": "内核已在运行中".to_string()
        }));
    }

    if is_kernel_running_ref(&app_handle).await.unwrap_or(false) {
        if let Err(err) = try_cleanup_conflicting_kernel(&app_handle).await {
            KERNEL_STATE.mark_failed();
            let kernel_name = crate::desktop::platform::get_kernel_executable_name();
            let user_message = format!(
                "检测到旧内核进程且强制停止失败，请手动结束 {} 进程后重试（必要时以管理员权限运行）",
                kernel_name
            );
            emit_kernel_error_with_context(
                &app_handle,
                "KERNEL_CONFLICT_FORCE_STOP_FAILED",
                &user_message,
                Some(&err),
                Some("kernel.runtime.conflict"),
                false,
            );
            return Ok(json!({
                "success": false,
                "message": format!("内核启动失败: {}", user_message)
            }));
        }

        // 再次复核，避免平台命令执行成功但仍有残留进程占用端口。
        if is_kernel_running_ref(&app_handle).await.unwrap_or(false) {
            KERNEL_STATE.mark_failed();
            let kernel_name = crate::desktop::platform::get_kernel_executable_name();
            let details = format!("强制清理后仍检测到 {} 进程在运行", kernel_name);
            let user_message = format!(
                "检测到旧内核进程未完全退出，请手动结束 {} 进程后重试",
                kernel_name
            );
            emit_kernel_error_with_context(
                &app_handle,
                "KERNEL_CONFLICT_FORCE_STOP_FAILED",
                &user_message,
                Some(&details),
                Some("kernel.runtime.conflict"),
                false,
            );
            return Ok(json!({
                "success": false,
                "message": format!("内核启动失败: {}", user_message)
            }));
        }

        info!("旧内核残留进程清理完成，继续启动新内核");
    }

    let config_path = if active_kernel == kernel_contract::KernelKind::Mihomo {
        match crate::shared::system::mihomo_runtime_config::prepare_mihomo_runtime_config(
            &app_handle,
            resolved.proxy.proxy_port,
            resolved.api_port,
            resolved.proxy.allow_lan_access,
            resolved.prefer_ipv6,
            resolved.proxy.tun_enabled,
            &resolved.proxy.tun_options,
        )
        .await
        {
            Ok(_) => crate::constants::paths::get_kernel_config_path_for(active_kernel),
            Err(e) => {
                KERNEL_STATE.mark_failed();
                let detail = format!("准备 Mihomo 配置失败: {}", e);
                emit_kernel_error_with_context(
                    &app_handle,
                    "KERNEL_CONFIG_INVALID",
                    "准备 Mihomo 配置失败",
                    Some(&detail),
                    Some("kernel.runtime.prepare_mihomo_config"),
                    true,
                );
                return Ok(json!({
                    "success": false,
                    "message": detail
                }));
            }
        }
    } else {
        match resolve_config_path(&app_handle).await {
            Ok(path) => path,
            Err(e) => {
                KERNEL_STATE.mark_failed();
                let detail = format!("解析当前生效配置路径失败: {}", e);
                emit_kernel_error_with_context(
                    &app_handle,
                    "KERNEL_CONFIG_MISSING",
                    "无法解析当前生效配置",
                    Some(&detail),
                    Some("kernel.runtime.resolve_config_path"),
                    true,
                );
                return Ok(json!({
                    "success": false,
                    "message": detail
                }));
            }
        }
    };

    match PROCESS_MANAGER
        .start(&app_handle, &config_path, resolved.proxy.tun_enabled)
        .await
    {
        Ok(_) => {
            info!("✅ 内核进程启动成功，开始稳定性校验");

            if let Err(e) = verify_kernel_startup_stability(
                &app_handle,
                resolved.api_port,
                resolved.proxy.proxy_port,
                active_kernel,
            )
            .await
            {
                error!("❌ 内核稳定性校验失败: {}", e);

                // 读取内核 stderr 输出辅助诊断
                // TUN-05：stderr 里的权限报错是区分「权限不足」与「内核秒退」的关键线索
                let stderr_output = PROCESS_MANAGER.read_stderr_output().await;
                if let Some(stderr_output) = &stderr_output {
                    let trimmed = stderr_output.trim();
                    if !trimmed.is_empty() {
                        warn!("内核 stderr 输出:\n{}", trimmed);
                    }
                }

                KERNEL_STATE.mark_failed();
                let (code, message) =
                    classify_startup_stability_failure(&e, stderr_output.as_deref());
                if let Err(stop_err) = PROCESS_MANAGER.stop(Some(&app_handle)).await {
                    warn!("稳定性校验失败后的进程清理失败: {}", stop_err);
                }
                emit_kernel_error_with_context(
                    &app_handle,
                    code,
                    message,
                    Some(&e),
                    Some("kernel.runtime.startup_stability"),
                    true,
                );
                return Ok(serde_json::json!({
                    "success": false,
                    "message": format!("内核启动失败: {}", e)
                }));
            }

            KERNEL_STATE.mark_running(resolved.api_port);
            KERNEL_STATE.update_readiness(|readiness| {
                readiness.relay_ready = false;
            });

            // 稳定性校验通过（含 proxy_port 连通校验），此时端口已就绪，
            // 安全地开启 OS 系统代理，避免代理指向尚未监听的端口。
            DesktopOsProxyController.apply(&resolved.proxy);

            // 恢复持久化的代理模式（gRPC SetClashMode，带重试；失败仅告警）
            crate::shared::subscription::subscription_service::mode::apply_persisted_clash_mode(
                &app_handle,
            )
            .await;

            info!(
                "🚀 启动事件中继服务，内核: {}, 端口: {}",
                active_kernel.as_str(),
                resolved.api_port
            );
            let relay_result = if active_kernel == kernel_contract::KernelKind::Mihomo {
                crate::shared::proxy_service::event_relay::start_mihomo_event_relay(
                    app_handle.clone(),
                    resolved.api_port,
                )
                .await
            } else {
                match ApiClientHandle::new(ApiClientConfig::localhost(resolved.api_port)) {
                    Ok(handle) => start_event_relay(app_handle.clone(), handle).await,
                    Err(error) => Err(format!("创建 sing-box gRPC 客户端失败: {}", error)),
                }
            };
            match relay_result {
                Ok(_) => {
                    info!("✅ 事件中继启动成功");
                    KERNEL_STATE.update_readiness(|readiness| {
                        readiness.relay_ready = true;
                    });

                    if reactivate_guard {
                        enable_kernel_guard(
                            app_handle.clone(),
                            resolved.api_port,
                            resolved.proxy.proxy_port,
                            resolved.proxy.tun_enabled,
                        )
                        .await;
                    }

                    emit_kernel_started(
                        &app_handle,
                        &resolved.derived_mode(),
                        resolved.api_port,
                        resolved.proxy.proxy_port,
                        false,
                        true,
                    );

                    Ok(serde_json::json!({
                        "success": true,
                        "message": "内核启动成功，事件中继已启动".to_string()
                    }))
                }
                Err(e) => {
                    warn!("⚠️ 事件中继启动失败: {}, 但内核进程已启动", e);
                    KERNEL_STATE.update_readiness(|readiness| {
                        readiness.relay_ready = false;
                    });

                    if reactivate_guard {
                        enable_kernel_guard(
                            app_handle.clone(),
                            resolved.api_port,
                            resolved.proxy.proxy_port,
                            resolved.proxy.tun_enabled,
                        )
                        .await;
                    }

                    // 中继失败时手动构造 payload，relay_ready/websocket_ready 保持 false，
                    // 不调 emit_kernel_started（它会按 relay_ready 参数同步状态）。
                    let started_payload = json!({
                        "process_running": true,
                        "api_ready": true,
                        "websocket_ready": false,
                        "readiness": KERNEL_STATE.get_readiness(),
                        "startup_diagnosis": KERNEL_STATE.get_startup_diagnosis(),
                        "proxy_mode": resolved.derived_mode(),
                        "api_port": resolved.api_port,
                        "proxy_port": resolved.proxy.proxy_port,
                        "auto_restarted": false,
                        "kernel_state": KERNEL_STATE.get_state().as_str(),
                        "state_version": crate::desktop::kernel_service::orchestrator::current_state_version()
                    });
                    let _ = app_handle.emit("kernel-started", started_payload);
                    emit_kernel_status(&app_handle, &KernelStatusPayload::from_state());
                    let _ = app_handle.emit("kernel-ready", ());

                    Ok(serde_json::json!({
                        "success": true,
                        "message": "内核启动成功，但事件中继启动失败".to_string()
                    }))
                }
            }
        }
        Err(e) => {
            error!("❌ 内核启动失败: {}", e);
            KERNEL_STATE.mark_failed();

            let detail = e.to_string();
            let code = classify_runtime_start_failure(&detail);

            emit_kernel_error_with_context(
                &app_handle,
                code,
                &format!("启动失败: {}", detail),
                Some(&detail),
                Some("kernel.runtime.start"),
                true,
            );

            Ok(serde_json::json!({
                "success": false,
                "message": format!("内核启动失败: {}", e)
            }))
        }
    }
}

async fn stop_kernel_command_impl(app_handle: AppHandle) -> Result<serde_json::Value, String> {
    info!("🛑 停止内核（编排器模式）");

    match stop_kernel(Some(&app_handle)).await {
        Ok(_) => {
            emit_kernel_stopped(&app_handle);
            Ok(serde_json::json!({
                "success": true,
                "message": "内核停止成功".to_string()
            }))
        }
        Err(e) => {
            let detail = e.to_string();
            emit_kernel_error_with_context(
                &app_handle,
                "KERNEL_STOP_FAILED",
                &format!("停止失败: {}", detail),
                Some(&detail),
                Some("kernel.runtime.stop"),
                true,
            );
            Ok(serde_json::json!({
                "success": false,
                "message": format!("内核停止失败: {}", e)
            }))
        }
    }
}

async fn restart_kernel_internal(
    app_handle: AppHandle,
    overrides: ProxyOverrides,
) -> Result<serde_json::Value, String> {
    info!("🔄 收到快速重启请求（编排器模式）");

    let resolved = resolve_proxy_runtime_state(&app_handle, overrides).await?;

    // 先尝试停止，超时时强杀
    let stop_result =
        tokio::time::timeout(Duration::from_secs(4), stop_kernel(Some(&app_handle))).await;
    match stop_result {
        Ok(Ok(_)) => info!("✅ 快速重启：停止阶段完成"),
        Ok(Err(e)) => {
            warn!("⚠️ 快速重启：停止失败，继续强杀: {}", e);
            if let Err(e) = PROCESS_MANAGER
                .force_kill_kernel_processes_by_name(Some(&app_handle))
                .await
            {
                error!("强制清理内核进程失败: {}", e);
            }
        }
        Err(_) => {
            warn!("⚠️ 快速重启：停止超时，强制清理");
            if let Err(e) = PROCESS_MANAGER
                .force_kill_kernel_processes_by_name(Some(&app_handle))
                .await
            {
                error!("强制清理内核进程失败: {}", e);
            }
        }
    }

    start_kernel_with_state(app_handle.clone(), &resolved).await
}

pub async fn orchestrated_start_kernel(
    app_handle: AppHandle,
    overrides: ProxyOverrides,
) -> Result<serde_json::Value, String> {
    // 去重：内核已在运行且调用方未传任何覆盖参数时，短路返回成功，避免无谓的 stop→start。
    // 注意：传入了 overrides（如切换端口/模式）时不短路，需真正执行以应用变更。
    let has_overrides = overrides.proxy_mode.is_some()
        || overrides.api_port.is_some()
        || overrides.proxy_port.is_some()
        || overrides.prefer_ipv6.is_some()
        || overrides.system_proxy_bypass.is_some()
        || overrides.tun_options.is_some()
        || overrides.system_proxy_enabled.is_some()
        || overrides.tun_enabled.is_some()
        || overrides.keep_alive.is_some();
    if !has_overrides && KERNEL_STATE.get_state().is_running() {
        info!("内核已在运行且无覆盖参数，跳过重复的启动请求");
        return Ok(json!({
            "success": true,
            "message": "内核已在运行中".to_string()
        }));
    }

    let event_handle = app_handle.clone();
    execute_kernel_operation(
        event_handle,
        "kernel.start",
        async move {
            let resolved = resolve_proxy_runtime_state(&app_handle, overrides).await?;
            start_kernel_with_state(app_handle, &resolved).await
        }
        .boxed(),
    )
    .await
}

pub async fn orchestrated_stop_kernel(app_handle: AppHandle) -> Result<serde_json::Value, String> {
    // 去重：内核已处于停止/失败/崩溃态时短路返回成功，避免重复停止。
    let state = KERNEL_STATE.get_state();
    if matches!(
        state,
        KernelState::Stopped | KernelState::Failed | KernelState::Crashed
    ) {
        info!("内核当前状态为 {:?}，跳过重复的停止请求", state);
        return Ok(json!({
            "success": true,
            "message": "内核已停止".to_string()
        }));
    }

    let event_handle = app_handle.clone();
    execute_kernel_operation(
        event_handle,
        "kernel.stop",
        async move { stop_kernel_command_impl(app_handle).await }.boxed(),
    )
    .await
}

pub async fn orchestrated_restart_kernel(
    app_handle: AppHandle,
    overrides: ProxyOverrides,
) -> Result<serde_json::Value, String> {
    let event_handle = app_handle.clone();
    execute_kernel_operation(
        event_handle,
        "kernel.restart",
        async move { restart_kernel_internal(app_handle, overrides).await }.boxed(),
    )
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // 保持 Tauri 调用签名，参数拆分由前端传入
pub async fn kernel_start_enhanced(
    app_handle: AppHandle,
    proxy_mode: Option<String>,
    api_port: Option<u16>,
    proxy_port: Option<u16>,
    prefer_ipv6: Option<bool>,
    system_proxy_bypass: Option<String>,
    tun_options: Option<TunProxyOptions>,
    keep_alive: Option<bool>,
    system_proxy_enabled: Option<bool>,
    tun_enabled: Option<bool>,
) -> Result<serde_json::Value, String> {
    let overrides = ProxyOverrides {
        proxy_mode,
        api_port,
        proxy_port,
        prefer_ipv6,
        system_proxy_bypass,
        tun_options,
        system_proxy_enabled,
        tun_enabled,
        keep_alive,
    };

    orchestrated_start_kernel(app_handle, overrides).await
}

#[tauri::command]
pub async fn apply_proxy_settings(
    app_handle: AppHandle,
    system_proxy_enabled: Option<bool>,
    tun_enabled: Option<bool>,
) -> Result<serde_json::Value, String> {
    let overrides = ProxyOverrides {
        system_proxy_enabled,
        tun_enabled,
        ..Default::default()
    };

    let resolved = resolve_proxy_runtime_state(&app_handle, overrides).await?;

    if let Err(e) =
        apply_proxy_runtime_state(&app_handle, &resolved.proxy, &DesktopOsProxyController).await
    {
        return Ok(json!({
            "success": false,
            "message": format!("应用代理配置失败: {}", e)
        }));
    }

    if let Err(e) = update_dns_strategy(&app_handle, resolved.prefer_ipv6).await {
        warn!("更新DNS策略失败: {}", e);
    }

    Ok(json!({
        "success": true,
        "mode": resolved.derived_mode(),
        "system_proxy_enabled": resolved.proxy.system_proxy_enabled,
        "tun_enabled": resolved.proxy.tun_enabled,
        // TUN-02：用户开启了 TUN 但当前环境无法以所需权限运行时，显式上报，
        // 由前端引导一次性授权，而不是静默降级成普通模式。
        "elevation_required": resolved.elevation_required
    }))
}

#[tauri::command]
pub async fn kernel_stop_enhanced(app_handle: AppHandle) -> Result<serde_json::Value, String> {
    orchestrated_stop_kernel(app_handle).await
}

/// 快速重启：串行执行停止与启动，保证生命周期命令有序
#[tauri::command]
#[allow(clippy::too_many_arguments)] // 保持 Tauri 调用签名，参数拆分由前端传入
pub async fn kernel_restart_fast(
    app_handle: AppHandle,
    proxy_mode: Option<String>,
    api_port: Option<u16>,
    proxy_port: Option<u16>,
    prefer_ipv6: Option<bool>,
    system_proxy_bypass: Option<String>,
    tun_options: Option<TunProxyOptions>,
    keep_alive: Option<bool>,
    system_proxy_enabled: Option<bool>,
    tun_enabled: Option<bool>,
) -> Result<serde_json::Value, String> {
    let overrides = ProxyOverrides {
        proxy_mode,
        api_port,
        proxy_port,
        prefer_ipv6,
        system_proxy_bypass,
        tun_options,
        system_proxy_enabled,
        tun_enabled,
        keep_alive,
    };

    orchestrated_restart_kernel(app_handle, overrides).await
}

// 退出+停核逻辑不再保留单独 API，前端统一使用快速重启或停止

pub async fn stop_kernel(app_handle: Option<&AppHandle>) -> Result<String, String> {
    stop_kernel_inner(app_handle, true).await
}

/// 守护自愈使用的停止：保留守护循环本身。
///
/// `stop_kernel` 会调用 `disable_kernel_guard()`，而自愈正运行在守护任务内：
/// 若在这里关闭守护，`KERNEL_GUARD_HANDLE.abort()` 会取消正在执行的自愈 future，
/// 后续的重新拉起永远不会发生。因此自愈路径只停内核与事件中继，不动守护状态。
pub(super) async fn stop_kernel_keep_guard(app_handle: &AppHandle) -> Result<String, String> {
    stop_kernel_inner(Some(app_handle), false).await
}

async fn stop_kernel_inner(
    app_handle: Option<&AppHandle>,
    disable_guard: bool,
) -> Result<String, String> {
    KERNEL_STATE.set_state(KernelState::Stopping);
    if disable_guard {
        disable_kernel_guard().await;
    }
    // 先关闸：等待在途 gRPC 请求结束并阻止新连接，再关闭事件中继；
    // 这样所有客户端连接都由应用侧先关闭，内核退出时不会在 API 端口留下 server-side TIME_WAIT。
    let _api_drain_guard = crate::shared::proxy_service::grpc_bridge::begin_api_drain().await;
    cleanup_event_relay_tasks().await;
    // 客户端连接已关闭，但内核需要一点时间处理 FIN/GOAWAY 并自行关闭这些连接；
    // 若立刻 SIGTERM 内核，内核先关闭 socket 会在 API 端口留下 server-side TIME_WAIT，
    // 导致关闭 TUN 后本地内核立即绑定 127.0.0.1:12081 失败（address already in use）。
    tokio::time::sleep(Duration::from_millis(200)).await;

    if let Err(e) = PROCESS_MANAGER.stop(app_handle).await {
        KERNEL_STATE.mark_failed();
        return Err(format!("{}: {}", messages::ERR_PROCESS_STOP_FAILED, e));
    }

    // 快速轮询确认，避免固定长等待
    for i in 1..=2 {
        let handle = app_handle.ok_or_else(|| "缺少 AppHandle，无法确认内核已停止".to_string())?;
        if !is_kernel_running_ref(handle).await.unwrap_or(true) {
            info!("✅ 内核停止成功（第{}次检查）", i);
            KERNEL_STATE.mark_stopped();
            crate::shared::system::proxy_runtime::set_active_api_port(0);
            return Ok("内核停止成功".to_string());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    KERNEL_STATE.mark_failed();
    Err(messages::ERR_PROCESS_STOP_FAILED.to_string())
}
