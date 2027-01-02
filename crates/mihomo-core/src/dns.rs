//! 顶层端点、DNS、TUN 与嗅探配置。

use serde_json::{json, Value};
use singbox_core::model::state_model::AppConfig;
use std::net::Ipv4Addr;

use crate::nodes::{array_strings, bool_of, string_of, u64_of};

pub fn resolve_endpoint(singbox: &Value, app_config: &AppConfig) -> Value {
    let inbounds = singbox
        .get("inbounds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let proxy_inbound = inbounds
        .iter()
        .find(|inbound| inbound.get("tag").and_then(Value::as_str) == Some("mixed-in"))
        .or_else(|| {
            inbounds.iter().find(|inbound| {
                matches!(
                    inbound.get("type").and_then(Value::as_str),
                    Some("mixed" | "http" | "socks")
                )
            })
        });
    let mixed_port = proxy_inbound
        .and_then(|inbound| u64_of(inbound.get("listen_port")))
        .unwrap_or(u64::from(app_config.proxy_port));
    let listen = proxy_inbound
        .and_then(|inbound| string_of(inbound.get("listen")))
        .unwrap_or_else(|| {
            if app_config.allow_lan_access {
                "0.0.0.0".to_string()
            } else {
                "127.0.0.1".to_string()
            }
        });
    let allow_lan = app_config.allow_lan_access || listen == "0.0.0.0" || listen == "::";

    let api_port = singbox
        .get("services")
        .and_then(Value::as_array)
        .and_then(|services| {
            services
                .iter()
                .find(|service| service.get("type").and_then(Value::as_str) == Some("api"))
        })
        .and_then(|service| u64_of(service.get("listen_port")))
        .unwrap_or(u64::from(app_config.api_port));

    let mode = match app_config.clash_mode.as_str() {
        "global" => "global",
        "direct" => "direct",
        _ => "rule",
    };

    json!({
        "mixed-port": mixed_port,
        "allow-lan": allow_lan,
        "bind-address": if allow_lan { "*" } else { "127.0.0.1" },
        "mode": mode,
        "log-level": "info",
        "ipv6": app_config.prefer_ipv6,
        "external-controller": format!("127.0.0.1:{}", api_port),
        "secret": "",
        "unified-delay": true,
        "tcp-concurrent": true,
        "find-process-mode": "strict",
        "geodata-mode": true,
        "geo-auto-update": true,
        "geox-url": {
            "geoip": "https://gh-proxy.com/https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.dat",
            "geosite": "https://gh-proxy.com/https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat",
            "mmdb": "https://gh-proxy.com/https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/country.mmdb",
            "asn": "https://gh-proxy.com/https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/GeoLite2-ASN.mmdb",
        },
        "profile": {
            "store-selected": true,
            "store-fake-ip": true,
        },
    })
}

pub fn build_dns(_singbox: &Value, app_config: &AppConfig, proxy_group: Option<&str>) -> Value {
    let cn_dns = clean_dns_server(&app_config.singbox_dns_cn);
    let proxy_dns = clean_dns_server(&app_config.singbox_dns_proxy);
    let resolver = clean_dns_server(&app_config.singbox_dns_resolver);
    let fallback = match proxy_group {
        Some(group) if !group.is_empty() => format!("{}#{}", proxy_dns, group),
        _ => proxy_dns.clone(),
    };
    let fake_ip = app_config.singbox_fake_dns_enabled;
    let mut dns = json!({
        "enable": true,
        "ipv6": app_config.prefer_ipv6,
        "enhanced-mode": if fake_ip { "fake-ip" } else { "redir-host" },
        "default-nameserver": [resolver.clone()],
        "nameserver": unique(vec![cn_dns.clone(), resolver.clone()]),
        // 代理节点域名必须直连解析，不能走 fallback（否则会陷入「解析节点域名要先连节点」的死循环）
        "proxy-server-nameserver": unique(vec![resolver.clone(), cn_dns.clone()]),
        "direct-nameserver": unique(vec![resolver.clone(), cn_dns.clone()]),
        "fallback": unique(vec![fallback]),
        "fallback-filter": {
            "geoip": true,
            "geoip-code": "CN",
            "ipcidr": ["240.0.0.0/4"],
        },
    });
    if fake_ip {
        dns["fake-ip-range"] = json!(normalize_fake_ip_range(
            &app_config.singbox_fake_dns_ipv4_range
        ));
        dns["fake-ip-filter"] = json!([
            "*.lan",
            "*.local",
            "*.localhost",
            "localhost.ptlogin2.qq.com",
            "+.msftconnecttest.com",
            "+.msftncsi.com",
        ]);
        dns["respect-rules"] = json!(true);
    }
    dns
}

pub fn build_tun(singbox: &Value, app_config: &AppConfig) -> Option<Value> {
    let tun = singbox
        .get("inbounds")
        .and_then(Value::as_array)
        .and_then(|inbounds| {
            inbounds
                .iter()
                .find(|inbound| inbound.get("type").and_then(Value::as_str) == Some("tun"))
        })?;

    let stack = match string_of(tun.get("stack")).as_deref() {
        Some("system") => "system",
        Some("gvisor") => "gvisor",
        _ => "mixed",
    };
    let dns_mode = singbox_core::config::common::normalize_dns_mode(&app_config.tun_dns_mode);
    let mut config = json!({
        "enable": true,
        "stack": stack,
        "auto-route": bool_of(tun.get("auto_route")).unwrap_or(app_config.tun_auto_route),
        "auto-detect-interface": true,
        "strict-route": bool_of(tun.get("strict_route")).unwrap_or(app_config.tun_strict_route),
        "mtu": u64_of(tun.get("mtu")).unwrap_or(u64::from(app_config.tun_mtu)),
        "dns-mode": dns_mode,
        "dns-hijack": if dns_mode == "hijack" {
            json!(["any:53", "tcp://any:53"])
        } else {
            json!([])
        },
    });

    let exclude = array_strings(tun.get("route_exclude_address"));
    if !exclude.is_empty() {
        config["route-exclude-address"] = json!(exclude);
    }
    let include_macs = array_strings(tun.get("include_mac_address"));
    if !include_macs.is_empty() {
        config["include-mac-address"] = json!(include_macs);
    }
    let exclude_macs = array_strings(tun.get("exclude_mac_address"));
    if !exclude_macs.is_empty() {
        config["exclude-mac-address"] = json!(exclude_macs);
    }
    Some(config)
}

pub fn build_sniffer() -> Value {
    json!({
        "enable": true,
        "force-dns-mapping": true,
        "parse-pure-ip": true,
        "override-destination": true,
        "sniff": {
            "HTTP": { "ports": [80, "8080-8880"], "override-destination": true },
            "TLS": { "ports": [443, 8443] },
            "QUIC": { "ports": [443, 8443] }
        }
    })
}

fn clean_dns_server(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("dhcp://") {
        let _ = rest;
        return "system".to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("tcp://") {
        return format!("tcp://{}", rest);
    }
    trimmed.to_string()
}

fn unique(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if !item.is_empty() && !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// Mihomo 的 fake-ip-range 要求是带主机位的 CIDR（如 198.18.0.1/15），
/// sing-box 侧存的是网络地址（198.18.0.0/15）。这里把网络地址 +1 作为网关地址。
fn normalize_fake_ip_range(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some((addr_part, prefix)) = trimmed.split_once('/') else {
        return "198.18.0.1/15".to_string();
    };
    let prefix = prefix.trim();
    let Ok(addr) = addr_part.trim().parse::<Ipv4Addr>() else {
        return "198.18.0.1/15".to_string();
    };
    let octets = addr.octets();
    let host = if octets[3] == 0 {
        Ipv4Addr::new(octets[0], octets[1], octets[2], 1)
    } else {
        addr
    };
    if prefix.is_empty() {
        format!("{}/15", host)
    } else {
        format!("{}/{}", host, prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_ip_range_moves_network_address_to_gateway() {
        assert_eq!(normalize_fake_ip_range("198.18.0.0/15"), "198.18.0.1/15");
        assert_eq!(normalize_fake_ip_range("198.18.0.1/15"), "198.18.0.1/15");
        assert_eq!(normalize_fake_ip_range("bad"), "198.18.0.1/15");
    }
}
