//! Mihomo（Clash.Meta）外部控制器 REST API 适配。
//!
//! 把前端已有的 sing-box 数据模型（Groups / OutboundList / ClashModeStatus /
//! ConnectionsPayload 等）映射为 Mihomo REST 响应，保证命令层与前端无需分支。

use crate::shared::proxy_service::connection_state::{
    ConnectionItem, ConnectionMetadata, ConnectionsPayload,
};
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::proxy_runtime::active_api_port;
use crate::singbox_api::{
    ClashModeStatus, DeprecatedWarnings, Group, GroupItem, Groups, LogLevel, OutboundList,
    ServiceStatus, ServiceStatusSnapshot,
};
use serde_json::Value;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::LazyLock;
use std::time::Duration;
use tauri::AppHandle;

static MIHOMO_STARTED_AT: AtomicI64 = AtomicI64::new(0);

/// Mihomo 自动注入的内置分组，不属于订阅配置，不应出现在代理组列表里。
const MIHOMO_BUILTIN_GROUPS: &[&str] = &["GLOBAL"];

/// Mihomo 自动注入的内置出站；DIRECT / REJECT 保留给「出站总览」展示。
const MIHOMO_BUILTIN_OUTBOUNDS: &[&str] =
    &["GLOBAL", "PASS", "PASS-RULE", "COMPATIBLE", "REJECT-DROP"];

pub fn mark_started_now() {
    let now = chrono::Utc::now().timestamp();
    MIHOMO_STARTED_AT.store(now, Ordering::SeqCst);
}

pub fn started_at() -> i64 {
    let value = MIHOMO_STARTED_AT.load(Ordering::SeqCst);
    if value > 0 {
        value
    } else {
        chrono::Utc::now().timestamp()
    }
}

async fn api_base(app_handle: &AppHandle) -> Result<String, String> {
    let config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    Ok(format!(
        "http://127.0.0.1:{}",
        active_api_port(config.api_port)
    ))
}

async fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .connect_timeout(Duration::from_secs(2))
            .no_proxy()
            .build()
            .map_err(|e| format!("创建 Mihomo REST 客户端失败: {}", e))
    });
    CLIENT.as_ref().map_err(Clone::clone)
}

async fn request_json(
    app_handle: &AppHandle,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let base = api_base(app_handle).await?;
    let client = client().await?;
    let mut request = client.request(method, format!("{}{}", base, path));
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request
        .send()
        .await
        .map_err(|e| format!("Mihomo API 请求失败: {}", e))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| format!("读取 Mihomo API 响应失败: {}", e))?;
    if !status.is_success() {
        let snippet = text.trim();
        let detail = if snippet.is_empty() {
            status.to_string()
        } else {
            format!("{}: {}", status, snippet)
        };
        return Err(format!("Mihomo API 返回错误: {}", detail));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("解析 Mihomo API 响应失败: {}", e))
}

async fn get_json(app_handle: &AppHandle, path: &str) -> Result<Value, String> {
    request_json(app_handle, reqwest::Method::GET, path, None).await
}

async fn send_no_body(
    app_handle: &AppHandle,
    method: reqwest::Method,
    path: &str,
) -> Result<(), String> {
    request_json(app_handle, method, path, None)
        .await
        .map(|_| ())
}

pub async fn version(app_handle: &AppHandle) -> Result<String, String> {
    let value = get_json(app_handle, "/version").await?;
    Ok(value
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .trim_start_matches('v')
        .to_string())
}

pub async fn groups(app_handle: &AppHandle) -> Result<Groups, String> {
    let value = get_json(app_handle, "/proxies").await?;
    Ok(groups_from_proxies(&value))
}

pub fn groups_from_proxies(value: &Value) -> Groups {
    let Some(map) = value.get("proxies").and_then(Value::as_object) else {
        return Groups::default();
    };
    let mut groups = Vec::new();
    for (name, proxy) in map {
        if MIHOMO_BUILTIN_GROUPS.contains(&name.as_str()) {
            continue;
        }
        let Some(members) = proxy.get("all").and_then(Value::as_array) else {
            continue;
        };
        let group_type = map_group_type(proxy.get("type").and_then(Value::as_str).unwrap_or(""));
        let items: Vec<GroupItem> = members
            .iter()
            .filter_map(|item| item.as_str())
            .map(|member| {
                let (delay, time) = map.get(member).map(history_delay).unwrap_or((0, 0));
                GroupItem {
                    tag: member.to_string(),
                    item_type: map
                        .get(member)
                        .and_then(|entry| entry.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("Direct")
                        .to_string(),
                    url_test_time: time,
                    url_test_delay: delay,
                }
            })
            .collect();
        let selected = proxy
            .get("now")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| items.first().map(|item| item.tag.clone()))
            .unwrap_or_default();
        let selectable = group_type == "selector";
        groups.push(Group {
            tag: name.clone(),
            group_type,
            selectable,
            selected,
            is_expand: true,
            items,
        });
    }
    Groups { group: groups }
}

fn history_delay(entry: &Value) -> (i32, i64) {
    let Some(history) = entry.get("history").and_then(Value::as_array) else {
        return (0, 0);
    };
    let Some(last) = history.last() else {
        return (0, 0);
    };
    let delay = last
        .get("delay")
        .and_then(Value::as_u64)
        .map(|value| value.min(i32::MAX as u64) as i32)
        .unwrap_or(0);
    let time = last
        .get("time")
        .and_then(Value::as_str)
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|parsed| parsed.timestamp())
        .unwrap_or(0);
    (delay, time)
}

fn map_group_type(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "selector" => "selector".to_string(),
        "urltest" => "urltest".to_string(),
        other => other.to_string(),
    }
}

pub async fn select_outbound(
    app_handle: &AppHandle,
    group: &str,
    proxy: &str,
) -> Result<(), String> {
    let path = format!("/proxies/{}", urlencoding::encode(group));
    request_json(
        app_handle,
        reqwest::Method::PUT,
        &path,
        Some(serde_json::json!({ "name": proxy })),
    )
    .await
    .map(|_| ())
}

pub async fn url_test(
    app_handle: &AppHandle,
    group: &str,
    url: &str,
    timeout_ms: u64,
) -> Result<(), String> {
    let path = format!(
        "/group/{}/delay?url={}&timeout={}&expected=200-399",
        urlencoding::encode(group),
        urlencoding::encode(url),
        timeout_ms
    );
    get_json(app_handle, &path).await.map(|_| ())
}

/// 单节点延迟测试（`GET /proxies/{name}/delay`）。
///
/// Mihomo 返回 `{"delay": 123}`；超时/失败时 REST 返回非 2xx，由 `request_json`
/// 转成 `Err`。sing-box 1.14 gRPC 没有对应 RPC，调用方需要先按能力矩阵判断。
pub async fn proxy_delay(
    app_handle: &AppHandle,
    proxy: &str,
    url: &str,
    timeout_ms: u64,
) -> Result<i32, String> {
    let path = format!(
        "/proxies/{}/delay?url={}&timeout={}&expected=200-399",
        urlencoding::encode(proxy),
        urlencoding::encode(url),
        timeout_ms
    );
    let value = get_json(app_handle, &path).await?;
    Ok(delay_from_value(&value))
}

pub fn delay_from_value(value: &Value) -> i32 {
    value
        .get("delay")
        .and_then(Value::as_i64)
        .map(|delay| delay.clamp(0, i32::MAX as i64) as i32)
        .unwrap_or(0)
}

pub async fn close_all_connections(app_handle: &AppHandle) -> Result<(), String> {
    send_no_body(app_handle, reqwest::Method::DELETE, "/connections").await
}

pub async fn close_connection(app_handle: &AppHandle, id: &str) -> Result<(), String> {
    let path = format!("/connections/{}", urlencoding::encode(id));
    send_no_body(app_handle, reqwest::Method::DELETE, &path).await
}

pub async fn clash_mode_status(app_handle: &AppHandle) -> Result<ClashModeStatus, String> {
    let value = get_json(app_handle, "/configs").await?;
    let mode = value
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("rule")
        .to_ascii_lowercase();
    Ok(ClashModeStatus {
        mode_list: vec![
            "rule".to_string(),
            "global".to_string(),
            "direct".to_string(),
        ],
        current_mode: mode,
    })
}

pub async fn set_clash_mode(app_handle: &AppHandle, mode: &str) -> Result<(), String> {
    request_json(
        app_handle,
        reqwest::Method::PATCH,
        "/configs",
        Some(serde_json::json!({ "mode": mode })),
    )
    .await
    .map(|_| ())
}

pub async fn outbounds(app_handle: &AppHandle) -> Result<OutboundList, String> {
    let value = get_json(app_handle, "/proxies").await?;
    Ok(outbounds_from_proxies(&value))
}

pub fn outbounds_from_proxies(value: &Value) -> OutboundList {
    let Some(map) = value.get("proxies").and_then(Value::as_object) else {
        return OutboundList::default();
    };
    let outbounds = map
        .iter()
        .filter(|(name, _)| !MIHOMO_BUILTIN_OUTBOUNDS.contains(&name.as_str()))
        .map(|(name, entry)| {
            let (delay, time) = history_delay(entry);
            GroupItem {
                tag: name.clone(),
                item_type: entry
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("Unknown")
                    .to_string(),
                url_test_time: time,
                url_test_delay: delay,
            }
        })
        .collect();
    OutboundList { outbounds }
}

pub async fn default_log_level(app_handle: &AppHandle) -> Result<LogLevel, String> {
    let value = get_json(app_handle, "/configs").await?;
    let raw = value
        .get("log-level")
        .and_then(Value::as_str)
        .unwrap_or("info")
        .to_ascii_lowercase();
    Ok(match raw.as_str() {
        "panic" => LogLevel::Panic,
        "fatal" => LogLevel::Fatal,
        "error" => LogLevel::Error,
        "warn" | "warning" => LogLevel::Warn,
        "debug" => LogLevel::Debug,
        "trace" => LogLevel::Trace,
        _ => LogLevel::Info,
    })
}

pub fn deprecated_warnings() -> DeprecatedWarnings {
    DeprecatedWarnings::default()
}

pub async fn service_status(app_handle: &AppHandle) -> Result<ServiceStatusSnapshot, String> {
    let _ = get_json(app_handle, "/version").await?;
    Ok(ServiceStatusSnapshot {
        status: ServiceStatus::Started,
        error_message: String::new(),
    })
}

pub async fn connections_snapshot(app_handle: &AppHandle) -> Result<ConnectionsPayload, String> {
    let value = get_json(app_handle, "/connections").await?;
    Ok(connections_from_value(&value))
}

pub fn connections_from_value(value: &Value) -> ConnectionsPayload {
    let connections = value
        .get("connections")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(connection_item).collect())
        .unwrap_or_default();
    ConnectionsPayload {
        connections,
        upload_total: value
            .get("uploadTotal")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        download_total: value
            .get("downloadTotal")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        memory: 0,
    }
}

fn connection_item(value: &Value) -> Option<ConnectionItem> {
    let id = value.get("id").and_then(Value::as_str)?.to_string();
    let metadata = value.get("metadata").cloned().unwrap_or(Value::Null);
    let read = |key: &str| metadata_string(&metadata, key);
    Some(ConnectionItem {
        id,
        chains: value
            .get("chains")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        rule: value
            .get("rule")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        rule_payload: value
            .get("rulePayload")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        start: value
            .get("start")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        upload: value.get("upload").and_then(Value::as_i64).unwrap_or(0),
        download: value.get("download").and_then(Value::as_i64).unwrap_or(0),
        metadata: ConnectionMetadata {
            network: read("network").unwrap_or_default(),
            ty: read("type").unwrap_or_default(),
            source_ip: read("sourceIP").unwrap_or_default(),
            destination_ip: read("destinationIP").unwrap_or_default(),
            source_port: read("sourcePort").unwrap_or_default(),
            destination_port: read("destinationPort").unwrap_or_default(),
            host: read("host").unwrap_or_default(),
            dns_mode: read("dnsMode").unwrap_or_default(),
            process: read("process").unwrap_or_default(),
            process_path: read("processPath").unwrap_or_default(),
            inbound_name: read("inboundName").unwrap_or_default(),
            inbound_user: read("inboundUser").unwrap_or_default(),
            uid: metadata
                .get("uid")
                .and_then(Value::as_i64)
                .map(|value| value as i32),
        },
    })
}

/// 当前活跃内核是否为 Mihomo。
pub async fn is_active(app_handle: &AppHandle) -> bool {
    db_get_app_config(app_handle.clone())
        .await
        .map(|config| {
            kernel_contract::KernelKind::parse(&config.active_kernel)
                == kernel_contract::KernelKind::Mihomo
        })
        .unwrap_or(false)
}

fn metadata_string(metadata: &Value, key: &str) -> Option<String> {
    let value = metadata.get(key)?;
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn maps_mihomo_proxies_to_groups_and_delays() {
        let value = json!({
            "proxies": {
                "手动切换": {
                    "name": "手动切换",
                    "type": "Selector",
                    "now": "节点 A",
                    "all": ["自动选择", "节点 A", "DIRECT"]
                },
                "自动选择": {
                    "name": "自动选择",
                    "type": "URLTest",
                    "now": "节点 A",
                    "all": ["节点 A"]
                },
                "节点 A": {
                    "name": "节点 A",
                    "type": "Vmess",
                    "history": [{ "time": "2027-01-01T00:00:00Z", "delay": 88 }]
                }
            }
        });
        let groups = groups_from_proxies(&value);
        assert_eq!(groups.group.len(), 2);
        let manual = groups.group.iter().find(|g| g.tag == "手动切换").unwrap();
        assert_eq!(manual.group_type, "selector");
        assert!(manual.selectable);
        assert_eq!(manual.selected, "节点 A");
        let item = manual.items.iter().find(|i| i.tag == "节点 A").unwrap();
        assert_eq!(item.url_test_delay, 88);
        let auto = groups.group.iter().find(|g| g.tag == "自动选择").unwrap();
        assert_eq!(auto.group_type, "urltest");
        assert!(!auto.selectable);
    }

    #[test]
    fn maps_proxy_delay_value() {
        assert_eq!(delay_from_value(&json!({ "delay": 123 })), 123);
        assert_eq!(delay_from_value(&json!({ "delay": 0 })), 0);
        assert_eq!(delay_from_value(&json!({})), 0);
    }

    #[test]
    fn filters_builtin_mihomo_groups_and_outbounds() {
        let value = json!({
            "proxies": {
                "GLOBAL": {
                    "name": "GLOBAL",
                    "type": "Selector",
                    "now": "DIRECT",
                    "all": ["DIRECT", "REJECT", "节点 A"]
                },
                "AUTO": {
                    "name": "AUTO",
                    "type": "URLTest",
                    "now": "节点 A",
                    "all": ["节点 A"]
                },
                "节点 A": { "name": "节点 A", "type": "Hysteria2", "history": [] },
                "DIRECT": { "name": "DIRECT", "type": "Direct" },
                "REJECT": { "name": "REJECT", "type": "Reject" },
                "PASS": { "name": "PASS", "type": "Pass" },
                "COMPATIBLE": { "name": "COMPATIBLE", "type": "Compatible" }
            }
        });

        let groups = groups_from_proxies(&value);
        assert_eq!(groups.group.len(), 1);
        assert_eq!(groups.group[0].tag, "AUTO");

        let outbounds = outbounds_from_proxies(&value);
        let tags: Vec<&str> = outbounds
            .outbounds
            .iter()
            .map(|item| item.tag.as_str())
            .collect();
        assert!(tags.contains(&"DIRECT"));
        assert!(tags.contains(&"REJECT"));
        assert!(tags.contains(&"AUTO"));
        assert!(tags.contains(&"节点 A"));
        assert!(!tags.contains(&"GLOBAL"));
        assert!(!tags.contains(&"PASS"));
        assert!(!tags.contains(&"COMPATIBLE"));
    }

    #[test]
    fn maps_connections_payload() {
        let value = json!({
            "uploadTotal": 100,
            "downloadTotal": 200,
            "connections": [{
                "id": "c1",
                "upload": 10,
                "download": 20,
                "start": "2027-01-01T00:00:00Z",
                "chains": ["节点 A", "手动切换"],
                "rule": "GEOSITE",
                "rulePayload": "cn",
                "metadata": {
                    "network": "tcp",
                    "type": "HTTP",
                    "sourceIP": "127.0.0.1",
                    "destinationIP": "1.1.1.1",
                    "sourcePort": "50000",
                    "destinationPort": "443",
                    "host": "example.com",
                    "dnsMode": "fake-ip",
                    "process": "chrome.exe",
                    "processPath": "C:/chrome.exe",
                    "inboundName": "mixed-in",
                    "uid": 1000
                }
            }]
        });
        let payload = connections_from_value(&value);
        assert_eq!(payload.upload_total, 100);
        assert_eq!(payload.connections.len(), 1);
        let item = &payload.connections[0];
        assert_eq!(item.id, "c1");
        assert_eq!(item.metadata.host, "example.com");
        // rule / rulePayload 位于连接顶层（不是 metadata）
        assert_eq!(item.rule, "GEOSITE");
        assert_eq!(item.rule_payload, "cn");
    }
}
