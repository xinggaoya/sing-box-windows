//! 运行时路由规则读取（读活动配置文件，解析 `route.rules`）
//!
//! ## 为什么不用 gRPC
//!
//! sing-box 1.14.4 的官方 gRPC API **没有** `GetRules` 方法，
//! 因此任何走 gRPC 去问内核要路由规则的路径，在当前内核版本上都是恒空的。
//! 与其让前端对着一个恒为空的结果渲染「暂无规则」（把「内核不支持」误报成「用户没配规则」），
//! 不如改读**活动配置文件**——那才是真正生效的规则来源：内核加载的就是这份文件。
//!
//! ## 为什么失败必须以 Err 表达
//!
//! 早期实现把 gRPC 的错误静默吞掉、返回空数组，于是「内核版本不支持」「配置文件读不到」
//! 「用的是订阅原始配置」三种完全不同的情况在 UI 上都长成同一个「暂无规则」，
//! 用户无从判断该升级内核还是该检查配置。
//! 所以本模块的读取链路**任何一步失败都返回 `Err`**，把原因原样带给前端展示。
//!
//! ## 数据来源
//!
//! - 活动配置文件路径：`app_config.active_config_path`（`storage::state_model::AppConfig`）
//! - 读取方式参考 `custom_rule_crud::inject_into_active_config_inner`（同一份活动配置）

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use tauri::AppHandle;
use ts_rs::TS;

/// sing-box 1.14 `route.rules` 的**全部匹配字段**（取自上游 `option/rule.go::RawDefaultRule`）。
///
/// 顺序与上游字段声明顺序保持一致：前端折叠展开时按序渲染，读起来和 sing-box 文档一致。
///
/// 为什么要显式列全而不是「遍历 JSON 的所有 key」：
/// sing-box 的规则里既有匹配字段（`domain` / `rule_set` / …）也有动作字段
/// （`action` / `outbound` / `strategy` / `sniffer` / …），
/// 泛泛遍历会把动作字段混进「匹配条件」里，前端就没法把两者分开显示；
/// 白名单还能天然忽略未知字段，兼容未来 sing-box 新增的匹配字段而不至于解析崩掉。
const MATCH_FIELDS: &[&str] = &[
    "inbound",
    "ip_version",
    "network",
    "auth_user",
    "protocol",
    "client",
    "domain",
    "domain_suffix",
    "domain_keyword",
    "domain_regex",
    "geosite",
    "source_geoip",
    "geoip",
    "source_ip_cidr",
    "source_ip_is_private",
    "ip_cidr",
    "ip_is_private",
    "source_port",
    "source_port_range",
    "port",
    "port_range",
    "process_name",
    "process_path",
    "process_path_regex",
    "package_name",
    "package_name_regex",
    "user",
    "user_id",
    "clash_mode",
    "network_type",
    "network_is_expensive",
    "network_is_constrained",
    "wifi_ssid",
    "wifi_bssid",
    "interface_address",
    "network_interface_address",
    "default_interface_address",
    "source_mac_address",
    "source_hostname",
    "preferred_by",
    "rule_set",
    "rule_set_ip_cidr_match_source",
    "invert",
];

/// 一条路由规则的匹配条件
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../src/types/generated/RouteMatcher.ts")]
pub struct RouteMatcher {
    /// 匹配字段名（sing-box route rule 的字段名，如 domain / rule_set / ip_cidr）
    pub kind: String,
    /// 匹配值（单值字段也有 1 个元素）
    pub values: Vec<String>,
}

/// 一条路由规则（来自活动配置文件的 route.rules）
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../src/types/generated/RouteRule.ts")]
pub struct RouteRule {
    /// 规则序号（sing-box 顺序匹配，序号即优先级）
    pub index: usize,
    /// 动作：route / reject / sniff / hijack-dns / resolve / ...（缺省视为 route）
    pub action: String,
    /// 出站 tag（action=route 且有 outbound 时有值）
    pub outbound: String,
    /// 匹配条件列表
    pub matchers: Vec<RouteMatcher>,
    /// 原始 JSON 字符串（前端 tooltip 展开用）
    pub raw: String,
}

/// 路由规则列表
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../src/types/generated/RouteRuleList.ts")]
pub struct RouteRuleList {
    pub rules: Vec<RouteRule>,
}

/// 把 sing-box route.rules 的原始 JSON 数组解析成结构化规则列表。
///
/// 输入不是数组时返回空列表（而不是 panic）——调用方拿到的配置文件可能来自
/// 外部导入、结构无法保证，这里保持「宽容解析、绝不崩溃」。
pub fn parse_route_rules(rules_json: &Value) -> RouteRuleList {
    let Some(items) = rules_json.as_array() else {
        return RouteRuleList::default();
    };

    let mut rules = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        // 非对象条目不是合法规则，直接跳过；index 仍用原数组下标，
        // 保证「序号 = 在 sing-box 规则数组中的位置 = 优先级」这一语义不被压缩。
        let Some(obj) = item.as_object() else {
            continue;
        };

        // action 缺省时按 sing-box 语义补 "route"：上游 1.14 的默认动作就是 route，
        // 省略与显式写 "route" 行为完全一致。
        let action = obj
            .get("action")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("route")
            .to_string();
        let outbound = obj
            .get("outbound")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();

        rules.push(RouteRule {
            index,
            action,
            outbound,
            matchers: collect_matchers(item),
            // Value 的 Display 就是紧凑 JSON，与 serde_json::to_string 等价，
            // 且不会失败（Value 始终可序列化）。
            raw: item.to_string(),
        });
    }

    RouteRuleList { rules }
}

/// 按固定顺序收集一条规则里的全部匹配条件。
fn collect_matchers(rule: &Value) -> Vec<RouteMatcher> {
    let mut matchers = Vec::new();
    let Some(obj) = rule.as_object() else {
        return matchers;
    };

    for field in MATCH_FIELDS {
        let Some(value) = obj.get(*field) else {
            continue;
        };
        let values = matcher_values(value);
        if values.is_empty() {
            continue;
        }
        matchers.push(RouteMatcher {
            kind: (*field).to_string(),
            values,
        });
    }

    matchers
}

/// 把一个匹配字段的原始值转成字符串列表。
///
/// 统一规则：
/// - **bool 开关只在为 `true` 时收录**。`false` 在 sing-box 里表示「不做这项限制」，
///   展示出来只会污染 UI（每个规则都挂一串 `ip_is_private=false`），没有信息量。
/// - 字符串字段 → 单元素；数组字段 → 逐元素展开；
/// - 数字字段 → 十进制字符串（如 `port: 443` → `["443"]`）。
/// - map 字段（`interface_address` 等）形态复杂（网卡名 → 网段），整体序列化成
///   一个 JSON 字符串，保留 key/value 的对应关系。
fn matcher_values(value: &Value) -> Vec<String> {
    match value {
        Value::Bool(flag) => {
            if *flag {
                vec!["true".to_string()]
            } else {
                Vec::new()
            }
        }
        Value::String(s) => vec![s.clone()],
        Value::Number(n) => vec![n.to_string()],
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect(),
        Value::Object(_) => vec![value.to_string()],
        Value::Null => Vec::new(),
    }
}

/// 获取当前活动配置文件里的路由规则。
///
/// 数据源是**活动配置文件**（内核加载的就是这份文件），而不是 sing-box 官方 gRPC API
/// ——后者在 1.14.4 根本没有 `GetRules`。
///
/// 失败一律以 `Err` 返回，绝不伪装成空列表——
/// 「读不到规则」和「本来就没有规则」在 UI 上必须区分开。
#[tauri::command]
pub async fn get_route_rules(app_handle: AppHandle) -> Result<RouteRuleList, String> {
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("读取应用配置失败: {}", e))?;
    let active_kernel = kernel_contract::KernelKind::parse(&app_config.active_kernel);

    if active_kernel == kernel_contract::KernelKind::Mihomo {
        let compiled = crate::constants::paths::get_kernel_config_path_for(active_kernel);
        if !compiled.exists() {
            let _ = crate::shared::system::mihomo_runtime_config::prepare_mihomo_runtime_preview(
                &app_handle,
            )
            .await;
        }
        return get_mihomo_route_rules();
    }

    let config_path = match app_config.active_config_path.as_deref() {
        Some(path) if !path.trim().is_empty() => PathBuf::from(path),
        _ => return Err("未找到活动配置文件路径".to_string()),
    };
    if !config_path.exists() {
        return Err(format!("活动配置文件不存在: {}", config_path.display()));
    }

    let content =
        fs::read_to_string(&config_path).map_err(|e| format!("读取活动配置失败: {}", e))?;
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

fn get_mihomo_route_rules() -> Result<RouteRuleList, String> {
    let path =
        crate::constants::paths::get_kernel_config_path_for(kernel_contract::KernelKind::Mihomo);
    if !path.exists() {
        return Err(format!(
            "Mihomo 编译配置不存在（请先启动 Mihomo 内核）: {}",
            path.display()
        ));
    }
    let content = fs::read_to_string(&path).map_err(|e| format!("读取 Mihomo 配置失败: {}", e))?;
    let config = mihomo_core::parse_yaml(&content)?;
    Ok(parse_mihomo_route_rules(&config))
}

/// 把 Mihomo 的 `rules: ["DOMAIN-SUFFIX,example.com,DIRECT", ...]` 映射为前端规则模型。
pub fn parse_mihomo_route_rules(config: &Value) -> RouteRuleList {
    let Some(items) = config.get("rules").and_then(Value::as_array) else {
        return RouteRuleList::default();
    };
    let mut rules = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(line) = item.as_str() else {
            continue;
        };
        let parts: Vec<&str> = line.split(',').map(str::trim).collect();
        if parts.is_empty() {
            continue;
        }
        let rule_type = parts[0].to_ascii_uppercase();
        let (payload, target, options) = if rule_type == "MATCH" {
            ("", parts.get(1).copied().unwrap_or(""), &parts[2..])
        } else {
            (
                parts.get(1).copied().unwrap_or(""),
                parts.get(2).copied().unwrap_or(""),
                if parts.len() > 3 {
                    &parts[3..]
                } else {
                    &parts[0..0]
                },
            )
        };
        let action = if target.eq_ignore_ascii_case("REJECT") {
            "reject"
        } else {
            "route"
        };
        let outbound = match target {
            "DIRECT" | "direct" => "direct".to_string(),
            "REJECT" | "REJECT-DROP" => "block".to_string(),
            other if action == "reject" => other.to_string(),
            other => other.to_string(),
        };
        let (kind, values) = match rule_type.as_str() {
            "DOMAIN" => ("domain", vec![payload.to_string()]),
            "DOMAIN-SUFFIX" => ("domain_suffix", vec![payload.to_string()]),
            "DOMAIN-KEYWORD" => ("domain_keyword", vec![payload.to_string()]),
            "DOMAIN-REGEX" => ("domain_regex", vec![payload.to_string()]),
            "IP-CIDR" | "IP-CIDR6" => ("ip_cidr", vec![payload.to_string()]),
            "SRC-IP-CIDR" | "SRC-IP-CIDR6" => ("source_ip_cidr", vec![payload.to_string()]),
            "DST-PORT" => ("port", vec![payload.to_string()]),
            "SRC-PORT" => ("source_port", vec![payload.to_string()]),
            "GEOSITE" => ("rule_set", vec![format!("geosite-{}", payload)]),
            "GEOIP" => (
                "rule_set",
                vec![format!("geoip-{}", payload.to_ascii_lowercase())],
            ),
            "MATCH" => ("match", vec![target.to_string()]),
            other => (other, vec![payload.to_string()]),
        };
        let matcher = RouteMatcher {
            kind: kind.to_string(),
            values,
        };
        let raw = serde_json::json!({
            "type": rule_type,
            "payload": payload,
            "target": target,
            "options": options,
        })
        .to_string();
        rules.push(RouteRule {
            index,
            action: action.to_string(),
            outbound,
            matchers: vec![matcher],
            raw,
        });
    }
    RouteRuleList { rules }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_typical_route_rule() {
        let list = parse_route_rules(&json!([
            {"action": "route", "outbound": "direct", "rule_set": ["geosite-cn"]}
        ]));

        assert_eq!(list.rules.len(), 1);
        let rule = &list.rules[0];
        assert_eq!(rule.index, 0);
        assert_eq!(rule.action, "route");
        assert_eq!(rule.outbound, "direct");
        assert_eq!(rule.matchers.len(), 1);
        assert_eq!(rule.matchers[0].kind, "rule_set");
        assert_eq!(rule.matchers[0].values, vec!["geosite-cn".to_string()]);
    }

    #[test]
    fn missing_action_defaults_to_route() {
        let list = parse_route_rules(&json!([{"outbound": "direct"}]));

        assert_eq!(list.rules.len(), 1);
        assert_eq!(list.rules[0].action, "route");
        assert_eq!(list.rules[0].outbound, "direct");
    }

    #[test]
    fn bool_matcher_only_collected_when_true() {
        let list = parse_route_rules(&json!([
            {"action": "route", "outbound": "direct", "ip_is_private": false},
            {"action": "route", "outbound": "direct", "ip_is_private": true},
        ]));

        // false 表示「不做这项限制」，没有信息量，不进 matchers
        assert!(list.rules[0].matchers.is_empty());
        assert_eq!(list.rules[1].matchers.len(), 1);
        assert_eq!(list.rules[1].matchers[0].kind, "ip_is_private");
        assert_eq!(list.rules[1].matchers[0].values, vec!["true".to_string()]);
    }

    #[test]
    fn raw_is_valid_json() {
        let list = parse_route_rules(&json!([
            {"action": "route", "outbound": "direct", "ip_cidr": ["10.0.0.0/8", "127.0.0.0/8"]}
        ]));

        let raw = &list.rules[0].raw;
        assert!(!raw.is_empty());
        let parsed: Value = serde_json::from_str(raw).expect("raw 必须是合法 JSON");
        assert_eq!(parsed["action"], json!("route"));
        assert_eq!(parsed["ip_cidr"], json!(["10.0.0.0/8", "127.0.0.0/8"]));
    }

    #[test]
    fn non_array_input_returns_empty_list() {
        assert!(parse_route_rules(&json!({"not": "an array"}))
            .rules
            .is_empty());
        assert!(parse_route_rules(&json!("string")).rules.is_empty());
        assert!(parse_route_rules(&json!(null)).rules.is_empty());
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let list = parse_route_rules(&json!([
            {
                "action": "route",
                "outbound": "direct",
                "some_future_field": ["x"],
                "strategy": "prefer_ipv4"
            }
        ]));

        assert_eq!(list.rules.len(), 1);
        // strategy 是动作类字段，不属于匹配条件；some_future_field 是未知字段
        assert!(list.rules[0].matchers.is_empty());
    }

    #[test]
    fn collects_matchers_in_fixed_order() {
        let list = parse_route_rules(&json!([
            {
                "action": "route",
                "outbound": "direct",
                "rule_set": ["geosite-cn"],
                "domain": ["example.com"],
                "ip_cidr": ["10.0.0.0/8"]
            }
        ]));

        let kinds: Vec<&str> = list.rules[0]
            .matchers
            .iter()
            .map(|m| m.kind.as_str())
            .collect();
        // 顺序由 MATCH_FIELDS 决定（domain < ip_cidr < rule_set），与 JSON 里的书写顺序无关
        assert_eq!(kinds, vec!["domain", "ip_cidr", "rule_set"]);
    }

    #[test]
    fn scalar_and_map_matcher_values_are_stringified() {
        let list = parse_route_rules(&json!([
            {
                "action": "route",
                "outbound": "direct",
                "port": 443,
                "clash_mode": "global",
                "interface_address": {"eth0": "192.168.0.0/16"}
            }
        ]));

        let by_kind = |kind: &str| {
            list.rules[0]
                .matchers
                .iter()
                .find(|m| m.kind == kind)
                .cloned()
                .expect("应存在该匹配条件")
        };

        assert_eq!(by_kind("port").values, vec!["443".to_string()]);
        assert_eq!(by_kind("clash_mode").values, vec!["global".to_string()]);
        // map 字段整体序列化成 JSON 字符串，保留 key/value 对应关系
        assert_eq!(
            by_kind("interface_address").values,
            vec![json!({"eth0": "192.168.0.0/16"}).to_string()]
        );
    }

    #[test]
    fn parses_real_generated_rule_set() {
        // 与 `singbox::config_rules::build_route_rules` 产出的真实形态逐条对齐：
        // 注意 `rule_set` 在真实配置里是**单个字符串**（不是数组），
        // `ip_cidr` 才是数组 —— 解析器必须同时吃下这两种形态。
        let list = parse_route_rules(&json!([
            {"action": "sniff"},
            {"protocol": "dns", "action": "hijack-dns"},
            {"clash_mode": "global", "action": "route", "outbound": "手动切换"},
            {"rule_set": "geosite-category-ads-all", "action": "reject"},
            {"rule_set": "geosite-telegram", "action": "route", "outbound": "Telegram"},
            {
                "ip_cidr": ["10.0.0.0/8", "127.0.0.0/8"],
                "action": "route",
                "outbound": "direct"
            },
            {"action": "resolve", "strategy": "prefer_ipv4"}
        ]));

        assert_eq!(list.rules.len(), 7);

        // sniff：无匹配条件
        assert_eq!(list.rules[0].action, "sniff");
        assert!(list.rules[0].matchers.is_empty());

        // hijack-dns：protocol 是匹配字段
        assert_eq!(list.rules[1].action, "hijack-dns");
        assert_eq!(list.rules[1].matchers.len(), 1);
        assert_eq!(list.rules[1].matchers[0].kind, "protocol");
        assert_eq!(list.rules[1].matchers[0].values, vec!["dns".to_string()]);

        // clash_mode + outbound
        assert_eq!(list.rules[2].outbound, "手动切换");
        assert_eq!(list.rules[2].matchers[0].kind, "clash_mode");

        // reject + 单字符串 rule_set
        assert_eq!(list.rules[3].action, "reject");
        assert_eq!(list.rules[3].outbound, "");
        assert_eq!(list.rules[3].matchers[0].kind, "rule_set");
        assert_eq!(
            list.rules[3].matchers[0].values,
            vec!["geosite-category-ads-all".to_string()]
        );

        // 数组形式的 ip_cidr
        assert_eq!(list.rules[5].matchers[0].kind, "ip_cidr");
        assert_eq!(
            list.rules[5].matchers[0].values,
            vec!["10.0.0.0/8".to_string(), "127.0.0.0/8".to_string()]
        );

        // resolve：strategy 是动作类字段，不进 matchers
        assert_eq!(list.rules[6].action, "resolve");
        assert!(list.rules[6].matchers.is_empty());
    }

    #[test]
    fn index_follows_position_in_rules_array() {
        let list = parse_route_rules(&json!([
            {"action": "sniff"},
            {"action": "hijack-dns", "protocol": "dns"},
            {"action": "route", "clash_mode": "global", "outbound": "手动切换"}
        ]));

        assert_eq!(list.rules.len(), 3);
        assert_eq!(list.rules[0].index, 0);
        assert_eq!(list.rules[1].index, 1);
        assert_eq!(list.rules[2].index, 2);
        assert_eq!(list.rules[0].action, "sniff");
        assert_eq!(list.rules[1].action, "hijack-dns");
        assert_eq!(list.rules[2].outbound, "手动切换");
        assert_eq!(list.rules[2].matchers[0].kind, "clash_mode");
    }
}
