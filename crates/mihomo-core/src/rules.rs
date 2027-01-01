//! sing-box `route.rules` → Mihomo 规则行。

use serde_json::Value;
use singbox_core::config::common::{
    normalize_default_outbound, PRIVATE_IP_CIDRS, RS_GEOIP_CN, RS_GEOSITE_ADS, RS_GEOSITE_CN,
    RS_GEOSITE_GEOLOCATION_NOT_CN, RS_GEOSITE_PRIVATE,
};
use singbox_core::model::state_model::AppConfig;
use std::collections::HashSet;

pub fn build_rules(
    singbox: &Value,
    app_config: &AppConfig,
    valid_targets: &HashSet<String>,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let mut rules = Vec::new();
    let route = singbox.get("route");
    let raw_rules = route
        .and_then(|route| route.get("rules"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for rule in &raw_rules {
        let action = rule
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("route");
        if matches!(action, "sniff" | "hijack-dns" | "resolve") {
            continue;
        }
        if rule.get("clash_mode").is_some() {
            continue;
        }

        let target = if action == "reject" {
            "REJECT".to_string()
        } else {
            let outbound = rule.get("outbound").and_then(Value::as_str).unwrap_or("");
            match map_target(outbound, valid_targets) {
                Some(target) => target,
                None => {
                    warnings.push(format!("路由规则引用了不可用的出站 {}，已跳过", outbound));
                    continue;
                }
            }
        };

        if let Some(rule_set) = rule.get("rule_set") {
            for tag in rule_set_tags(rule_set) {
                if let Some(line) = rule_set_rule_line(&tag, &target) {
                    rules.push(line);
                } else if action != "reject" {
                    warnings.push(format!("无法转换规则集 {}，已跳过", tag));
                }
            }
        }

        for (field, kind) in [
            ("domain", "DOMAIN"),
            ("domain_suffix", "DOMAIN-SUFFIX"),
            ("domain_keyword", "DOMAIN-KEYWORD"),
            ("domain_regex", "DOMAIN-REGEX"),
        ] {
            for value in string_values(rule.get(field)) {
                rules.push(format!("{},{},{}", kind, value, target));
            }
        }

        for value in string_values(rule.get("ip_cidr")) {
            let kind = if value.contains(':') {
                "IP-CIDR6"
            } else {
                "IP-CIDR"
            };
            rules.push(format!("{},{},{},no-resolve", kind, value, target));
        }
        for value in string_values(rule.get("source_ip_cidr")) {
            let kind = if value.contains(':') {
                "SRC-IP-CIDR6"
            } else {
                "SRC-IP-CIDR"
            };
            rules.push(format!("{},{},{},no-resolve", kind, value, target));
        }
        for value in port_values(rule.get("port")) {
            rules.push(format!("DST-PORT,{},{}", value, target));
        }
        for value in port_values(rule.get("source_port")) {
            rules.push(format!("SRC-PORT,{},{}", value, target));
        }
    }

    if rules.is_empty() {
        rules.extend(PRIVATE_IP_CIDRS.iter().map(|cidr| {
            let kind = if cidr.contains(':') {
                "IP-CIDR6"
            } else {
                "IP-CIDR"
            };
            format!("{},{},DIRECT,no-resolve", kind, cidr)
        }));
    }

    let final_target = route
        .and_then(|route| route.get("final"))
        .and_then(Value::as_str)
        .and_then(|tag| map_target(tag, valid_targets))
        .or_else(|| map_target(normalize_default_outbound(app_config), valid_targets))
        .unwrap_or_else(|| "DIRECT".to_string());
    rules.push(format!("MATCH,{}", final_target));
    rules
}

fn map_target(tag: &str, valid_targets: &HashSet<String>) -> Option<String> {
    match tag {
        "direct" => Some("DIRECT".to_string()),
        "block" => Some("REJECT".to_string()),
        "" => None,
        other if valid_targets.contains(other) => Some(other.to_string()),
        _ => None,
    }
}

fn rule_set_tags(value: &Value) -> Vec<String> {
    match value {
        Value::String(tag) => vec![tag.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn rule_set_rule_line(tag: &str, target: &str) -> Option<String> {
    if tag == RS_GEOSITE_CN {
        return Some(format!("GEOSITE,cn,{}", target));
    }
    if tag == RS_GEOSITE_GEOLOCATION_NOT_CN {
        return Some(format!("GEOSITE,geolocation-!cn,{}", target));
    }
    if tag == RS_GEOSITE_PRIVATE {
        return Some(format!("GEOSITE,private,{}", target));
    }
    if tag == RS_GEOIP_CN {
        return Some(format!("GEOIP,CN,{}", target));
    }
    if tag == RS_GEOSITE_ADS {
        return Some(format!("GEOSITE,category-ads-all,{}", target));
    }
    if let Some(name) = tag.strip_prefix("geosite-") {
        return Some(format!("GEOSITE,{},{}", name, target));
    }
    if let Some(name) = tag.strip_prefix("geoip-") {
        return Some(format!("GEOIP,{},{}", name.to_ascii_uppercase(), target));
    }
    None
}

fn string_values(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(text)) => vec![text.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn port_values(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Number(number)) => vec![number.to_string()],
        Some(Value::String(text)) => vec![text.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}
