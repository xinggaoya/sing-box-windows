pub mod auto_update;
pub mod helpers;
pub mod mode;
#[cfg(test)]
#[path = "subscription_service/parser_kernel_check.tests.rs"]
mod parser_kernel_check;

use crate::constants::{messages, paths};
use crate::shared::config_validator::{self, ValidationOutcome};
use crate::shared::proxy_service::custom_rule_crud::{
    reapply_custom_rules, reapply_custom_rules_to,
};
use crate::shared::storage::enhanced_storage_service::{
    apply_runtime_config_update, db_get_app_config, db_get_subscriptions,
    db_save_app_config_internal, db_save_subscriptions, get_enhanced_storage,
};
use crate::shared::system::gen_paths::default_gen_paths;
use crate::shared::system::kernel_runtime::{auto_manage_kernel, select_kernel};
use crate::shared::system::mihomo_runtime_config::{
    mihomo_native_path_for, remove_native_subscription_config, rollback_native_subscription_config,
    write_native_subscription_config,
};
use crate::shared::system::os_proxy::os_proxy_controller_opt;
use crate::shared::system::proxy_runtime::write_inbounds_to_config;
use crate::shared::utils::file_util::backup_existing_config;
use crate::shared::utils::http_client;
use base64::{engine::general_purpose, Engine as _};
use helpers::{resolve_target_config_path, runtime_state_from_config};
use kernel_contract::KernelKind;
use reqwest::header::{HeaderMap, USER_AGENT};
use serde::Serialize;
use serde_json::Value;
use singbox_core::config::config_generator;
use singbox_core::config::ownership::{self, Ownership};
use singbox_core::config::settings_patch::apply_port_settings_only_with_intent;
use singbox_core::model::state_model::AppConfig;
use singbox_core::subscription::parser::{
    collect_unconvertible_clash_proxy_types, extract_nodes_from_subscription,
};
use std::collections::HashSet;
use std::error::Error;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};
use tracing::{error, info, warn};

/// 尝试把订阅内容当作 Base64 解码成 UTF-8 文本。
///
/// 说明：不少机场会把 Clash YAML / URI 列表做一次 Base64 封装，且可能包含换行。
fn try_decode_base64_to_text(raw: &str) -> Option<String> {
    let mut s: String = raw.split_whitespace().collect();
    if s.is_empty() {
        return None;
    }

    // 补齐 padding，兼容省略 '=' 的情况
    let rem = s.len() % 4;
    if rem != 0 {
        s.push_str(&"=".repeat(4 - rem));
    }

    let bytes = general_purpose::STANDARD
        .decode(&s)
        .or_else(|_| general_purpose::URL_SAFE.decode(&s))
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// 依次尝试：直接解析 → Base64 解码 → 去掉 URI 前缀后再 Base64 解码。
///
/// 抽成独立函数是为了在“兼容 UA 抓到的内容解析不到节点”时，
/// 用默认 UA 重试时复用同一套解析降级逻辑。
fn extract_nodes_with_fallbacks(content: &str) -> Result<Vec<Value>, Box<dyn Error>> {
    let mut nodes = extract_nodes_from_subscription(content)?;
    info!("从原始内容提取到 {} 个节点", nodes.len());

    if nodes.is_empty() {
        info!("未从原始内容提取到节点，尝试base64解码...");

        if let Some(decoded_text) = try_decode_base64_to_text(content) {
            info!("base64 解码成功，重新从解码内容提取节点...");
            nodes = extract_nodes_from_subscription(&decoded_text)?;
            info!("从 base64 解码内容提取到 {} 个节点", nodes.len());
        }
    }

    if nodes.is_empty() {
        info!("标准解码方法均未提取到节点，尝试移除前缀后再解码...");

        let stripped_text = content
            .trim()
            .replace("vmess://", "")
            .replace("ss://", "")
            .replace("trojan://", "")
            .replace("vless://", "")
            .replace("hysteria2://", "")
            .replace("hysteria://", "");

        if let Ok(decoded) = general_purpose::STANDARD.decode(&stripped_text) {
            if let Ok(decoded_text) = String::from_utf8(decoded) {
                nodes = extract_nodes_from_subscription(&decoded_text)?;
                info!("从移除前缀后解码内容提取到 {} 个节点", nodes.len());
            }
        }
    }

    Ok(nodes)
}

/// 从订阅响应中提取可直接交给 Mihomo 运行的原生 Clash YAML（兼容 base64 封装）。
fn extract_native_mihomo_source(content: &str) -> Option<String> {
    let trimmed = content.trim_start_matches('\u{feff}').trim();
    if mihomo_core::is_native_subscription_yaml(trimmed) {
        return Some(trimmed.to_string());
    }
    let decoded = try_decode_base64_to_text(trimmed)?;
    let decoded_trimmed = decoded.trim();
    mihomo_core::is_native_subscription_yaml(decoded_trimmed).then(|| decoded_trimmed.to_string())
}

/// 原始配置模式下若默认 UA 返回的是 sing-box JSON，额外用 Clash UA 拉取一次原生 YAML。
async fn fetch_clash_native_content(url: &str) -> Option<String> {
    match fetch_subscription_content(url, Some(NODE_IMPORT_COMPAT_USER_AGENT)).await {
        Ok((text, _)) => {
            let native = extract_native_mihomo_source(&text);
            if native.is_none() {
                info!("Clash UA 响应不是原生 Clash YAML，Mihomo 配置将走兼容编译");
            }
            native
        }
        Err(error) => {
            info!("额外拉取 Clash 原生订阅失败（将回退编译）: {}", error);
            None
        }
    }
}

async fn write_mihomo_native_or_warn(
    _app_handle: &AppHandle,
    target_path: &Path,
    native_source: Option<&str>,
    singbox_config: &Value,
    app_config: &AppConfig,
) {
    if let Err(error) =
        write_native_subscription_config(target_path, native_source, singbox_config, app_config)
            .await
    {
        warn!(
            "写入 Mihomo 原生配置失败（不影响 sing-box 订阅）: {}",
            error
        );
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionPersistResult {
    pub config_path: String,
    pub subscription_upload: Option<u64>,
    pub subscription_download: Option<u64>,
    pub subscription_total: Option<u64>,
    pub subscription_expire: Option<u64>,
    /// 配置是否经过了 sing-box 内核的 `check` 校验。
    ///
    /// - `true`  = 已通过 `sing-box check --config` 真正校验
    /// - `false` = 因内核缺失 / 跳过等降级路径，**未**经过内核校验
    ///
    /// 用于前端 UI 区分"严格校验通过"和"降级写入"。
    #[serde(default)]
    pub validated: bool,
    /// 校验被跳过时的原因（仅在 `validated = false` 时有意义）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_skip_reason: Option<String>,
    /// 订阅源原生格式推荐运行的内核（`sing-box` / `mihomo`）；URI 等通用格式为 null。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_kernel: Option<String>,
}

/// 激活订阅配置后的内核选择结果。
#[derive(Debug, Clone, Serialize)]
pub struct SetActiveConfigResult {
    pub active_kernel: String,
    pub kernel_switched: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_kernel: Option<String>,
    /// 首选内核切换失败时给出原因，前端提示已回退兼容配置；移动端等不支持切换的场景不设置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_fallback: Option<String>,
}

fn parse_preferred_kernel(raw: Option<&str>) -> Option<KernelKind> {
    let value = raw?.trim().to_ascii_lowercase().replace('_', "-");
    match value.as_str() {
        "sing-box" | "singbox" => Some(KernelKind::SingBox),
        "mihomo" | "clash-meta" | "clash" => Some(KernelKind::Mihomo),
        _ => None,
    }
}

/// 从订阅内容识别原生配置对应的首选内核。
///
/// - 原生 Clash / Mihomo YAML（含 base64 封装）→ Mihomo；
/// - sing-box JSON（含 base64 封装）→ sing-box；
/// - URI 节点列表等通用格式 → None（沿用当前活跃内核）。
pub(crate) fn detect_preferred_kernel(content: &str) -> Option<KernelKind> {
    let trimmed = content.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return None;
    }
    if extract_native_mihomo_source(trimmed).is_some() {
        return Some(KernelKind::Mihomo);
    }
    if serde_json::from_str::<Value>(trimmed).is_ok() {
        return Some(KernelKind::SingBox);
    }
    if let Some(decoded) = try_decode_base64_to_text(trimmed) {
        let decoded = decoded.trim_start_matches('\u{feff}').trim();
        if extract_native_mihomo_source(decoded).is_some() {
            return Some(KernelKind::Mihomo);
        }
        if serde_json::from_str::<Value>(decoded).is_ok() {
            return Some(KernelKind::SingBox);
        }
    }
    None
}

async fn preferred_kernel_for_config_path(
    app_handle: &AppHandle,
    config_path: &str,
) -> Option<KernelKind> {
    let subscriptions = db_get_subscriptions(app_handle.clone()).await.ok()?;
    let target = config_path.trim();
    subscriptions
        .iter()
        .find(|sub| sub.config_path.as_deref().map(str::trim) == Some(target))
        .and_then(|sub| parse_preferred_kernel(sub.preferred_kernel.as_deref()))
}

async fn update_subscription_preferred_kernel(
    app_handle: &AppHandle,
    target_path: &Path,
    preferred_kernel: Option<KernelKind>,
) -> Result<(), String> {
    let mut subscriptions = db_get_subscriptions(app_handle.clone())
        .await
        .map_err(|e| format!("读取订阅配置失败: {}", e))?;
    let target_path = target_path.to_string_lossy();
    let next = preferred_kernel.map(|kind| kind.as_str().to_string());
    let mut updated = false;
    for sub in subscriptions.iter_mut() {
        if sub.config_path.as_deref() == Some(target_path.as_ref()) && sub.preferred_kernel != next
        {
            sub.preferred_kernel = next.clone();
            updated = true;
        }
    }
    if updated {
        db_save_subscriptions(subscriptions, app_handle.clone())
            .await
            .map_err(|e| format!("保存订阅配置失败: {}", e))?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct SubscriptionUserInfo {
    upload: Option<u64>,
    download: Option<u64>,
    total: Option<u64>,
    expire: Option<u64>,
}

/// 把内部 `ValidationOutcome` 折叠成给前端的 `(validated, skip_reason)`。
///
/// - `Valid`     → `(true, None)`
/// - `Skipped`   → `(false, Some(reason))`：告诉前端"未经过内核校验"
/// - `Invalid`   → 永远走不到这里，因为 `Invalid` 在 `validate_singbox_config_inline` 内部就 `Err` 返回了
fn summarize_validation(outcome: &ValidationOutcome) -> (bool, Option<String>) {
    match outcome {
        ValidationOutcome::Valid => (true, None),
        ValidationOutcome::Skipped { reason } => (false, Some(reason.clone())),
        // Invalid 不会到这里
        ValidationOutcome::Invalid { summary, .. } => (false, Some(summary.clone())),
    }
}

#[derive(Debug, Clone)]
struct SubscriptionFetchResult {
    body: String,
    userinfo: Option<SubscriptionUserInfo>,
}

const SUBSCRIPTION_USERINFO_COMPAT_UAS: [&str; 2] = ["clash.meta", "clash-verge/1.7.7"];

/// 节点导入优先使用的 Clash(Mihomo) 兼容 UA。
///
/// 很多机场面板的 sing-box 目标会丢弃 Clash-only 协议（典型如 anytls），
/// 返回的 sing-box JSON 看起来正常、但节点集合并不完整；同一订阅用
/// Clash UA 请求则能拿到全部节点（本项目的 Clash YAML 转换已支持
/// vmess/vless/trojan/ss/tuic/hysteria/hysteria2/anytls）。
/// 仅用于“生成我们自己的配置”模式；`use_original_config` 必须保持
/// 默认 UA，因为该模式直接消费服务端下发的 sing-box JSON。
const NODE_IMPORT_COMPAT_USER_AGENT: &str = "clash-verge/1.7.7";

/// 订阅拉取策略：首选 User-Agent + 回退规则。
///
/// 抽成纯函数是为了能写单测覆盖“哪种模式用哪个 UA、什么时候回退”。
/// 这段决策以前散落在下载流程里，任何改动都没有测试兜底。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FetchStrategy {
    /// 首选 User-Agent；`None` 表示用默认 UA（不设置 USER_AGENT 头）。
    preferred_user_agent: Option<&'static str>,
}

impl FetchStrategy {
    /// 按订阅模式选出拉取策略。
    fn for_mode(use_original_config: bool) -> Self {
        if use_original_config {
            // 「使用原始配置」模式直接消费服务端下发的 sing-box JSON，
            // 必须用默认 UA：换成 Clash UA 会拿到 YAML，无法当 sing-box JSON 用。
            Self {
                preferred_user_agent: None,
            }
        } else {
            // 「生成自有配置」模式优先请求 Clash(Mihomo) 格式：节点集合最完整
            // （部分机场的 sing-box 目标会丢掉 anytls 这类 only-Clash 协议）。
            Self {
                preferred_user_agent: Some(NODE_IMPORT_COMPAT_USER_AGENT),
            }
        }
    }

    /// 是否允许在首选 UA 失败时改用默认 UA 重试。
    fn allows_default_user_agent_fallback(&self) -> bool {
        self.preferred_user_agent.is_some()
    }

    /// 解析不到节点时是否需要用默认 UA 再试一次。
    ///
    /// 只有“首选 UA 与默认 UA 不同”且“一个节点都没解析出来”时才回退：
    /// 解析出部分节点时无法判断是不是丢了协议，盲目回退会得到更少的节点。
    fn should_retry_with_default_user_agent(&self, extracted_node_count: usize) -> bool {
        self.allows_default_user_agent_fallback() && extracted_node_count == 0
    }
}

/// 从默认 UA（sing-box JSON）的节点里挑出"缺失协议"的节点补进来。
///
/// 只补 `missing_types` 里列出的协议类型，并按 tag + server + port 去重，
/// 避免与 Clash 转换出来的节点重复。
fn supplement_missing_protocols(
    existing: &[Value],
    candidates: &[Value],
    missing_types: &[String],
) -> Vec<Value> {
    if missing_types.is_empty() {
        return Vec::new();
    }
    let existing_keys: HashSet<String> = existing.iter().map(node_identity).collect();
    candidates
        .iter()
        .filter(|node| {
            node.get("type")
                .and_then(|t| t.as_str())
                .map(|node_type| missing_types.iter().any(|missing| missing == node_type))
                .unwrap_or(false)
        })
        .filter(|node| !existing_keys.contains(&node_identity(node)))
        .cloned()
        .collect()
}

/// 节点身份标识（类型 + 服务器 + 端口），用于跨来源去重。
///
/// 不能把 tag 算进去：Clash YAML 与 sing-box JSON 给同一个节点的 tag 往往不同
/// （`🇭🇰 香港 01` vs `香港 01`），带 tag 去重会把同一个节点导入两次。
fn node_identity(node: &Value) -> String {
    let node_type = node.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let server = node.get("server").and_then(|s| s.as_str()).unwrap_or("");
    let port = node
        .get("server_port")
        .and_then(|p| p.as_u64())
        .unwrap_or(0);
    format!("{}|{}|{}", node_type, server, port)
}

fn normalized_active_config_path(path: &Option<String>) -> Option<&str> {
    path.as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn active_config_change_requires_restart(previous: &Option<String>, next: &Option<String>) -> bool {
    normalized_active_config_path(previous) != normalized_active_config_path(next)
}

fn parse_subscription_userinfo(raw: &str) -> Option<SubscriptionUserInfo> {
    let mut info = SubscriptionUserInfo {
        upload: None,
        download: None,
        total: None,
        expire: None,
    };

    let mut has_value = false;
    for segment in raw.split(';') {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let (key, value) = match segment.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };

        let value = value.trim().parse::<u64>().ok();
        match key.trim().to_ascii_lowercase().as_str() {
            "upload" => {
                info.upload = value;
                has_value = true;
            }
            "download" => {
                info.download = value;
                has_value = true;
            }
            "total" => {
                info.total = value;
                has_value = true;
            }
            "expire" => {
                info.expire = value;
                has_value = true;
            }
            _ => {}
        }
    }

    if has_value {
        Some(info)
    } else {
        None
    }
}

fn extract_subscription_userinfo(headers: &HeaderMap) -> Option<SubscriptionUserInfo> {
    let header = headers
        .get("subscription-userinfo")
        .or_else(|| headers.get("Subscription-Userinfo"))?;
    let raw = header.to_str().ok()?;
    parse_subscription_userinfo(raw)
}

fn should_retry_subscription_userinfo(result: &SubscriptionFetchResult) -> bool {
    result.userinfo.is_none() && !result.body.trim().is_empty()
}

fn merge_subscription_fetch_result(
    primary: SubscriptionFetchResult,
    fallback_userinfo: Option<SubscriptionUserInfo>,
) -> SubscriptionFetchResult {
    SubscriptionFetchResult {
        body: primary.body,
        userinfo: primary.userinfo.or(fallback_userinfo),
    }
}

async fn fetch_subscription_content_with_user_agent(
    url: &str,
    user_agent: Option<&str>,
) -> Result<SubscriptionFetchResult, Box<dyn Error>> {
    let mut request = http_client::get_client().get(url);
    if let Some(user_agent) = user_agent {
        request = request.header(USER_AGENT, user_agent);
    }

    let response = request.send().await?;
    response.error_for_status_ref()?;
    let headers = response.headers().clone();
    let body = response.text().await?;
    let userinfo = extract_subscription_userinfo(&headers);
    Ok(SubscriptionFetchResult { body, userinfo })
}

async fn fetch_subscription_content(
    url: &str,
    preferred_user_agent: Option<&str>,
) -> Result<(String, Option<SubscriptionUserInfo>), Box<dyn Error>> {
    let primary = fetch_subscription_content_with_user_agent(url, preferred_user_agent).await?;

    if !should_retry_subscription_userinfo(&primary) {
        return Ok((primary.body, primary.userinfo));
    }

    info!(
        "订阅响应缺少 subscription-userinfo，尝试使用兼容 User-Agent 重试: {}",
        url
    );

    let mut fallback_userinfo = None;
    // 统计本次获取订阅内容实际发出的请求数，便于定位"订阅刷新很慢"这类问题。
    let mut request_count = 1usize;
    for compat_user_agent in SUBSCRIPTION_USERINFO_COMPAT_UAS {
        // 首选 UA 本身就是兼容 UA 时不必再重复请求一次
        if Some(compat_user_agent) == preferred_user_agent {
            continue;
        }
        request_count += 1;

        match fetch_subscription_content_with_user_agent(url, Some(compat_user_agent)).await {
            Ok(result) => {
                if let Some(userinfo) = result.userinfo {
                    info!(
                        "使用兼容 User-Agent 获取到 subscription-userinfo: {}",
                        compat_user_agent
                    );
                    fallback_userinfo = Some(userinfo);
                    break;
                }

                info!(
                    "兼容 User-Agent 仍未返回 subscription-userinfo: {}",
                    compat_user_agent
                );
            }
            Err(err) => {
                warn!(
                    "兼容 User-Agent 重试订阅信息失败 ({}): {}",
                    compat_user_agent, err
                );
            }
        }
    }

    let merged = merge_subscription_fetch_result(primary, fallback_userinfo);
    info!(
        "订阅内容获取完成（首选 UA: {}，本次请求次数: {}）",
        preferred_user_agent.unwrap_or("默认"),
        request_count
    );
    Ok((merged.body, merged.userinfo))
}

async fn update_subscription_userinfo(
    app_handle: &AppHandle,
    target_path: &Path,
    url: &str,
    userinfo: Option<SubscriptionUserInfo>,
    preferred_kernel: Option<KernelKind>,
) -> Result<(), String> {
    let mut subscriptions = db_get_subscriptions(app_handle.clone())
        .await
        .map_err(|e| format!("读取订阅配置失败: {}", e))?;

    let trimmed_url = url.trim();
    let target_path = target_path.to_string_lossy();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("获取时间失败: {}", e))?
        .as_millis() as u64;

    let mut updated = false;
    for sub in subscriptions.iter_mut() {
        let path_match = sub
            .config_path
            .as_deref()
            .map(|path| path == target_path.as_ref())
            .unwrap_or(false);
        let url_match = !trimmed_url.is_empty() && sub.url.trim() == trimmed_url;

        if path_match || url_match {
            sub.last_update = Some(now_ms);
            sub.preferred_kernel = preferred_kernel.map(|kind| kind.as_str().to_string());
            if let Some(info) = &userinfo {
                sub.subscription_upload = info.upload;
                sub.subscription_download = info.download;
                sub.subscription_total = info.total;
                sub.subscription_expire = info.expire;
            } else {
                sub.subscription_upload = None;
                sub.subscription_download = None;
                sub.subscription_total = None;
                sub.subscription_expire = None;
            }
            updated = true;
        }
    }

    if updated {
        db_save_subscriptions(subscriptions, app_handle.clone())
            .await
            .map_err(|e| format!("保存订阅配置失败: {}", e))?;
    }

    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri 接口需与前端参数保持一致
pub async fn download_subscription(
    url: String,
    use_original_config: bool,
    file_name: Option<String>,
    config_path: Option<String>,
    apply_runtime: Option<bool>,
    window: tauri::Window,
    proxy_port: Option<u16>,
    api_port: Option<u16>,
) -> Result<SubscriptionPersistResult, String> {
    let app_handle = window.app_handle();
    let apply_runtime = apply_runtime.unwrap_or(true);

    let mut app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("读取设置失败: {}", e))?;

    if let Some(port) = proxy_port {
        app_config.proxy_port = port;
    }
    if let Some(port) = api_port {
        app_config.api_port = port;
    }

    let target_path = resolve_target_config_path(file_name, config_path)?;
    let trimmed_url = url.trim();
    let (userinfo, validation_outcome, preferred_kernel) = download_and_process_subscription(
        trimmed_url,
        use_original_config,
        app_handle,
        &app_config,
        &target_path,
    )
    .await
    .map_err(|e| format!("{}: {}", messages::ERR_SUBSCRIPTION_FAILED, e))?;

    if let Err(e) = update_subscription_userinfo(
        app_handle,
        &target_path,
        trimmed_url,
        userinfo.clone(),
        preferred_kernel,
    )
    .await
    {
        warn!("同步订阅信息失败: {}", e);
    }

    if apply_runtime {
        if let Err(e) = set_active_config_path(
            app_handle.clone(),
            Some(target_path.to_string_lossy().to_string()),
            Some(use_original_config),
            Some(true),
        )
        .await
        {
            warn!("写入激活配置指针失败: {}", e);
        }

        let runtime_state = runtime_state_from_config(&app_config);
        if let Err(e) = write_inbounds_to_config(app_handle, &runtime_state).await {
            warn!("应用代理配置失败: {}", e);
        }
        // 系统代理开关是平台能力：桌面端改操作系统设置，安卓端为空实现。
        if let Some(controller) = os_proxy_controller_opt(app_handle) {
            controller.apply(&runtime_state);
        }
        // 活动配置刚被"设置补丁 + 入站改写"连续写过 → 再补一次自定义规则注入兜底。
        // 放在内核重启之前，保证重启读到的配置里带着规则。
        if let Err(e) = reapply_custom_rules(app_handle).await {
            warn!("重新应用自定义规则失败（不影响订阅应用）: {}", e);
        }
        auto_manage_kernel(app_handle, true, "subscription-download").await;
    }

    let (validated, validation_skip_reason) = summarize_validation(&validation_outcome);

    Ok(SubscriptionPersistResult {
        config_path: target_path.to_string_lossy().to_string(),
        subscription_upload: userinfo.as_ref().and_then(|info| info.upload),
        subscription_download: userinfo.as_ref().and_then(|info| info.download),
        subscription_total: userinfo.as_ref().and_then(|info| info.total),
        subscription_expire: userinfo.as_ref().and_then(|info| info.expire),
        validated,
        validation_skip_reason,
        preferred_kernel: preferred_kernel.map(|kind| kind.as_str().to_string()),
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri 接口需与前端参数保持一致
pub async fn add_manual_subscription(
    content: String,
    use_original_config: bool,
    file_name: Option<String>,
    config_path: Option<String>,
    apply_runtime: Option<bool>,
    window: tauri::Window,
    proxy_port: Option<u16>,
    api_port: Option<u16>,
) -> Result<SubscriptionPersistResult, String> {
    let app_handle = window.app_handle();
    let apply_runtime = apply_runtime.unwrap_or(true);

    let mut app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("读取设置失败: {}", e))?;

    if let Some(port) = proxy_port {
        app_config.proxy_port = port;
    }
    if let Some(port) = api_port {
        app_config.api_port = port;
    }

    let target_path = resolve_target_config_path(file_name, config_path)?;

    let (validation_outcome, preferred_kernel) = process_subscription_content(
        content,
        use_original_config,
        app_handle,
        &app_config,
        &target_path,
    )
    .await
    .map_err(|e| format!("{}: {}", messages::ERR_PROCESS_SUBSCRIPTION_FAILED, e))?;

    if let Err(e) =
        update_subscription_preferred_kernel(app_handle, &target_path, preferred_kernel).await
    {
        warn!("同步订阅首选内核失败: {}", e);
    }

    if apply_runtime {
        if let Err(e) = set_active_config_path(
            app_handle.clone(),
            Some(target_path.to_string_lossy().to_string()),
            Some(use_original_config),
            Some(true),
        )
        .await
        {
            warn!("写入激活配置指针失败: {}", e);
        }

        let runtime_state = runtime_state_from_config(&app_config);
        if let Err(e) = write_inbounds_to_config(app_handle, &runtime_state).await {
            warn!("应用代理配置失败: {}", e);
        }
        // 系统代理开关是平台能力：桌面端改操作系统设置，安卓端为空实现。
        if let Some(controller) = os_proxy_controller_opt(app_handle) {
            controller.apply(&runtime_state);
        }
        // 同上：活动配置被连续改写后，补一次自定义规则注入兜底（在内核重启之前）。
        if let Err(e) = reapply_custom_rules(app_handle).await {
            warn!("重新应用自定义规则失败（不影响订阅应用）: {}", e);
        }
        auto_manage_kernel(app_handle, true, "subscription-manual").await;
    }

    let (validated, validation_skip_reason) = summarize_validation(&validation_outcome);

    Ok(SubscriptionPersistResult {
        config_path: target_path.to_string_lossy().to_string(),
        subscription_upload: None,
        subscription_download: None,
        subscription_total: None,
        subscription_expire: None,
        validated,
        validation_skip_reason,
        preferred_kernel: preferred_kernel.map(|kind| kind.as_str().to_string()),
    })
}

#[tauri::command]
pub async fn get_current_config(app_handle: AppHandle) -> Result<String, String> {
    let app_config = db_get_app_config(app_handle)
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;

    let primary_path = app_config
        .active_config_path
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::get_config_dir().join("config.json"));

    // Mihomo 实际运行的是原生 Clash YAML（订阅侧的 *.mihomo.yaml，或旧订阅
    // 首次切换时编译出的兼容副本）。订阅页的「查看/编辑当前配置」必须展示
    // 这份文件，否则用户看到并保存的是 sing-box JSON，和内核真正加载的配置无关。
    if KernelKind::parse(&app_config.active_kernel) == KernelKind::Mihomo {
        let native_path = mihomo_native_path_for(&primary_path);
        if native_path.exists() {
            return std::fs::read_to_string(&native_path)
                .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e));
        }
        let runtime_path = paths::get_kernel_config_path_for(KernelKind::Mihomo);
        if runtime_path.exists() {
            return std::fs::read_to_string(&runtime_path)
                .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e));
        }
        return Err("Mihomo 配置不存在（请先启动 Mihomo 内核）".to_string());
    }

    if !primary_path.exists() {
        return Err(messages::ERR_CONFIG_READ_FAILED.to_string());
    }

    std::fs::read_to_string(primary_path)
        .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e))
}

#[tauri::command]
pub async fn set_active_config_path(
    app_handle: AppHandle,
    config_path: Option<String>,
    use_original_config: Option<bool>,
    auto_select_kernel: Option<bool>,
) -> Result<SetActiveConfigResult, String> {
    let initial_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    let previous = initial_config.active_config_path.clone();
    let current_kernel = KernelKind::parse(&initial_config.active_kernel);

    let preferred_kernel = if auto_select_kernel.unwrap_or(false) {
        match config_path.as_deref() {
            Some(path) if !path.trim().is_empty() => {
                preferred_kernel_for_config_path(&app_handle, path).await
            }
            _ => None,
        }
    } else {
        None
    };

    let mut active_kernel = current_kernel;
    let mut kernel_switched = false;
    let mut kernel_fallback = None;
    if let Some(target) = preferred_kernel {
        if target != current_kernel {
            match select_kernel(&app_handle, target).await {
                Ok(outcome) => {
                    active_kernel = outcome.active_kernel;
                    kernel_switched = outcome.switched;
                    if kernel_switched {
                        info!(
                            "按订阅首选内核自动切换: {} -> {}",
                            current_kernel.as_str(),
                            active_kernel.as_str()
                        );
                    }
                }
                Err(error) => {
                    warn!(
                        "订阅首选内核 {} 自动切换失败，保持 {} 兼容运行: {}",
                        target.as_str(),
                        current_kernel.as_str(),
                        error
                    );
                    kernel_fallback = Some(error);
                }
            }
        }
    }

    // select_kernel 可能已把新的 active_kernel 落库，重新读取后再写 active_config_path，
    // 避免用旧快照覆盖刚保存的内核选择。
    let mut app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    if kernel_switched {
        active_kernel = KernelKind::parse(&app_config.active_kernel);
    }
    app_config.active_config_path = config_path;
    info!(
        "设置 active_config_path: {:?} -> {:?}",
        previous, app_config.active_config_path
    );

    db_save_app_config_internal(app_config.clone(), &app_handle)
        .await
        .map_err(|e| format!("保存配置路径失败: {}", e))?;

    let force_restart =
        active_config_change_requires_restart(&previous, &app_config.active_config_path)
            || kernel_switched;
    apply_runtime_config_update(
        &app_handle,
        &app_config,
        use_original_config,
        force_restart,
        "active-config-path-updated",
    )
    .await;

    Ok(SetActiveConfigResult {
        active_kernel: active_kernel.as_str().to_string(),
        kernel_switched,
        preferred_kernel: preferred_kernel.map(|kind| kind.as_str().to_string()),
        kernel_fallback,
    })
}

#[tauri::command]
pub fn delete_subscription_config(config_path: String) -> Result<(), String> {
    let path = PathBuf::from(&config_path);

    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除配置文件失败: {}", e))?;
    }

    let backup = path.with_extension("bak");
    if backup.exists() {
        let _ = std::fs::remove_file(&backup);
    }
    let injected = path.with_extension("injected");
    if injected.exists() {
        let _ = std::fs::remove_file(&injected);
    }
    remove_native_subscription_config(&path);

    Ok(())
}

#[tauri::command]
pub async fn rollback_subscription_config(
    app_handle: AppHandle,
    config_path: String,
) -> Result<String, String> {
    let path = PathBuf::from(&config_path);
    let backup = path.with_extension("bak");

    if !backup.exists() {
        return Err("未找到可用于回滚的备份文件".to_string());
    }

    std::fs::copy(&backup, &path).map_err(|e| format!("回滚配置失败: {}", e))?;
    rollback_native_subscription_config(&path);

    // 回滚把配置恢复成"上一次订阅写入前"的样子，那份内容里没有自定义规则
    // （.bak 是订阅写盘前的快照）。这里补一次注入，否则规则会静默消失。
    if let Err(e) = reapply_custom_rules_to(&app_handle, &path).await {
        warn!("回滚后重新注入自定义规则失败: {}", e);
    }

    Ok(config_path)
}

#[tauri::command]
pub async fn toggle_proxy_mode(app_handle: AppHandle, mode: String) -> Result<String, String> {
    mode::toggle_proxy_mode_impl(app_handle, mode).await
}

#[tauri::command]
pub async fn get_current_proxy_mode(app_handle: AppHandle) -> Result<String, String> {
    mode::get_current_proxy_mode_impl(app_handle).await
}

async fn write_generated_singbox_config(
    app_handle: &AppHandle,
    app_config: &AppConfig,
    target_path: &Path,
    extracted_nodes: &[Value],
) -> Result<(ValidationOutcome, Value), Box<dyn Error>> {
    let work_dir = crate::shared::utils::app_util::get_work_dir_sync();
    // 带上平台 profile：移动端不能写 `services: [api]`（见 config_service::platform_profile）
    let config = config_generator::generate_config_with_nodes(
        app_config,
        extracted_nodes,
        &default_gen_paths(),
        &crate::shared::system::config_service::platform_profile(),
    )
    .map_err(|e| format!("生成配置失败: {}", e))?;

    let dir = target_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from(&work_dir).join("sing-box"));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        error!("{}: {}", messages::ERR_CREATE_DIR_FAILED, e);
    }

    let _backup = backup_existing_config(target_path);
    let config_str = serde_json::to_string_pretty(&config)?;
    // 写前让 sing-box 真正校验一次，失败时回退到原配置；通过/降级都做原子 rename。
    let outcome = config_validator::validate_singbox_config_inline(target_path, &config_str)?;
    info!(
        "sing-box 配置已写入 {:?}（校验结果: {:?}）",
        target_path, outcome
    );
    // 记录归属：这份配置由本程序生成，后续补丁按归属精确改写
    persist_ownership(app_handle, target_path, &config).await;
    // 订阅是"整份重写"配置：之前注入的自定义规则会被静默抹掉，而数据库里规则仍是启用状态。
    if let Err(e) = reapply_custom_rules_to(app_handle, target_path).await {
        warn!("重新注入自定义规则失败（不影响订阅应用）: {}", e);
    }
    Ok((outcome, config))
}

async fn download_and_process_subscription(
    url: &str,
    use_original_config: bool,
    app_handle: &AppHandle,
    app_config: &AppConfig,
    target_path: &Path,
) -> Result<
    (
        Option<SubscriptionUserInfo>,
        ValidationOutcome,
        Option<KernelKind>,
    ),
    Box<dyn Error>,
> {
    let work_dir = crate::shared::utils::app_util::get_work_dir_sync();
    let sing_box_dir = Path::new(&work_dir).join("sing-box");

    if !sing_box_dir.exists() {
        info!("正在创建Sing-Box目录: {:?}", sing_box_dir);
        if let Err(e) = std::fs::create_dir_all(&sing_box_dir) {
            let err_msg = format!("创建Sing-Box目录失败: {}", e);
            error!("{}", err_msg);
            return Err(err_msg.into());
        }
    }

    info!("开始下载订阅: {}", url);

    // 生成自有配置时优先请求 Clash 格式（节点集合最完整，含 anytls 等
    // sing-box 目标不支持的协议）；“原始配置”模式保持默认 UA 以拿到 sing-box JSON。
    let strategy = FetchStrategy::for_mode(use_original_config);
    let preferred_user_agent = strategy.preferred_user_agent;

    let fetched = fetch_subscription_content(url, preferred_user_agent)
        .await
        .map_err(|error| error.to_string());
    let (response_text, userinfo) = match fetched {
        Ok(result) => result,
        Err(error_message) => {
            if strategy.allows_default_user_agent_fallback() {
                // 少数机场对不认识的 UA 直接返回 4xx；回退默认 UA，避免换 UA 引入新故障。
                info!("兼容 UA 下载失败，回退到默认 UA 重试: {}", error_message);
                fetch_subscription_content(url, None)
                    .await
                    .map_err(|e| format!("{}: {}", messages::ERR_SUBSCRIPTION_FAILED, e))?
            } else {
                return Err(
                    format!("{}: {}", messages::ERR_SUBSCRIPTION_FAILED, error_message).into(),
                );
            }
        }
    };

    info!("订阅下载成功，内容长度: {} 字节", response_text.len());
    let mut preferred_kernel = detect_preferred_kernel(&response_text);
    let native_mihomo = extract_native_mihomo_source(&response_text);

    if use_original_config {
        info!("使用原始订阅内容，仅修改必要的端口和地址");
        // 部分机场只返回 Clash YAML：Mihomo 直接原生运行，sing-box 侧生成兼容配置。
        if serde_json::from_str::<Value>(&response_text).is_err() {
            if let Some(native_yaml) = native_mihomo {
                let extracted_nodes = extract_nodes_with_fallbacks(&response_text)?;
                if extracted_nodes.is_empty() {
                    return Err("无法从原始 Clash 订阅中提取节点".into());
                }
                let (outcome, config) = write_generated_singbox_config(
                    app_handle,
                    app_config,
                    target_path,
                    &extracted_nodes,
                )
                .await?;
                write_mihomo_native_or_warn(
                    app_handle,
                    target_path,
                    Some(&native_yaml),
                    &config,
                    app_config,
                )
                .await;
                info!(
                    "原始订阅为 Clash YAML：已直接保存 Mihomo 原生配置，并为 sing-box 生成兼容配置"
                );
                return Ok((userinfo, outcome, preferred_kernel));
            }
        }
        let (outcome, config) = process_original_config(&response_text, app_config, target_path)?;
        let native_source = match native_mihomo {
            Some(source) => Some(source),
            None => fetch_clash_native_content(url).await,
        };
        write_mihomo_native_or_warn(
            app_handle,
            target_path,
            native_source.as_deref(),
            &config,
            app_config,
        )
        .await;
        return Ok((userinfo, outcome, preferred_kernel));
    }

    let mut extracted_nodes = extract_nodes_with_fallbacks(&response_text)?;

    // Clash 转换器还不认识的协议类型（ssr / socks / http / snell / wireguard /
    // tailscale 等）——这些节点要从默认 UA（sing-box JSON）的响应里补回来，
    // 否则「订阅改用 Clash UA」会静默削弱协议能力。
    let missing_types = collect_unconvertible_clash_proxy_types(&response_text);
    if !missing_types.is_empty() {
        warn!(
            "Clash 订阅中有 {} 种协议当前转换器不支持，将用默认 UA 补齐: {}",
            missing_types.len(),
            missing_types.join(", ")
        );
    }

    // 兼容 UA 可能让部分只认 sing-box 的机场返回错误页/空内容；
    // 此时回退到默认 UA 再试一次，避免“换个 UA 把原本能用的订阅弄挂”。
    // 两种诉求（回退 + 补齐协议）共用同一次默认 UA 拉取，避免重复请求。
    let mut userinfo = userinfo;
    let needs_default_user_agent = strategy
        .should_retry_with_default_user_agent(extracted_nodes.len())
        || !missing_types.is_empty();
    if needs_default_user_agent && strategy.allows_default_user_agent_fallback() {
        info!("使用默认 UA 拉取一次订阅（补齐节点 / 回退）...");
        match fetch_subscription_content(url, None).await {
            Ok((default_text, default_userinfo)) => {
                let default_nodes = extract_nodes_with_fallbacks(&default_text)?;
                if !default_nodes.is_empty() {
                    if extracted_nodes.is_empty() {
                        // 一个节点都没解析出来 → 直接改用默认 UA 的结果。
                        extracted_nodes = default_nodes;
                    } else {
                        let supplemented = supplement_missing_protocols(
                            &extracted_nodes,
                            &default_nodes,
                            &missing_types,
                        );
                        if !supplemented.is_empty() {
                            info!("用默认 UA 补齐了 {} 个节点", supplemented.len());
                            extracted_nodes.extend(supplemented);
                        }
                    }
                    userinfo = userinfo.or(default_userinfo);
                    if preferred_kernel.is_none() {
                        preferred_kernel = detect_preferred_kernel(&default_text);
                    }
                }
            }
            Err(e) => info!("默认 UA 拉取失败: {}", e),
        }
    }

    if extracted_nodes.is_empty() {
        error!("无法从订阅内容提取节点信息，已尝试所有解码方式");
        return Err(
            "无法从订阅内容提取节点信息（支持 sing-box JSON / Clash YAML / URI 列表，且可 base64 封装），请检查订阅链接或内容格式"
                .into(),
        );
    }

    info!(
        "成功提取到 {} 个节点，准备应用到配置",
        extracted_nodes.len()
    );

    info!("正在保存配置到: {:?}", target_path);
    let (outcome, config) =
        write_generated_singbox_config(app_handle, app_config, target_path, &extracted_nodes)
            .await?;
    write_mihomo_native_or_warn(
        app_handle,
        target_path,
        native_mihomo.as_deref(),
        &config,
        app_config,
    )
    .await;
    info!("订阅已更新并应用到模板，配置已保存");
    Ok((userinfo, outcome, preferred_kernel))
}

async fn process_subscription_content(
    content: String,
    use_original_config: bool,
    app_handle: &AppHandle,
    app_config: &AppConfig,
    target_path: &Path,
) -> Result<(ValidationOutcome, Option<KernelKind>), Box<dyn Error>> {
    let preferred_kernel = detect_preferred_kernel(&content);
    let native_mihomo = extract_native_mihomo_source(&content);
    if use_original_config {
        info!("使用原始配置内容，仅调整端口和地址");
        if serde_json::from_str::<Value>(&content).is_err() {
            if let Some(native_yaml) = native_mihomo {
                let extracted_nodes = extract_nodes_with_fallbacks(&content)?;
                if extracted_nodes.is_empty() {
                    return Err("无法从原始 Clash 订阅中提取节点".into());
                }
                let (outcome, config) = write_generated_singbox_config(
                    app_handle,
                    app_config,
                    target_path,
                    &extracted_nodes,
                )
                .await?;
                write_mihomo_native_or_warn(
                    app_handle,
                    target_path,
                    Some(&native_yaml),
                    &config,
                    app_config,
                )
                .await;
                return Ok((outcome, preferred_kernel));
            }
        }
        let (outcome, config) = process_original_config(&content, app_config, target_path)?;
        write_mihomo_native_or_warn(
            app_handle,
            target_path,
            native_mihomo.as_deref(),
            &config,
            app_config,
        )
        .await;
        return Ok((outcome, preferred_kernel));
    }

    let extracted_nodes = extract_nodes_with_fallbacks(&content)?;
    info!("从手动内容提取到 {} 个节点", extracted_nodes.len());

    if extracted_nodes.is_empty() {
        return Err("无法从配置内容提取节点，请检查格式".into());
    }

    info!("正在保存手动配置到: {:?}", target_path);
    let (outcome, config) =
        write_generated_singbox_config(app_handle, app_config, target_path, &extracted_nodes)
            .await?;
    write_mihomo_native_or_warn(
        app_handle,
        target_path,
        native_mihomo.as_deref(),
        &config,
        app_config,
    )
    .await;
    Ok((outcome, preferred_kernel))
}

fn process_original_config(
    content: &str,
    app_config: &AppConfig,
    target_path: &Path,
) -> Result<(ValidationOutcome, Value), Box<dyn Error>> {
    info!("处理原始订阅配置，仅调整端口");

    let mut config: Value = serde_json::from_str(content)?;
    // 带上平台 profile：移动端不写 `services: [api]`（见 config_service::platform_profile）
    let intent = singbox_core::config::config_intent::ConfigIntent::from_app_config(app_config)
        .with_platform(&crate::shared::system::config_service::platform_profile());
    apply_port_settings_only_with_intent(&mut config, &intent);

    info!("正在保存配置到: {:?}", target_path);

    if let Some(parent) = target_path.parent() {
        if !parent.exists() {
            info!("创建配置目录: {:?}", parent);
            if let Err(e) = std::fs::create_dir_all(parent) {
                let err_msg = format!("创建配置目录失败: {}", e);
                error!("{}", err_msg);
                return Err(err_msg.into());
            }
        }
    }

    let config_str = serde_json::to_string_pretty(&config)?;

    let _backup = backup_existing_config(target_path);

    let outcome = config_validator::validate_singbox_config_inline(target_path, &config_str)?;
    info!(
        "原始订阅配置已写入 {:?}（校验结果: {:?}）",
        target_path, outcome
    );

    info!("原始订阅配置（修改端口后）已成功保存");
    Ok((outcome, config))
}

/// 记录"这份配置由本程序生成"的归属信息。
///
/// 归属随配置一起落库（`generic_config` 的 `managed_config_tags:<路径>`），
/// 补丁路径据此判断"能不能按设置改写这份配置"——避免误改用户导入的原始配置。
///
/// 原始订阅配置（`use_original_config`）不由本程序生成，**不记录归属**。
async fn persist_ownership(app_handle: &AppHandle, target_path: &Path, config: &Value) {
    let storage = match get_enhanced_storage(app_handle).await {
        Ok(storage) => storage,
        Err(error) => {
            warn!("保存配置归属失败（不影响订阅应用）: {}", error);
            return;
        }
    };

    let record = Ownership::claimed(config);
    let key = ownership::storage_key(&target_path.to_string_lossy());
    if let Err(error) = storage.save_generic_config(&key, &record).await {
        warn!("保存配置归属失败（不影响订阅应用）: {}", error);
    }
}

#[cfg(test)]
#[path = "subscription_service.tests.rs"]
mod tests;
