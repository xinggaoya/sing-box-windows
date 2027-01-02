//! Mihomo 原生配置（Clash YAML）处理。
//!
//! 与 [`crate::compile_config`]（sing-box JSON → YAML 的旧路径）不同：
//! - 订阅本身是 Clash/Mihomo YAML 时，直接保存并运行原生 `proxies` / `proxy-groups` /
//!   `rules` / `rule-providers`，不做协议字段转换；
//! - 启动前只在副本上叠加应用运行时设置（端口、TUN、模式、日志级别、缺省 DNS、
//!   自定义规则），订阅原生文件保持不变。

use crate::dns::{build_dns, build_sniffer};
use serde_json::{json, Map, Value};
use singbox_core::config::common::{
    normalize_default_outbound, normalize_dns_mode, PRIVATE_IP_CIDRS, TAG_AUTO, TAG_GOOGLE,
    TAG_MANUAL, TAG_NETFLIX, TAG_OPENAI, TAG_TELEGRAM, TAG_YOUTUBE,
};
use singbox_core::model::custom_rule::{CustomRule, CustomRuleAction, CustomRuleMatchType};
use singbox_core::model::state_model::AppConfig;
use singbox_core::tun_profile::TunProxyOptions;
use std::collections::HashSet;

/// 运行时叠加项（以本次启动解析出的状态为准）。
#[derive(Debug, Clone)]
pub struct NativeRuntimeOptions<'a> {
    pub proxy_port: u16,
    pub api_port: u16,
    pub allow_lan: bool,
    pub prefer_ipv6: bool,
    pub clash_mode: &'a str,
    pub tun_enabled: bool,
    pub tun: &'a TunProxyOptions,
}

impl<'a> NativeRuntimeOptions<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        proxy_port: u16,
        api_port: u16,
        allow_lan: bool,
        prefer_ipv6: bool,
        clash_mode: &'a str,
        tun_enabled: bool,
        tun: &'a TunProxyOptions,
    ) -> Self {
        Self {
            proxy_port,
            api_port,
            allow_lan,
            prefer_ipv6,
            clash_mode,
            tun_enabled,
            tun,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PreparedNativeConfig {
    pub config: Value,
    pub yaml: String,
    pub warnings: Vec<String>,
    pub rule_count: usize,
    pub injected_custom_rules: usize,
    pub generated_groups: bool,
    pub generated_rules: bool,
}

const GEOX_URL: &str =
    "https://gh-proxy.com/https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/";

/// 判断文本是否是可直接交给 Mihomo 运行的原生 Clash 配置。
pub fn is_native_subscription_yaml(content: &str) -> bool {
    let trimmed = content.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(value) = parse_yaml_object(trimmed) else {
        return false;
    };
    let has_proxies = value
        .get("proxies")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    let has_groups = value
        .get("proxy-groups")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    has_proxies || has_groups
}

fn parse_yaml_object(content: &str) -> Result<Map<String, Value>, String> {
    let yaml_value: serde_yaml::Value =
        serde_yaml::from_str(content).map_err(|e| format!("解析 YAML 失败: {}", e))?;
    let value = serde_json::to_value(yaml_value).map_err(|e| format!("转换 YAML 失败: {}", e))?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| "YAML 顶层不是对象".to_string())
}

/// 从原生 YAML 生成运行时配置（叠加应用设置与自定义规则，不修改订阅源文件）。
pub fn prepare_native_runtime_config(
    source_yaml: &str,
    app_config: &AppConfig,
    runtime: &NativeRuntimeOptions<'_>,
    custom_rules: &[CustomRule],
) -> Result<PreparedNativeConfig, String> {
    let mut root = parse_yaml_object(source_yaml)?;
    let mut warnings = Vec::new();

    let (generated_groups, mut group_names) = ensure_proxy_groups(&mut root, app_config);
    let default_target = pick_default_target(&group_names, app_config);
    let (generated_rules, rule_count) = ensure_rules(
        &mut root,
        app_config,
        &default_target,
        &group_names,
        &mut warnings,
    );
    apply_app_overlay(&mut root, app_config, &mut group_names);

    let injected_custom_rules = inject_custom_rules(
        &mut root,
        custom_rules,
        &default_target,
        &group_names,
        &warnings.len(),
    );

    apply_endpoint_overrides(
        &mut root,
        app_config,
        runtime,
        &default_target,
        &group_names,
    );

    let config = Value::Object(root);
    let yaml = crate::to_yaml(&config)?;
    let final_rule_count = config
        .get("rules")
        .and_then(Value::as_array)
        .map(|items| items.len())
        .unwrap_or(rule_count);
    Ok(PreparedNativeConfig {
        config,
        yaml,
        warnings,
        rule_count: final_rule_count,
        injected_custom_rules,
        generated_groups,
        generated_rules,
    })
}

fn ensure_proxy_groups(
    root: &mut Map<String, Value>,
    app_config: &AppConfig,
) -> (bool, HashSet<String>) {
    let existing = root
        .get("proxy-groups")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !existing.is_empty() {
        let names = existing
            .iter()
            .filter_map(|group| group.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        return (false, names);
    }

    let proxies: Vec<String> = root
        .get("proxies")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|proxy| proxy.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut auto_members: Vec<String> = proxies.clone();
    if auto_members.is_empty() {
        auto_members.push("DIRECT".to_string());
    }
    let mut manual_members = vec![TAG_AUTO.to_string()];
    manual_members.extend(proxies.clone());
    manual_members.push("DIRECT".to_string());

    let mut groups = vec![
        json!({
            "name": TAG_AUTO,
            "type": "url-test",
            "url": app_config.singbox_urltest_url,
            "interval": 180,
            "tolerance": 50,
            "proxies": auto_members,
        }),
        json!({
            "name": TAG_MANUAL,
            "type": "select",
            "proxies": manual_members,
        }),
    ];
    if app_config.singbox_enable_app_groups {
        for name in [
            TAG_TELEGRAM,
            TAG_YOUTUBE,
            TAG_NETFLIX,
            TAG_OPENAI,
            TAG_GOOGLE,
        ] {
            let mut members = vec![TAG_MANUAL.to_string(), TAG_AUTO.to_string()];
            members.extend(proxies.clone());
            groups.push(json!({
                "name": name,
                "type": "select",
                "proxies": members,
            }));
        }
    }

    let names = groups
        .iter()
        .filter_map(|group| group.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    root.insert("proxy-groups".to_string(), Value::Array(groups));
    (true, names)
}

fn pick_default_target(group_names: &HashSet<String>, app_config: &AppConfig) -> String {
    let configured = normalize_default_outbound(app_config);
    if group_names.contains(configured) {
        return configured.to_string();
    }
    if group_names.contains(TAG_MANUAL) {
        return TAG_MANUAL.to_string();
    }
    let mut names: Vec<&String> = group_names.iter().collect();
    names.sort();
    names
        .first()
        .map(|name| (*name).clone())
        .unwrap_or_else(|| "DIRECT".to_string())
}

fn ensure_rules(
    root: &mut Map<String, Value>,
    app_config: &AppConfig,
    default_target: &str,
    group_names: &HashSet<String>,
    warnings: &mut Vec<String>,
) -> (bool, usize) {
    let existing = root
        .get("rules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !existing.is_empty() {
        let mut rules = existing;
        if !has_match_rule(&rules) {
            rules.push(Value::String(format!("MATCH,{}", default_target)));
        }
        let count = rules.len();
        root.insert("rules".to_string(), Value::Array(rules));
        return (false, count);
    }

    let _ = warnings;
    let mut rules: Vec<String> = Vec::new();
    if app_config.singbox_block_ads {
        rules.push("GEOSITE,category-ads-all,REJECT".to_string());
    }
    if app_config.singbox_enable_app_groups {
        for (group, geosite) in [
            (TAG_TELEGRAM, "telegram"),
            (TAG_YOUTUBE, "youtube"),
            (TAG_NETFLIX, "netflix"),
            (TAG_OPENAI, "openai"),
            (TAG_GOOGLE, "google"),
        ] {
            if group_names.contains(group) {
                rules.push(format!("GEOSITE,{},{}", geosite, group));
            }
        }
    }
    rules.push("GEOSITE,private,DIRECT".to_string());
    for cidr in PRIVATE_IP_CIDRS {
        let kind = if cidr.contains(':') {
            "IP-CIDR6"
        } else {
            "IP-CIDR"
        };
        rules.push(format!("{},{},DIRECT,no-resolve", kind, cidr));
    }
    rules.push("GEOSITE,cn,DIRECT".to_string());
    rules.push(format!("GEOSITE,geolocation-!cn,{}", default_target));
    rules.push("GEOIP,CN,DIRECT".to_string());
    rules.push(format!("MATCH,{}", default_target));

    let count = rules.len();
    root.insert(
        "rules".to_string(),
        Value::Array(rules.into_iter().map(Value::String).collect()),
    );
    (true, count)
}

/// 应用层设置在原生订阅上的叠加。
///
/// 原生订阅的 `proxies` / `proxy-groups` / `rules` 保持不变，但以下两项属于
/// 用户在应用里显式打开的开关，应当继续生效：
/// - 广告拦截：在规则最前面补 `GEOSITE,category-ads-all,REJECT`；
/// - 应用分组：补 Telegram / YouTube / Netflix / OpenAI / Google 选择组，
///   并在订阅规则前插入对应 `GEOSITE` 规则。
///
/// 已存在的同名分组/规则不重复添加；分组不存在时成员取订阅现有分组 + DIRECT。
const APP_GROUP_TAGS: [&str; 5] = [
    TAG_TELEGRAM,
    TAG_YOUTUBE,
    TAG_NETFLIX,
    TAG_OPENAI,
    TAG_GOOGLE,
];

fn apply_app_overlay(
    root: &mut Map<String, Value>,
    app_config: &AppConfig,
    group_names: &mut HashSet<String>,
) {
    let Some(mut rules) = root.get("rules").and_then(Value::as_array).cloned() else {
        return;
    };

    let mut insert_at = 0usize;
    if app_config.singbox_block_ads
        && !rules
            .iter()
            .any(|rule| rule_matches(rule, "GEOSITE,category-ads-all,REJECT"))
    {
        rules.insert(
            0,
            Value::String("GEOSITE,category-ads-all,REJECT".to_string()),
        );
        insert_at = 1;
    }

    if app_config.singbox_enable_app_groups {
        let existing_groups = root
            .get("proxy-groups")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut members: Vec<String> = existing_groups
            .iter()
            .filter_map(|group| group.get("name").and_then(Value::as_str))
            .filter(|name| !APP_GROUP_TAGS.contains(name) && *name != "GLOBAL")
            .map(str::to_string)
            .collect();
        if members.is_empty() || !members.iter().any(|name| name == "DIRECT") {
            members.push("DIRECT".to_string());
        }

        let mut groups = existing_groups;
        for tag in APP_GROUP_TAGS {
            if !group_names.contains(tag) {
                groups.push(json!({
                    "name": tag,
                    "type": "select",
                    "proxies": members.clone(),
                }));
                group_names.insert(tag.to_string());
            }
        }
        root.insert("proxy-groups".to_string(), Value::Array(groups));

        let mut app_rules = Vec::new();
        for (tag, geosite) in [
            (TAG_TELEGRAM, "telegram"),
            (TAG_YOUTUBE, "youtube"),
            (TAG_NETFLIX, "netflix"),
            (TAG_OPENAI, "openai"),
            (TAG_GOOGLE, "google"),
        ] {
            if !group_names.contains(tag) {
                continue;
            }
            let line = format!("GEOSITE,{},{}", geosite, tag);
            if !rules.iter().any(|rule| rule_matches(rule, &line)) {
                app_rules.push(Value::String(line));
            }
        }
        for (offset, rule) in app_rules.into_iter().enumerate() {
            rules.insert(insert_at + offset, rule);
        }
    }

    root.insert("rules".to_string(), Value::Array(rules));
}

fn rule_matches(rule: &Value, expected: &str) -> bool {
    rule.as_str()
        .is_some_and(|line| line.trim().eq_ignore_ascii_case(expected))
}

fn has_match_rule(rules: &[Value]) -> bool {
    rules.iter().any(|rule| {
        rule.as_str()
            .is_some_and(|line| line.trim().to_ascii_uppercase().starts_with("MATCH,"))
    })
}

fn inject_custom_rules(
    root: &mut Map<String, Value>,
    custom_rules: &[CustomRule],
    default_target: &str,
    _group_names: &HashSet<String>,
    _warnings_len: &usize,
) -> usize {
    if custom_rules.is_empty() {
        return 0;
    }
    let mut rules: Vec<Value> = root
        .get("rules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let existing: HashSet<String> = rules
        .iter()
        .filter_map(|rule| rule.as_str().map(|line| line.trim().to_string()))
        .collect();
    let mut lines = Vec::new();
    let mut seen = existing;
    for rule in custom_rules {
        for line in custom_rule_to_clash_lines(rule, default_target) {
            if seen.insert(line.clone()) {
                lines.push(Value::String(line));
            }
        }
    }
    if lines.is_empty() {
        return 0;
    }
    let injected = lines.len();
    let insert_at = rules
        .iter()
        .position(|rule| {
            rule.as_str()
                .is_some_and(|line| line.trim().to_ascii_uppercase().starts_with("MATCH,"))
        })
        .unwrap_or(rules.len());
    rules.splice(insert_at..insert_at, lines);
    root.insert("rules".to_string(), Value::Array(rules));
    injected
}

fn custom_rule_to_clash_lines(rule: &CustomRule, default_target: &str) -> Vec<String> {
    if !rule.enabled {
        return Vec::new();
    }
    let values: Vec<&str> = rule
        .payload
        .split([',', '\n'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect();
    if values.is_empty() {
        return Vec::new();
    }
    let target = match rule.action {
        CustomRuleAction::Direct => "DIRECT".to_string(),
        CustomRuleAction::Block => "REJECT".to_string(),
        CustomRuleAction::Proxy => rule
            .outbound
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| match value {
                "direct" => "DIRECT".to_string(),
                "block" => "REJECT".to_string(),
                other => other.to_string(),
            })
            .unwrap_or_else(|| default_target.to_string()),
    };
    values
        .into_iter()
        .map(|value| match rule.match_type {
            CustomRuleMatchType::Domain => format!("DOMAIN,{},{}", value, target),
            CustomRuleMatchType::DomainSuffix => format!("DOMAIN-SUFFIX,{},{}", value, target),
            CustomRuleMatchType::DomainKeyword => format!("DOMAIN-KEYWORD,{},{}", value, target),
            CustomRuleMatchType::IpCidr => {
                let kind = if value.contains(':') {
                    "IP-CIDR6"
                } else {
                    "IP-CIDR"
                };
                format!("{},{},{},no-resolve", kind, value, target)
            }
        })
        .collect()
}

fn apply_endpoint_overrides(
    root: &mut Map<String, Value>,
    app_config: &AppConfig,
    runtime: &NativeRuntimeOptions<'_>,
    default_target: &str,
    group_names: &HashSet<String>,
) {
    root.insert("mixed-port".to_string(), json!(runtime.proxy_port));
    // 订阅自带的旧式入站端口（Clash 常见 `port` / `socks-port`）必须清掉：
    // 否则 Mihomo 会同时监听订阅端口与应用端口，既占用端口也让流量入口不唯一。
    for legacy_port in ["port", "socks-port", "redir-port", "tproxy-port"] {
        root.remove(legacy_port);
    }
    root.insert("allow-lan".to_string(), json!(runtime.allow_lan));
    root.insert(
        "bind-address".to_string(),
        json!(if runtime.allow_lan { "*" } else { "127.0.0.1" }),
    );
    root.insert(
        "mode".to_string(),
        json!(match runtime.clash_mode {
            "global" => "global",
            "direct" => "direct",
            _ => "rule",
        }),
    );
    root.insert("log-level".to_string(), json!("info"));
    root.insert("ipv6".to_string(), json!(runtime.prefer_ipv6));
    root.insert(
        "external-controller".to_string(),
        json!(format!("127.0.0.1:{}", runtime.api_port)),
    );
    root.insert("secret".to_string(), json!(""));
    root.entry("unified-delay".to_string())
        .or_insert(json!(true));
    root.entry("tcp-concurrent".to_string())
        .or_insert(json!(true));
    root.entry("find-process-mode".to_string())
        .or_insert(json!("strict"));

    let profile = root
        .entry("profile".to_string())
        .or_insert_with(|| json!({}));
    if let Some(profile) = profile.as_object_mut() {
        profile
            .entry("store-selected".to_string())
            .or_insert(json!(true));
        profile
            .entry("store-fake-ip".to_string())
            .or_insert(json!(true));
    }

    root.entry("geodata-mode".to_string())
        .or_insert(json!(true));
    root.entry("geo-auto-update".to_string())
        .or_insert(json!(true));
    root.entry("geox-url".to_string()).or_insert_with(|| {
        json!({
            "geoip": format!("{}geoip.dat", GEOX_URL),
            "geosite": format!("{}geosite.dat", GEOX_URL),
            "mmdb": format!("{}country.mmdb", GEOX_URL),
            "asn": format!("{}GeoLite2-ASN.mmdb", GEOX_URL),
        })
    });

    if !root.contains_key("sniffer") {
        root.insert("sniffer".to_string(), build_sniffer());
    }

    let needs_dns = match root.get("dns") {
        None => true,
        Some(Value::Null) => true,
        Some(dns) => !dns.is_object(),
    };
    let proxy_group = if group_names.contains(default_target) {
        Some(default_target)
    } else {
        None
    };
    if needs_dns {
        root.insert(
            "dns".to_string(),
            build_dns(&Value::Null, app_config, proxy_group),
        );
    } else if let Some(dns) = root.get_mut("dns").and_then(Value::as_object_mut) {
        // 订阅显式关闭 DNS 时尊重订阅；否则只补齐应用 DNS 缺省项，
        // 不覆盖订阅已有的 nameserver / fallback / fake-ip 等策略。
        if dns.get("enable").and_then(Value::as_bool) != Some(false) {
            let app_dns = build_dns(&Value::Null, app_config, proxy_group);
            if let Some(app_dns) = app_dns.as_object() {
                for (key, value) in app_dns {
                    dns.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }
    }

    if runtime.tun_enabled {
        root.insert("tun".to_string(), build_native_tun(runtime));
    } else {
        root.remove("tun");
    }
}

fn build_native_tun(runtime: &NativeRuntimeOptions<'_>) -> Value {
    let tun = runtime.tun;
    let stack = match tun.stack.as_str() {
        "system" => "system",
        "gvisor" => "gvisor",
        _ => "mixed",
    };
    let mut config = json!({
        "enable": true,
        "stack": stack,
        "auto-route": tun.auto_route,
        "auto-detect-interface": true,
        "strict-route": tun.strict_route,
        "mtu": tun.mtu,
    });

    // Mihomo 的顶层 tun 不接受 inet4-address（IPv4 地址由 dns.fake-ip-range 派生）；
    // inet6-address 则必须是数组，写成字符串会导致整份配置解析失败。
    if tun.enable_ipv6 {
        let ipv6 = tun.ipv6_address.trim();
        if !ipv6.is_empty() {
            config["inet6-address"] = json!([ipv6]);
        }
    }

    // 显式写 dns-mode（sing-box 的 hijack / native / disabled 与 Mihomo 同名），
    // 不依赖 Mihomo 空值时的旧默认行为；非 hijack 模式显式给空数组，覆盖 Mihomo
    // 默认的 0.0.0.0:53 劫持项。
    let dns_mode = normalize_dns_mode(&tun.dns_mode);
    config["dns-mode"] = json!(dns_mode);
    config["dns-hijack"] = if dns_mode == "hijack" {
        json!(["any:53", "tcp://any:53"])
    } else {
        json!([])
    };

    if let Some(excludes) = &tun.route_exclude_address {
        if !excludes.is_empty() {
            config["route-exclude-address"] = json!(excludes);
        }
    }
    if let Some(interface) = tun
        .interface_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        config["include-interface"] = json!([interface]);
    }
    config
}

/// 从 native 运行时 YAML 中读取当前 DNS 代理组等无需转换时用到的辅助判断。
pub fn source_has_proxies(config: &Value) -> bool {
    config
        .get("proxies")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn app_config() -> AppConfig {
        AppConfig::default()
    }

    fn runtime_options<'a>(
        app_config: &'a AppConfig,
        tun: &'a TunProxyOptions,
    ) -> NativeRuntimeOptions<'a> {
        NativeRuntimeOptions::new(
            app_config.proxy_port,
            app_config.api_port,
            app_config.allow_lan_access,
            app_config.prefer_ipv6,
            app_config.clash_mode.as_str(),
            false,
            tun,
        )
    }

    fn custom_rule(
        match_type: CustomRuleMatchType,
        action: CustomRuleAction,
        payload: &str,
    ) -> CustomRule {
        let now = Utc::now();
        CustomRule {
            id: "test".to_string(),
            enabled: true,
            match_type,
            payload: payload.to_string(),
            action,
            outbound: None,
            note: None,
            created_at: now,
            updated_at: now,
        }
    }

    const NATIVE_SOURCE: &str = r#"
mixed-port: 7890
allow-lan: true
mode: global
proxies:
  - name: 香港 01
    type: trojan
    server: hk.example.com
    port: 443
    password: secret
  - name: 日本 01
    type: vless
    server: jp.example.com
    port: 443
    uuid: 11111111-1111-1111-1111-111111111111
proxy-groups:
  - name: 我的代理
    type: select
    proxies: [香港 01, 日本 01, DIRECT]
rules:
  - DOMAIN-SUFFIX,example.org,我的代理
  - MATCH,DIRECT
"#;

    #[test]
    fn detects_native_clash_yaml() {
        assert!(is_native_subscription_yaml(NATIVE_SOURCE));
        assert!(!is_native_subscription_yaml(
            r#"{"outbounds":[{"type":"direct","tag":"direct"}]}"#
        ));
        assert!(!is_native_subscription_yaml("vmess://abc"));
    }

    #[test]
    fn preserves_native_nodes_groups_and_rules_while_applying_runtime() {
        let cfg = app_config();
        let tun = TunProxyOptions::default();
        let rules = vec![
            custom_rule(
                CustomRuleMatchType::DomainSuffix,
                CustomRuleAction::Direct,
                "internal.example.com",
            ),
            custom_rule(
                CustomRuleMatchType::IpCidr,
                CustomRuleAction::Block,
                "10.0.0.0/8",
            ),
        ];
        let prepared = prepare_native_runtime_config(
            NATIVE_SOURCE,
            &cfg,
            &runtime_options(&cfg, &tun),
            &rules,
        )
        .expect("native prepare failed");

        assert!(!prepared.generated_groups);
        assert!(!prepared.generated_rules);
        assert_eq!(prepared.config["mixed-port"], 12080);
        assert_eq!(prepared.config["external-controller"], "127.0.0.1:12081");
        assert_eq!(prepared.config["mode"], "rule");
        assert_eq!(prepared.config["secret"], "");
        assert_eq!(prepared.config["proxies"][0]["name"], "香港 01");
        assert_eq!(prepared.config["proxy-groups"][0]["name"], "我的代理");
        let rules_out = prepared.config["rules"].as_array().unwrap();
        let lines: Vec<&str> = rules_out.iter().filter_map(|rule| rule.as_str()).collect();
        // 应用设置叠加在订阅规则之前：广告拦截 + 应用分组 GEOSITE。
        assert_eq!(lines[0], "GEOSITE,category-ads-all,REJECT");
        assert!(lines.contains(&"GEOSITE,telegram,Telegram"));
        // 订阅原生规则保持不变。
        assert!(lines.contains(&"DOMAIN-SUFFIX,example.org,我的代理"));
        assert!(lines.contains(&"DOMAIN-SUFFIX,internal.example.com,DIRECT"));
        assert!(lines.contains(&"IP-CIDR,10.0.0.0/8,REJECT,no-resolve"));
        assert_eq!(lines.last().copied(), Some("MATCH,DIRECT"));
        assert_eq!(prepared.injected_custom_rules, 2);
        assert!(prepared.config.get("dns").is_some());
        assert!(prepared.config.get("tun").is_none());
    }

    #[test]
    fn removes_legacy_inbound_ports_from_native_subscription() {
        let cfg = app_config();
        let tun = TunProxyOptions::default();
        let source = r#"
port: 7891
socks-port: 7892
redir-port: 7893
tproxy-port: 7894
mixed-port: 7890
proxies:
  - name: 节点 A
    type: trojan
    server: a.example.com
    port: 443
    password: secret
proxy-groups:
  - name: 我的代理
    type: select
    proxies: [节点 A]
rules:
  - MATCH,我的代理
"#;
        let prepared =
            prepare_native_runtime_config(source, &cfg, &runtime_options(&cfg, &tun), &[])
                .expect("native prepare failed");
        assert_eq!(prepared.config["mixed-port"], 12080);
        for key in ["port", "socks-port", "redir-port", "tproxy-port"] {
            assert!(
                prepared.config.get(key).is_none(),
                "{} should be removed",
                key
            );
        }
    }

    #[test]
    fn applies_app_settings_to_native_subscription() {
        let cfg = app_config();
        let tun = TunProxyOptions::default();
        let source = r#"
proxies:
  - name: 节点 A
    type: trojan
    server: a.example.com
    port: 443
    password: secret
proxy-groups:
  - name: 我的代理
    type: select
    proxies: [节点 A, DIRECT]
rules:
  - MATCH,DIRECT
"#;
        let prepared =
            prepare_native_runtime_config(source, &cfg, &runtime_options(&cfg, &tun), &[])
                .expect("native prepare failed");

        let groups = prepared.config["proxy-groups"].as_array().unwrap();
        for tag in ["Telegram", "YouTube", "Netflix", "OpenAI", "Google"] {
            let group = groups
                .iter()
                .find(|group| group["name"] == tag)
                .unwrap_or_else(|| panic!("missing app group {}", tag));
            let members = group["proxies"].as_array().unwrap();
            assert!(members.iter().any(|member| member == "我的代理"));
            assert!(members.iter().any(|member| member == "DIRECT"));
        }

        let rules = prepared.config["rules"].as_array().unwrap();
        let lines: Vec<&str> = rules.iter().filter_map(|rule| rule.as_str()).collect();
        assert_eq!(lines[0], "GEOSITE,category-ads-all,REJECT");
        assert!(lines.contains(&"GEOSITE,telegram,Telegram"));
        assert!(lines.contains(&"GEOSITE,youtube,YouTube"));
        assert_eq!(lines.last().copied(), Some("MATCH,DIRECT"));
    }

    #[test]
    fn merges_app_dns_into_native_dns_without_overriding() {
        let cfg = app_config();
        let tun = TunProxyOptions::default();
        let source = r#"
proxies:
  - name: 节点 A
    type: trojan
    server: a.example.com
    port: 443
    password: secret
proxy-groups:
  - name: 我的代理
    type: select
    proxies: [节点 A, DIRECT]
rules:
  - MATCH,DIRECT
dns:
  enable: true
  nameserver: [1.1.1.1]
"#;
        let prepared =
            prepare_native_runtime_config(source, &cfg, &runtime_options(&cfg, &tun), &[])
                .expect("native prepare failed");
        let dns = prepared.config["dns"].as_object().unwrap();
        assert_eq!(dns.get("nameserver"), Some(&json!(["1.1.1.1"])));
        assert!(dns.contains_key("default-nameserver"));
        assert!(dns.contains_key("proxy-server-nameserver"));
        assert!(dns.contains_key("direct-nameserver"));
    }

    #[test]
    fn keeps_native_dns_disabled() {
        let cfg = app_config();
        let tun = TunProxyOptions::default();
        let source = r#"
proxies:
  - name: 节点 A
    type: trojan
    server: a.example.com
    port: 443
    password: secret
proxy-groups:
  - name: 我的代理
    type: select
    proxies: [节点 A, DIRECT]
rules:
  - MATCH,DIRECT
dns:
  enable: false
"#;
        let prepared =
            prepare_native_runtime_config(source, &cfg, &runtime_options(&cfg, &tun), &[])
                .expect("native prepare failed");
        let dns = prepared.config["dns"].as_object().unwrap();
        assert_eq!(dns.get("enable"), Some(&json!(false)));
        assert!(!dns.contains_key("default-nameserver"));
    }

    #[test]
    fn maps_tun_addresses_and_dns_mode() {
        let cfg = app_config();
        let source = r#"
proxies:
  - name: 节点 A
    type: trojan
    server: a.example.com
    port: 443
    password: secret
proxy-groups:
  - name: 我的代理
    type: select
    proxies: [节点 A, DIRECT]
rules:
  - MATCH,DIRECT
"#;
        let tun = TunProxyOptions {
            ipv4_address: "10.10.0.1/30".to_string(),
            ipv6_address: "fd00::1/126".to_string(),
            enable_ipv6: true,
            dns_mode: "hijack".to_string(),
            route_exclude_address: Some(vec!["10.0.0.0/8".to_string()]),
            ..TunProxyOptions::default()
        };
        let runtime = NativeRuntimeOptions::new(
            cfg.proxy_port,
            cfg.api_port,
            cfg.allow_lan_access,
            cfg.prefer_ipv6,
            cfg.clash_mode.as_str(),
            true,
            &tun,
        );
        let prepared = prepare_native_runtime_config(source, &cfg, &runtime, &[])
            .expect("native prepare failed");
        let tun_out = &prepared.config["tun"];
        assert!(tun_out.get("inet4-address").is_none());
        assert_eq!(tun_out["inet6-address"], json!(["fd00::1/126"]));
        assert_eq!(tun_out["dns-mode"], json!("hijack"));
        assert_eq!(tun_out["dns-hijack"], json!(["any:53", "tcp://any:53"]));
        assert_eq!(tun_out["route-exclude-address"], json!(["10.0.0.0/8"]));

        let tun = TunProxyOptions {
            ipv4_address: "10.10.0.1/30".to_string(),
            ipv6_address: "fd00::1/126".to_string(),
            enable_ipv6: true,
            dns_mode: "disabled".to_string(),
            ..TunProxyOptions::default()
        };
        let runtime = NativeRuntimeOptions::new(
            cfg.proxy_port,
            cfg.api_port,
            cfg.allow_lan_access,
            cfg.prefer_ipv6,
            cfg.clash_mode.as_str(),
            true,
            &tun,
        );
        let prepared = prepare_native_runtime_config(source, &cfg, &runtime, &[])
            .expect("native prepare failed");
        let tun_out = &prepared.config["tun"];
        assert_eq!(tun_out["dns-mode"], json!("disabled"));
        assert_eq!(tun_out["dns-hijack"], json!([]));

        let tun = TunProxyOptions {
            dns_mode: "native".to_string(),
            ..TunProxyOptions::default()
        };
        let runtime = NativeRuntimeOptions::new(
            cfg.proxy_port,
            cfg.api_port,
            cfg.allow_lan_access,
            cfg.prefer_ipv6,
            cfg.clash_mode.as_str(),
            true,
            &tun,
        );
        let prepared = prepare_native_runtime_config(source, &cfg, &runtime, &[])
            .expect("native prepare failed");
        let tun_out = &prepared.config["tun"];
        assert_eq!(tun_out["dns-mode"], json!("native"));
        assert_eq!(tun_out["dns-hijack"], json!([]));
    }

    #[test]
    fn fills_default_groups_and_rules_when_native_source_lacks_them() {
        let cfg = app_config();
        let tun = TunProxyOptions::default();
        let source = r#"
proxies:
  - name: 节点 A
    type: trojan
    server: a.example.com
    port: 443
    password: secret
"#;
        let prepared =
            prepare_native_runtime_config(source, &cfg, &runtime_options(&cfg, &tun), &[])
                .expect("native prepare failed");
        assert!(prepared.generated_groups);
        assert!(prepared.generated_rules);
        let groups = prepared.config["proxy-groups"].as_array().unwrap();
        assert!(groups.iter().any(|g| g["name"] == "自动选择"));
        assert!(groups.iter().any(|g| g["name"] == "手动切换"));
        let rules = prepared.config["rules"].as_array().unwrap();
        assert!(rules.iter().any(|r| r == "GEOSITE,cn,DIRECT"));
        assert!(rules
            .last()
            .and_then(Value::as_str)
            .is_some_and(|line| line == "MATCH,手动切换"));
    }
}
