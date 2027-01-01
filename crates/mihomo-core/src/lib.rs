//! Mihomo（Clash.Meta）配置编译核心。
//!
//! 项目的订阅、设置与自定义规则仍以 sing-box JSON 配置为单一语义来源；
//! 选择 Mihomo 运行时，由本 crate 把该配置编译为一份等价的 Mihomo YAML：
//! 节点 → `proxies`、selector/urltest → `proxy-groups`、route.rules → `rules`、
//! DNS/TUN/API 端口 → 顶层配置。

mod dns;
pub mod native;
mod nodes;
mod rules;

pub use native::{
    is_native_subscription_yaml, prepare_native_runtime_config, NativeRuntimeOptions,
    PreparedNativeConfig,
};

use dns::{build_dns, build_sniffer, build_tun, resolve_endpoint};
use serde_json::{json, Value};
use singbox_core::model::state_model::AppConfig;
use std::collections::HashSet;

/// 编译结果：YAML 文本 + 可观测的降级信息。
#[derive(Debug, Clone)]
pub struct CompiledMihomo {
    pub config: Value,
    pub yaml: String,
    pub warnings: Vec<String>,
    pub skipped_nodes: Vec<String>,
    pub proxy_count: usize,
    pub group_count: usize,
    pub rule_count: usize,
}

/// 把 sing-box 语义配置编译为 Mihomo YAML。
pub fn compile_config(singbox: &Value, app_config: &AppConfig) -> Result<CompiledMihomo, String> {
    if !singbox.is_object() {
        return Err("sing-box 配置不是对象，无法编译为 Mihomo 配置".to_string());
    }

    let mut warnings = Vec::new();
    let mut skipped_nodes = Vec::new();
    let outbounds = singbox
        .get("outbounds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut proxies = Vec::new();
    let mut proxy_names = HashSet::new();
    let mut group_defs: Vec<(String, &'static str, Vec<String>, Option<Value>)> = Vec::new();
    let mut group_names = HashSet::new();

    for outbound in &outbounds {
        let kind = outbound.get("type").and_then(Value::as_str).unwrap_or("");
        let tag = outbound.get("tag").and_then(Value::as_str).unwrap_or("");
        if tag.is_empty() {
            continue;
        }
        match kind {
            "selector" | "urltest" => {
                let group_type = if kind == "urltest" {
                    "url-test"
                } else {
                    "select"
                };
                let members = outbound
                    .get("outbounds")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                group_names.insert(tag.to_string());
                group_defs.push((
                    tag.to_string(),
                    group_type,
                    members,
                    (kind == "urltest").then(|| outbound.clone()),
                ));
            }
            "direct" | "block" | "dns" => {}
            _ => match nodes::convert_proxy(outbound, &mut warnings) {
                Some(proxy) => {
                    proxy_names.insert(tag.to_string());
                    proxies.push(proxy);
                }
                None => skipped_nodes.push(format!("{} ({})", tag, kind)),
            },
        }
    }

    let valid_targets: HashSet<String> = proxy_names
        .union(&group_names)
        .cloned()
        .collect::<HashSet<_>>();

    let mut proxy_groups = Vec::new();
    for (tag, group_type, members, source) in &group_defs {
        let mut resolved = Vec::new();
        let mut seen = HashSet::new();
        for member in members {
            let target = if valid_targets.contains(member.as_str()) {
                member.clone()
            } else if let Some(builtin) = map_target_builtin(member) {
                builtin
            } else {
                warnings.push(format!(
                    "分组 {} 引用了不可用的出站 {}，已忽略",
                    tag, member
                ));
                continue;
            };
            if target != *tag && seen.insert(target.clone()) {
                resolved.push(target);
            }
        }
        if resolved.is_empty() {
            resolved.push("DIRECT".to_string());
        }
        let mut group = json!({
            "name": tag,
            "type": group_type,
            "proxies": resolved,
        });
        if *group_type == "url-test" {
            let source = source.as_ref().cloned().unwrap_or_else(|| json!({}));
            let url = source
                .get("url")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(app_config.singbox_urltest_url.as_str());
            let interval = source
                .get("interval")
                .and_then(Value::as_str)
                .map(parse_interval_seconds)
                .unwrap_or(180);
            let tolerance = source
                .get("tolerance")
                .and_then(Value::as_u64)
                .unwrap_or(50);
            group["url"] = json!(url);
            group["interval"] = json!(interval);
            group["tolerance"] = json!(tolerance);
        }
        proxy_groups.push(group);
    }

    let rules = rules::build_rules(singbox, app_config, &valid_targets, &mut warnings);

    let mut root = resolve_endpoint(singbox, app_config);
    root["dns"] = build_dns(singbox, app_config, default_proxy_group(&proxy_groups));
    if let Some(tun) = build_tun(singbox, app_config) {
        root["tun"] = tun;
    }
    root["sniffer"] = build_sniffer();
    root["proxies"] = Value::Array(proxies.clone());
    root["proxy-groups"] = Value::Array(proxy_groups.clone());
    root["rules"] = json!(rules);

    let yaml = to_yaml(&root)?;
    let rule_count = rules.len();

    Ok(CompiledMihomo {
        config: root,
        yaml,
        warnings,
        skipped_nodes,
        proxy_count: proxies.len(),
        group_count: proxy_groups.len(),
        rule_count,
    })
}

fn default_proxy_group(groups: &[Value]) -> Option<&str> {
    groups
        .iter()
        .find(|group| group.get("type").and_then(Value::as_str) == Some("select"))
        .and_then(|group| group.get("name").and_then(Value::as_str))
        .or_else(|| {
            groups
                .first()
                .and_then(|group| group.get("name").and_then(Value::as_str))
        })
}

fn map_target_builtin(tag: &str) -> Option<String> {
    match tag {
        "direct" => Some("DIRECT".to_string()),
        "block" => Some("REJECT".to_string()),
        _ => None,
    }
}

fn parse_interval_seconds(raw: &str) -> u64 {
    let trimmed = raw.trim();
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return seconds.max(1);
    }
    let (digits, multiplier) = match trimmed.chars().last() {
        Some('s') => (&trimmed[..trimmed.len() - 1], 1),
        Some('m') => (&trimmed[..trimmed.len() - 1], 60),
        Some('h') => (&trimmed[..trimmed.len() - 1], 3600),
        Some('d') => (&trimmed[..trimmed.len() - 1], 86400),
        _ => (trimmed, 60),
    };
    digits
        .trim()
        .parse::<u64>()
        .map(|value| (value * multiplier).max(1))
        .unwrap_or(180)
}

/// 供调用方在编译前快速确认当前配置是否包含可迁移节点。
pub fn count_supported_proxy_candidates(singbox: &Value) -> usize {
    singbox
        .get("outbounds")
        .and_then(Value::as_array)
        .map(|outbounds| {
            outbounds
                .iter()
                .filter(|outbound| {
                    !matches!(
                        outbound.get("type").and_then(Value::as_str).unwrap_or(""),
                        "selector" | "urltest" | "direct" | "block" | "dns"
                    )
                })
                .count()
        })
        .unwrap_or(0)
}

pub fn to_yaml(config: &Value) -> Result<String, String> {
    serde_yaml::to_string(config).map_err(|e| format!("序列化 Mihomo YAML 失败: {}", e))
}

pub fn parse_yaml(yaml: &str) -> Result<Value, String> {
    let value: serde_yaml::Value =
        serde_yaml::from_str(yaml).map_err(|e| format!("解析 Mihomo YAML 失败: {}", e))?;
    serde_json::to_value(value).map_err(|e| format!("转换 Mihomo 配置失败: {}", e))
}

#[cfg(test)]
mod tests;
