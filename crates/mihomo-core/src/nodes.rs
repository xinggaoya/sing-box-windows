//! sing-box outbound → Mihomo proxy 的协议字段映射。

use serde_json::{json, Map, Value};

pub(crate) fn string_of(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

pub(crate) fn u64_of(value: Option<&Value>) -> Option<u64> {
    value.and_then(|value| {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
    })
}

pub(crate) fn bool_of(value: Option<&Value>) -> Option<bool> {
    value.and_then(Value::as_bool)
}

pub(crate) fn array_strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        Some(Value::String(text)) if !text.is_empty() => vec![text.clone()],
        _ => Vec::new(),
    }
}

fn array_string_values(value: Option<&Value>) -> Vec<Value> {
    array_strings(value)
        .into_iter()
        .map(Value::String)
        .collect()
}

fn base_proxy(outbound: &Value, kind: &str) -> Option<Value> {
    let name = string_of(outbound.get("tag"))?;
    let server = string_of(outbound.get("server"))?;
    let port = u64_of(outbound.get("server_port"))?;
    Some(json!({
        "name": name,
        "type": kind,
        "server": server,
        "port": port,
    }))
}

pub fn convert_proxy(outbound: &Value, warnings: &mut Vec<String>) -> Option<Value> {
    let kind = outbound.get("type").and_then(Value::as_str)?;
    let target = string_of(outbound.get("tag")).unwrap_or_else(|| kind.to_string());
    let mut proxy = match kind {
        "vmess" => convert_vmess(outbound)?,
        "vless" => convert_vless(outbound)?,
        "trojan" => convert_trojan(outbound)?,
        "shadowsocks" => convert_shadowsocks(outbound)?,
        "hysteria2" => convert_hysteria2(outbound)?,
        "hysteria" => convert_hysteria(outbound)?,
        "tuic" => convert_tuic(outbound)?,
        "anytls" => convert_anytls(outbound)?,
        "socks" => convert_socks(outbound, "socks5")?,
        "http" => convert_socks(outbound, "http")?,
        "wireguard" => convert_wireguard(outbound)?,
        "snell" => convert_snell(outbound)?,
        other => {
            warnings.push(format!(
                "Mihomo 暂不支持节点类型 {}（{}），已跳过",
                other, target
            ));
            return None;
        }
    };
    apply_port_hopping(&mut proxy, outbound);
    Some(proxy)
}

fn apply_port_hopping(proxy: &mut Value, outbound: &Value) {
    let ports: Vec<String> = array_strings(outbound.get("server_ports"))
        .into_iter()
        .filter_map(|item| {
            let (start, end) = item.split_once(':')?;
            if start == end {
                Some(start.to_string())
            } else {
                Some(format!("{}-{}", start, end))
            }
        })
        .collect();
    if !ports.is_empty() {
        proxy["ports"] = json!(ports.join(","));
    }
}

fn convert_vmess(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "vmess")?;
    proxy["uuid"] = json!(string_of(outbound.get("uuid"))?);
    proxy["alterId"] = json!(u64_of(outbound.get("alter_id")).unwrap_or(0));
    let security = string_of(outbound.get("security")).unwrap_or_else(|| "auto".to_string());
    let cipher = match security.as_str() {
        "chacha20-poly1305" => "chacha20-ietf-poly1305",
        other => other,
    };
    proxy["cipher"] = json!(cipher);
    if let Some(encoding) = string_of(outbound.get("packet_encoding")) {
        proxy["packet-encoding"] = json!(encoding);
    }
    if let Some(tls) = outbound.get("tls") {
        if bool_of(tls.get("enabled")).unwrap_or(false)
            || bool_of(tls.get("reality").and_then(|r| r.get("enabled"))).unwrap_or(false)
        {
            proxy["tls"] = json!(true);
            apply_tls(&mut proxy, tls, "servername");
        }
    }
    apply_transport(&mut proxy, outbound.get("transport"));
    Some(proxy)
}

fn convert_vless(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "vless")?;
    proxy["uuid"] = json!(string_of(outbound.get("uuid"))?);
    if let Some(flow) = string_of(outbound.get("flow")) {
        proxy["flow"] = json!(flow);
    }
    if let Some(encoding) = string_of(outbound.get("packet_encoding")) {
        proxy["packet-encoding"] = json!(encoding);
    }
    if let Some(tls) = outbound.get("tls") {
        if bool_of(tls.get("enabled")).unwrap_or(false)
            || bool_of(tls.get("reality").and_then(|r| r.get("enabled"))).unwrap_or(false)
        {
            proxy["tls"] = json!(true);
            apply_tls(&mut proxy, tls, "servername");
        }
    }
    apply_transport(&mut proxy, outbound.get("transport"));
    Some(proxy)
}

fn convert_trojan(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "trojan")?;
    proxy["password"] = json!(string_of(outbound.get("password"))?);
    if let Some(tls) = outbound.get("tls") {
        apply_tls(&mut proxy, tls, "sni");
    }
    apply_transport(&mut proxy, outbound.get("transport"));
    Some(proxy)
}

fn convert_shadowsocks(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "ss")?;
    proxy["cipher"] = json!(string_of(outbound.get("method"))?);
    proxy["password"] = json!(string_of(outbound.get("password"))?);
    if let Some(plugin) = string_of(outbound.get("plugin")) {
        let opts = parse_plugin_opts(&string_of(outbound.get("plugin_opts")).unwrap_or_default());
        match plugin.as_str() {
            "obfs-local" => {
                proxy["plugin"] = json!("obfs");
                let mut map = Map::new();
                if let Some(mode) = opts.get("obfs") {
                    map.insert("mode".to_string(), json!(mode));
                }
                if let Some(host) = opts.get("obfs-host") {
                    map.insert("host".to_string(), json!(host));
                }
                if !map.is_empty() {
                    proxy["plugin-opts"] = Value::Object(map);
                }
            }
            "v2ray-plugin" => {
                proxy["plugin"] = json!("v2ray-plugin");
                let mut map = Map::new();
                map.insert(
                    "mode".to_string(),
                    json!(opts
                        .get("mode")
                        .cloned()
                        .unwrap_or_else(|| "websocket".to_string())),
                );
                if let Some(host) = opts.get("host") {
                    map.insert("host".to_string(), json!(host));
                }
                if let Some(path) = opts.get("path") {
                    map.insert("path".to_string(), json!(path));
                }
                map.insert(
                    "tls".to_string(),
                    json!(opts.get("tls").map(|v| v == "true").unwrap_or(false)),
                );
                proxy["plugin-opts"] = Value::Object(map);
            }
            other => {
                proxy["plugin"] = json!(other);
                if let Some(raw) = string_of(outbound.get("plugin_opts")) {
                    proxy["plugin-opts"] = json!(raw);
                }
            }
        }
    }
    Some(proxy)
}

fn convert_hysteria2(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "hysteria2")?;
    proxy["password"] = json!(string_of(outbound.get("password"))?);
    apply_rate(&mut proxy, "up", "up", outbound);
    apply_rate(&mut proxy, "down", "down", outbound);
    if let Some(obfs) = outbound.get("obfs") {
        if let Some(obfs_type) = string_of(obfs.get("type")) {
            proxy["obfs"] = json!(obfs_type);
        }
        if let Some(password) = string_of(obfs.get("password")) {
            proxy["obfs-password"] = json!(password);
        }
    }
    if let Some(tls) = outbound.get("tls") {
        apply_tls(&mut proxy, tls, "sni");
    }
    Some(proxy)
}

fn convert_hysteria(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "hysteria")?;
    if let Some(auth) = string_of(outbound.get("auth_str")) {
        proxy["auth-str"] = json!(auth);
    }
    apply_rate(&mut proxy, "up", "up", outbound);
    apply_rate(&mut proxy, "down", "down", outbound);
    if let Some(obfs) = string_of(outbound.get("obfs")) {
        proxy["obfs"] = json!(obfs);
    }
    if let Some(protocol) = string_of(outbound.get("protocol")) {
        proxy["protocol"] = json!(protocol);
    }
    if let Some(tls) = outbound.get("tls") {
        apply_tls(&mut proxy, tls, "sni");
    }
    Some(proxy)
}

fn convert_tuic(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "tuic")?;
    proxy["uuid"] = json!(string_of(outbound.get("uuid"))?);
    if let Some(password) = string_of(outbound.get("password")) {
        proxy["password"] = json!(password);
    }
    if let Some(congestion) = string_of(outbound.get("congestion_control")) {
        proxy["congestion-controller"] = json!(congestion);
    }
    if let Some(mode) = string_of(outbound.get("udp_relay_mode")) {
        proxy["udp-relay-mode"] = json!(mode);
    }
    if let Some(tls) = outbound.get("tls") {
        apply_tls(&mut proxy, tls, "sni");
        if bool_of(tls.get("disable_sni")).unwrap_or(false) {
            proxy["disable-sni"] = json!(true);
        }
    }
    if bool_of(outbound.get("reduce_rtt")).unwrap_or(false) {
        proxy["reduce-rtt"] = json!(true);
    }
    Some(proxy)
}

fn convert_anytls(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "anytls")?;
    proxy["password"] = json!(string_of(outbound.get("password"))?);
    if let Some(tls) = outbound.get("tls") {
        apply_tls(&mut proxy, tls, "sni");
    }
    if let Some(interval) = string_of(outbound.get("idle_session_check_interval")) {
        proxy["idle-session-check-interval"] = json!(parse_duration_seconds(&interval));
    }
    if let Some(timeout) = string_of(outbound.get("idle_session_timeout")) {
        proxy["idle-session-timeout"] = json!(parse_duration_seconds(&timeout));
    }
    Some(proxy)
}

fn convert_socks(outbound: &Value, kind: &str) -> Option<Value> {
    let mut proxy = base_proxy(outbound, kind)?;
    if let Some(username) = string_of(outbound.get("username")) {
        proxy["username"] = json!(username);
    }
    if let Some(password) = string_of(outbound.get("password")) {
        proxy["password"] = json!(password);
    }
    if let Some(tls) = outbound.get("tls") {
        if bool_of(tls.get("enabled")).unwrap_or(false) {
            proxy["tls"] = json!(true);
            apply_tls(&mut proxy, tls, "servername");
        }
    }
    Some(proxy)
}

fn convert_wireguard(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "wireguard")?;
    proxy["private-key"] = json!(string_of(outbound.get("private_key"))?);
    if let Some(public_key) = string_of(outbound.get("peer_public_key")) {
        proxy["public-key"] = json!(public_key);
    }
    if let Some(psk) = string_of(outbound.get("pre_shared_key")) {
        proxy["pre-shared-key"] = json!(psk);
    }
    let addresses = array_strings(outbound.get("local_address"));
    let ipv4: Vec<String> = addresses
        .iter()
        .filter(|addr| !addr.contains(':'))
        .cloned()
        .collect();
    let ipv6: Vec<String> = addresses
        .iter()
        .filter(|addr| addr.contains(':'))
        .cloned()
        .collect();
    if !ipv4.is_empty() {
        proxy["ip"] = json!(ipv4.join(","));
    }
    if !ipv6.is_empty() {
        proxy["ipv6"] = json!(ipv6.join(","));
    }
    let reserved = outbound
        .get("reserved")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_u64().map(|v| v as u8))
                .collect::<Vec<u8>>()
        })
        .filter(|items| items.len() == 3);
    if let Some(reserved) = reserved {
        proxy["reserved"] = json!(reserved);
    }
    if let Some(mtu) = u64_of(outbound.get("mtu")) {
        proxy["mtu"] = json!(mtu);
    }
    Some(proxy)
}

fn convert_snell(outbound: &Value) -> Option<Value> {
    let mut proxy = base_proxy(outbound, "snell")?;
    proxy["psk"] = json!(string_of(outbound.get("psk"))?);
    if let Some(version) = u64_of(outbound.get("version")) {
        proxy["version"] = json!(version);
    }
    Some(proxy)
}

fn apply_tls(proxy: &mut Value, tls: &Value, sni_key: &str) {
    if let Some(server_name) = string_of(tls.get("server_name")) {
        proxy[sni_key] = json!(server_name);
    }
    if bool_of(tls.get("insecure")).unwrap_or(false) {
        proxy["skip-cert-verify"] = json!(true);
    }
    let alpn = array_string_values(tls.get("alpn"));
    if !alpn.is_empty() {
        proxy["alpn"] = Value::Array(alpn);
    }
    if let Some(fingerprint) = tls
        .get("utls")
        .and_then(|utls| string_of(utls.get("fingerprint")))
    {
        proxy["client-fingerprint"] = json!(fingerprint);
    }
    if let Some(reality) = tls.get("reality") {
        if bool_of(reality.get("enabled")).unwrap_or(false) {
            if let Some(public_key) = string_of(reality.get("public_key")) {
                let mut opts = Map::new();
                opts.insert("public-key".to_string(), json!(public_key));
                if let Some(short_id) = string_of(reality.get("short_id")) {
                    opts.insert("short-id".to_string(), json!(short_id));
                }
                proxy["reality-opts"] = Value::Object(opts);
            }
        }
    }
}

fn apply_transport(proxy: &mut Value, transport: Option<&Value>) {
    let Some(transport) = transport else {
        return;
    };
    let Some(kind) = string_of(transport.get("type")) else {
        return;
    };
    match kind.as_str() {
        "ws" => {
            proxy["network"] = json!("ws");
            let mut opts = Map::new();
            if let Some(path) = string_of(transport.get("path")) {
                opts.insert("path".to_string(), json!(path));
            }
            if let Some(headers) = normalize_headers(transport.get("headers")) {
                opts.insert("headers".to_string(), headers);
            }
            if let Some(max_early_data) = u64_of(transport.get("max_early_data")) {
                opts.insert("max-early-data".to_string(), json!(max_early_data));
            }
            if let Some(name) = string_of(transport.get("early_data_header_name")) {
                opts.insert("early-data-header-name".to_string(), json!(name));
            }
            if !opts.is_empty() {
                proxy["ws-opts"] = Value::Object(opts);
            }
        }
        "httpupgrade" => {
            proxy["network"] = json!("ws");
            let mut opts = Map::new();
            opts.insert("v2ray-http-upgrade".to_string(), json!(true));
            if let Some(path) = string_of(transport.get("path")) {
                opts.insert("path".to_string(), json!(path));
            }
            if let Some(headers) = normalize_headers(transport.get("headers")) {
                opts.insert("headers".to_string(), headers);
            }
            if let Some(host) = string_of(transport.get("host")) {
                let mut map = Map::new();
                map.insert("Host".to_string(), json!(host));
                opts.insert("headers".to_string(), Value::Object(map));
            }
            proxy["ws-opts"] = Value::Object(opts);
        }
        "grpc" => {
            proxy["network"] = json!("grpc");
            if let Some(service) = string_of(transport.get("service_name")) {
                proxy["grpc-opts"] = json!({ "grpc-service-name": service });
            }
        }
        "http" => {
            proxy["network"] = json!("h2");
            let mut opts = Map::new();
            if let Some(path) = string_of(transport.get("path")) {
                opts.insert("path".to_string(), json!(path));
            }
            let hosts = array_string_values(transport.get("host"));
            if !hosts.is_empty() {
                opts.insert("host".to_string(), Value::Array(hosts));
            }
            if !opts.is_empty() {
                proxy["h2-opts"] = Value::Object(opts);
            }
        }
        _ => {}
    }
}

fn normalize_headers(value: Option<&Value>) -> Option<Value> {
    let map = value?.as_object()?;
    let mut out = Map::new();
    for (key, value) in map {
        match value {
            Value::String(text) => {
                out.insert(key.clone(), json!(text));
            }
            Value::Number(number) => {
                out.insert(key.clone(), json!(number.to_string()));
            }
            Value::Array(items) => {
                let joined = items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                if !joined.is_empty() {
                    out.insert(key.clone(), json!(joined));
                }
            }
            _ => {}
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

fn apply_rate(proxy: &mut Value, target_key: &str, source_prefix: &str, outbound: &Value) {
    let mbps = outbound
        .get(format!("{}_mbps", source_prefix))
        .and_then(Value::as_u64)
        .or_else(|| {
            outbound
                .get(source_prefix)
                .and_then(|value| value.as_str())
                .and_then(parse_rate_text)
        });
    if let Some(value) = mbps {
        proxy[target_key] = json!(format!("{} Mbps", value));
    }
}

fn parse_plugin_opts(raw: &str) -> std::collections::HashMap<String, String> {
    raw.split(';')
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            Some((key.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}

fn parse_duration_seconds(raw: &str) -> u64 {
    let trimmed = raw.trim();
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return seconds;
    }
    let (digits, multiplier) = match trimmed.chars().last() {
        Some('s') => (&trimmed[..trimmed.len() - 1], 1),
        Some('m') => (&trimmed[..trimmed.len() - 1], 60),
        Some('h') => (&trimmed[..trimmed.len() - 1], 3600),
        _ => (trimmed, 1),
    };
    digits
        .trim()
        .parse::<u64>()
        .map(|value| value * multiplier)
        .unwrap_or(0)
}

fn parse_rate_text(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Ok(number) = trimmed.parse::<u64>() {
        return Some(number);
    }
    let digits_len = trimmed
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if digits_len == 0 {
        return None;
    }
    let number: u64 = trimmed[..digits_len].parse().ok()?;
    let unit = trimmed[digits_len..].trim().to_ascii_lowercase();
    match unit.as_str() {
        "mbps" | "m" => Some(number),
        "kbps" | "k" => Some((number / 1000).max(1)),
        "gbps" | "g" => Some(number.saturating_mul(1000)),
        _ => None,
    }
}
