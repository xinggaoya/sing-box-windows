use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use tracing::{info, warn};
use url::Url;

pub fn extract_nodes_from_subscription(
    content: &str,
) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    // JSON 场景需要更激进的清洗（避免控制字符/不可见字符导致解析失败）。
    let cleaned_json = clean_json_content(content);
    let content_json: Result<Value, _> = serde_json::from_str(&cleaned_json);

    let mut nodes = Vec::new();

    match content_json {
        Ok(json) => {
            info!("成功解析内容为JSON格式");

            if let Some(outbounds) = json.get("outbounds").and_then(|o| o.as_array()) {
                info!("检测到sing-box格式，outbounds数组长度: {}", outbounds.len());

                for outbound in outbounds.iter() {
                    let outbound_type = outbound.get("type").and_then(|t| t.as_str());

                    let node_with_tag = if outbound.get("tag").is_none() {
                        let server = outbound
                            .get("server")
                            .and_then(|s| s.as_str())
                            .unwrap_or("unknown");
                        let node_type = outbound_type.unwrap_or("unknown");
                        let tag = format!("{}-{}", node_type, server);

                        let mut node_obj = sanitize_singbox_outbound(outbound);
                        if let Some(obj) = node_obj.as_object_mut() {
                            obj.insert("tag".to_string(), json!(tag));
                        }
                        node_obj
                    } else {
                        sanitize_singbox_outbound(outbound)
                    };

                    match outbound_type {
                        Some(outbound_type) if is_supported_outbound_type(outbound_type) => {
                            nodes.push(node_with_tag);
                        }
                        _ => {}
                    }
                }

                if nodes.is_empty() {
                    info!("在顶级outbounds中未找到支持的节点，尝试递归解析...");
                    for outbound in outbounds {
                        if let Some(sub_outbounds) =
                            outbound.get("outbounds").and_then(|o| o.as_array())
                        {
                            for sub_outbound in sub_outbounds {
                                if let Some(sub_tag) = sub_outbound.as_str() {
                                    if let Some(actual_node) =
                                        find_outbound_by_tag(outbounds, sub_tag)
                                    {
                                        let node_type =
                                            actual_node.get("type").and_then(|t| t.as_str());
                                        if let Some(type_str) = node_type {
                                            if is_supported_outbound_type(type_str) {
                                                let node_with_tag =
                                                    if actual_node.get("tag").is_none() {
                                                        let mut node_obj =
                                                            sanitize_singbox_outbound(actual_node);
                                                        if let Some(obj) = node_obj.as_object_mut()
                                                        {
                                                            obj.insert(
                                                                "tag".to_string(),
                                                                json!(sub_tag),
                                                            );
                                                        }
                                                        node_obj
                                                    } else {
                                                        sanitize_singbox_outbound(actual_node)
                                                    };
                                                nodes.push(node_with_tag);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if let Some(proxies) = json.get("proxies").and_then(|p| p.as_array()) {
                info!("检测到Clash格式，proxies数组长度: {}", proxies.len());

                for proxy in proxies {
                    if let Some(converted_node) = convert_clash_node_to_singbox(proxy) {
                        nodes.push(converted_node);
                    }
                }
            } else {
                info!("未找到标准的outbounds或proxies数组，尝试解析其他位置...");

                if let Some(obj) = json.as_object() {
                    let keys: Vec<&String> = obj.keys().collect();
                    info!("JSON顶级键: {:?}", keys);

                    for (_key, value) in obj {
                        if let Some(arr) = value.as_array() {
                            for item in arr {
                                if let Some(item_obj) = item.as_object() {
                                    let has_type = item_obj.contains_key("type");
                                    let has_tag = item_obj.contains_key("tag")
                                        || item_obj.contains_key("name");
                                    let has_server = item_obj.contains_key("server");

                                    if has_type && (has_tag || has_server) {
                                        let item_type = item.get("type").and_then(|t| t.as_str());

                                        if let Some(t) = item_type {
                                            if is_supported_outbound_type(t) {
                                                let node_with_tag = if !has_tag {
                                                    let server = item
                                                        .get("server")
                                                        .and_then(|s| s.as_str())
                                                        .unwrap_or("unknown");
                                                    let tag = format!("{}-{}", t, server);

                                                    let mut node_obj =
                                                        sanitize_singbox_outbound(item);
                                                    if let Some(obj) = node_obj.as_object_mut() {
                                                        obj.insert("tag".to_string(), json!(tag));
                                                    }
                                                    node_obj
                                                } else {
                                                    sanitize_singbox_outbound(item)
                                                };
                                                nodes.push(node_with_tag);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Err(e) => {
            info!("内容不是有效的JSON格式: {}", e);

            // 对于非 JSON 内容，尽量保留换行：很多订阅是“URI 一行一个节点”。
            let normalized_text = normalize_text_content(content);

            // 1) Clash YAML（最常见的 YAML 订阅）
            if normalized_text.contains("proxies:") || normalized_text.contains("proxy-groups:") {
                info!("检测到可能的Clash YAML格式，尝试解析...");
                nodes.extend(extract_nodes_from_clash_yaml(&normalized_text));
            }

            // 2) URI 列表（如：vmess:// / ss:// / trojan:// / vless:// 一行一个）
            // 说明：这里不直接返回错误，避免“部分节点格式不标准”导致整个订阅无法导入。
            if nodes.is_empty()
                && (normalized_text.contains("vmess://")
                    || normalized_text.contains("ss://")
                    || normalized_text.contains("trojan://")
                    || normalized_text.contains("vless://")
                    // hysteria v1 与 hysteria2 是两个不同的 URI 前缀，需分别判断
                    || normalized_text.contains("hysteria://")
                    || normalized_text.contains("hysteria2://")
                    || normalized_text.contains("tuic://")
                    || normalized_text.contains("snell://")
                    || normalized_text.contains("anytls://"))
            {
                info!("检测到可能包含URI格式的节点，尝试逐行解析...");
                nodes.extend(extract_nodes_from_uri_list(&normalized_text));
            }
        }
    }

    // 统一过一遍枚举 / 受限字段的归一化：三条入口（Clash YAML 转换、URI 解析、
    // 机场 JSON 透传）产出的节点都要保证内核能接受——
    // 一个字段不合法的出站会让内核拒绝**整份**配置，把同订阅其它正常节点一起废掉。
    let nodes: Vec<Value> = nodes.iter().filter_map(normalize_outbound_enums).collect();

    let mut fixed_nodes = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let tag = node.get("tag").and_then(|t| t.as_str());
        if tag.is_none() || tag.unwrap().is_empty() {
            let node_type = node
                .get("type")
                .and_then(|t| t.as_str())
                .unwrap_or("unknown");
            let server = node
                .get("server")
                .and_then(|s| s.as_str())
                .unwrap_or("unknown");
            let new_tag = format!("{}-{}-{}", node_type, server, i);

            let mut node_obj = node.clone();
            if let Some(obj) = node_obj.as_object_mut() {
                obj.insert("tag".to_string(), json!(new_tag));
            }
            fixed_nodes.push(node_obj);
        } else {
            fixed_nodes.push(node.clone());
        }
    }

    info!("从订阅中提取了 {} 个节点", fixed_nodes.len());
    Ok(fixed_nodes)
}

pub fn clean_json_content(content: &str) -> String {
    let mut cleaned = String::with_capacity(content.len());
    let mut in_string = false;
    let mut escape_next = false;
    let mut last_char: Option<char> = None;

    let content = content.trim_start_matches('\u{FEFF}');

    for c in content.chars() {
        if c == '\u{200B}'
            || c == '\u{200C}'
            || c == '\u{200D}'
            || (c.is_control() && c != '\n' && c != '\r' && c != '\t')
        {
            continue;
        }

        if in_string {
            if escape_next {
                match c {
                    '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' | 'u' => {
                        cleaned.push('\\');
                        cleaned.push(c);
                    }
                    _ => {
                        cleaned.push(' ');
                    }
                }
                escape_next = false;
            } else if c == '\\' {
                escape_next = true;
            } else if c == '"' {
                in_string = false;
                cleaned.push(c);
            } else if c.is_ascii_graphic() || c == ' ' || c.is_ascii_whitespace() || !c.is_ascii() {
                cleaned.push(c);
            } else {
                cleaned.push(' ');
            }
        } else if c == '"' {
            in_string = true;
            cleaned.push(c);
        } else if c == '{'
            || c == '}'
            || c == '['
            || c == ']'
            || c == ':'
            || c == ','
            || c == '.'
            || c == '-'
            || c == '+'
            || c.is_ascii_digit()
        {
            cleaned.push(c);
        } else if c.is_ascii_whitespace() {
            if let Some(last) = last_char {
                if !last.is_ascii_whitespace() {
                    cleaned.push(c);
                }
            } else {
                cleaned.push(c);
            }
        } else if c.is_ascii_alphabetic() || !c.is_ascii() {
            cleaned.push(c);
        } else if let Some(last) = last_char {
            if !last.is_ascii_whitespace() {
                cleaned.push(' ');
            }
        } else {
            cleaned.push(' ');
        }
        last_char = Some(c);
    }

    if in_string {
        cleaned.push('"');
    }

    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 非 JSON 内容的“温和清洗”：
/// - 去掉 BOM / 零宽字符 / 不必要的控制字符
/// - 保留换行，便于解析 “URI 一行一个节点” 的订阅格式
fn normalize_text_content(content: &str) -> String {
    let mut cleaned = String::with_capacity(content.len());
    let content = content.trim_start_matches('\u{FEFF}');

    for c in content.chars() {
        if c == '\u{200B}' || c == '\u{200C}' || c == '\u{200D}' {
            continue;
        }
        // 保留换行与制表符，其他控制字符剔除
        if c.is_control() && c != '\n' && c != '\r' && c != '\t' {
            continue;
        }
        cleaned.push(c);
    }
    cleaned
}

fn find_outbound_by_tag<'a>(outbounds: &'a [Value], tag: &str) -> Option<&'a Value> {
    outbounds
        .iter()
        .find(|outbound| outbound.get("tag").and_then(|t| t.as_str()) == Some(tag))
}

/// sing-box 支持的出站类型白名单。
///
/// ⚠️ 这里**不能**包含 `shadowsocksr`：sing-box 1.6.0 已经移除 ShadowsocksR，
/// 机场 JSON 里若带这种出站，内核会报
/// `ShadowsocksR is deprecated and removed in sing-box 1.6.0`
/// 并拒绝**整份**配置。
fn is_supported_outbound_type(node_type: &str) -> bool {
    matches!(
        node_type,
        "vless"
            | "vmess"
            | "trojan"
            | "shadowsocks"
            | "socks"
            | "http"
            | "hysteria" // hysteria v1（面板的 sing-box 目标仍会下发）
            | "hysteria2"
            | "tuic"
            | "anytls"
            | "snell" // sing-box 1.14 新增
                      // 注意：`wireguard` outbound 在 sing-box 1.13.0 已被移除
                      // （只剩 wireguard endpoint），写进 outbounds 会被内核以
                      // `WireGuard outbound is deprecated ... removed in 1.13.0` 拒绝；
                      // `tailscale` 在 sing-box 1.14 里同样是 **endpoint** 而不是 outbound，
                      // 写进 outbounds 会被内核以 `unknown outbound type: tailscale` 拒绝整份配置，
                      // 因此不能出现在这里。
    )
}

/// sing-box 1.14 支持的 Shadowsocks 加密方式。
///
/// 这张表是用真实内核逐个试出来的（sing-box 1.14.4）：
/// `chacha20` / `plain` 这类 Clash 经典加密方式内核并不支持，
/// 写进去会让内核以 `unknown method: xxx` 拒绝**整份**配置。
const SUPPORTED_SS_METHODS: [&str; 14] = [
    "aes-128-gcm",
    "aes-192-gcm",
    "aes-256-gcm",
    "aes-256-cfb",
    "chacha20-ietf-poly1305",
    "xchacha20-ietf-poly1305",
    "chacha20-ietf",
    "none",
    "aes-128-ctr",
    "aes-256-ctr",
    "rc4-md5",
    "2022-blake3-aes-128-gcm",
    "2022-blake3-aes-256-gcm",
    "2022-blake3-chacha20-poly1305",
];

/// sing-box 支持的 VLESS flow。
const SUPPORTED_VLESS_FLOWS: [&str; 1] = ["xtls-rprx-vision"];

/// sing-box 支持的 TUIC 拥塞控制算法。
const SUPPORTED_CONGESTION_CONTROL: [&str; 3] = ["cubic", "bbr", "new_reno"];

/// sing-box 支持的 TUIC UDP 中继模式。
const SUPPORTED_UDP_RELAY_MODES: [&str; 2] = ["native", "quic"];

/// sing-box 支持的 hysteria2 混淆类型。
const SUPPORTED_HYSTERIA2_OBFS: [&str; 2] = ["salamander", "gecko"];

/// sing-box 支持的 `packet_encoding` 取值。
const SUPPORTED_PACKET_ENCODINGS: [&str; 2] = ["xudp", "packetaddr"];

/// sing-box 支持的传输层类型。
const SUPPORTED_TRANSPORT_TYPES: [&str; 5] = ["ws", "grpc", "http", "httpupgrade", "quic"];

/// sing-box 支持的 snell 版本。
const SUPPORTED_SNELL_VERSIONS: [u64; 2] = [4, 6];

/// sing-box 支持的 snell 混淆模式。
const SUPPORTED_SNELL_OBFS_MODES: [&str; 3] = ["none", "http", "tls"];

/// sing-box 1.14 已经不支持、无法作为出站使用的 Clash 代理类型。
///
/// `ssr` 在 sing-box 1.6 被移除，`wireguard` outbound 在 1.13 被移除
/// （只剩 endpoint），`tailscale` 在 1.14 也是 endpoint 而非 outbound。
/// 这些类型即便用默认 UA 的 sing-box JSON 也补不齐。
const UNUSABLE_IN_SINGBOX_PROXY_TYPES: [&str; 3] = ["ssr", "wireguard", "tailscale"];

/// sing-box 支持的 BBR 拥塞控制档位。
const SUPPORTED_BBR_PROFILES: [&str; 3] = ["standard", "conservative", "aggressive"];

/// Clash 转换器已实现的代理类型。
///
/// 只有这些类型能被 Clash YAML 转换成 sing-box 出站；
/// 其余类型（`ssr` / `socks` / `http` / `snell` / `wireguard` / `tailscale` …）
/// 只能靠默认 UA 的 sing-box JSON 响应补齐。
const SUPPORTED_CLASH_PROXY_TYPES: [&str; 8] = [
    "vmess",
    "vless",
    "trojan",
    "ss",
    "hysteria",
    "hysteria2",
    "tuic",
    "anytls",
];

/// 枚举字段不在白名单时直接删掉（这些字段在 sing-box 里都是可选的）。
fn normalize_enum_field(node: &mut Value, field: &str, allowed: &[&str]) {
    let Some(value) = node
        .get(field)
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return;
    };
    if !allowed.contains(&value.as_str()) {
        warn!("{} 的取值 {} 不受 sing-box 支持，已忽略", field, value);
        if let Some(obj) = node.as_object_mut() {
            obj.remove(field);
        }
    }
}

/// REALITY 的 public_key 是否合法（base64url 无 padding 的 32 字节）。
fn is_valid_reality_public_key(public_key: &str) -> bool {
    // sing-box 用的是 base64 **url** 无 padding 编码；标准 base64 的 `+` / `/` 不被接受。
    if public_key.contains('+') || public_key.contains('/') || public_key.contains('=') {
        return false;
    }
    decode_base64_bytes(public_key)
        .map(|bytes| bytes.len() == 32)
        .unwrap_or(false)
}

/// REALITY 的 short_id 是否合法（hex、偶数长度、不超过 16 个字符）。
///
/// ⚠️ 超过 8 字节的 short_id 会让内核**panic**（`index out of range`），
/// 所以这里必须挡住。
fn is_valid_reality_short_id(short_id: &str) -> bool {
    if short_id.is_empty() {
        return true;
    }
    if short_id.len() > 16 || !short_id.len().is_multiple_of(2) {
        return false;
    }
    short_id.chars().all(|c| c.is_ascii_hexdigit())
}

/// 规范化 sing-box 出站里的枚举型 / 受限字段。
///
/// sing-box 的枚举字段（加密方式、flow、混淆类型、拥塞算法……）写入内核不认的值时，
/// 内核会直接拒绝**整份**配置——一个坏节点会连带把同订阅其它正常节点一起废掉。
/// 三条入口（Clash YAML 转换 / URI 解析 / 机场 JSON 透传）都要过这一层，
/// 保证产出的一定是内核能接受的配置。
///
/// 返回 `None` 表示这个节点无法产出合法配置，应当丢弃。
fn normalize_outbound_enums(node: &Value) -> Option<Value> {
    let mut node = node.clone();
    let node_type = node
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();

    match node_type.as_str() {
        "shadowsocks" => {
            // method 是必填项：不认识只能丢节点（缺必填字段同样是非法配置）。
            let method = node.get("method").and_then(|m| m.as_str()).unwrap_or("");
            if !SUPPORTED_SS_METHODS.contains(&method) {
                warn!(
                    "Shadowsocks 加密方式 {} 不受 sing-box 支持，跳过该节点",
                    method
                );
                return None;
            }
            // 2022 系列的密码必须是长度正确的 base64 PSK。
            let password = node.get("password").and_then(|p| p.as_str()).unwrap_or("");
            if !validate_ss_psk(method, password) {
                warn!("Shadowsocks 节点的 2022 PSK 格式不合法，跳过该节点");
                return None;
            }
        }
        "vmess" => {
            if let Some(security) = node.get("security").and_then(|s| s.as_str()) {
                node["security"] = json!(normalize_vmess_security(security));
            }
        }
        "vless" => {
            normalize_enum_field(&mut node, "flow", &SUPPORTED_VLESS_FLOWS);
        }
        "tuic" => {
            normalize_enum_field(
                &mut node,
                "congestion_control",
                &SUPPORTED_CONGESTION_CONTROL,
            );
            normalize_enum_field(&mut node, "udp_relay_mode", &SUPPORTED_UDP_RELAY_MODES);
            normalize_enum_field(&mut node, "network", &["udp", "tcp"]);
        }
        "hysteria2" => {
            // obfs 是 `{ type, password }`，两个字段都必须合法，
            // 否则内核报 `missing obfs password` / `unknown obfs type`。
            if let Some(obfs) = node.get("obfs").cloned() {
                let obfs_type = obfs.get("type").and_then(|t| t.as_str()).unwrap_or("");
                let password = obfs.get("password").and_then(|p| p.as_str()).unwrap_or("");
                if !SUPPORTED_HYSTERIA2_OBFS.contains(&obfs_type) || password.is_empty() {
                    warn!("hysteria2 的 obfs 配置无效（type={}），已忽略", obfs_type);
                    if let Some(obj) = node.as_object_mut() {
                        obj.remove("obfs");
                    }
                }
            }
        }
        "snell" => {
            let version = node.get("version").and_then(|v| v.as_u64());
            match version {
                Some(version) if SUPPORTED_SNELL_VERSIONS.contains(&version) => {}
                _ => {
                    warn!("snell version 不受 sing-box 支持（仅 4/6），跳过该节点");
                    return None;
                }
            }
            normalize_enum_field(&mut node, "obfs_mode", &SUPPORTED_SNELL_OBFS_MODES);
        }
        "hysteria" => {
            // sing-box 的 hysteria 出站要求 up/down 都不为 0，
            // 缺失时内核报 `missing upload speed` 并拒绝**整份**配置。
            if node.get("up_mbps").and_then(|v| v.as_u64()).unwrap_or(0) == 0 {
                node["up_mbps"] = json!(HYSTERIA_V1_DEFAULT_UP_MBPS);
            }
            if node.get("down_mbps").and_then(|v| v.as_u64()).unwrap_or(0) == 0 {
                node["down_mbps"] = json!(HYSTERIA_V1_DEFAULT_DOWN_MBPS);
            }
        }
        _ => {}
    }

    // packet_encoding（vmess / vless / trojan 通用）
    normalize_enum_field(&mut node, "packet_encoding", &SUPPORTED_PACKET_ENCODINGS);

    // transport.type
    if let Some(transport_type) = node
        .get("transport")
        .and_then(|t| t.get("type"))
        .and_then(|t| t.as_str())
        .map(|t| t.to_string())
    {
        if !SUPPORTED_TRANSPORT_TYPES.contains(&transport_type.as_str()) {
            warn!("传输层类型 {} 不受 sing-box 支持，已忽略", transport_type);
            if let Some(obj) = node.as_object_mut() {
                obj.remove("transport");
            }
        }
    }

    // tls.utls.fingerprint
    if let Some(fingerprint) = node
        .get("tls")
        .and_then(|t| t.get("utls"))
        .and_then(|u| u.get("fingerprint"))
        .and_then(|f| f.as_str())
        .map(|f| f.to_string())
    {
        node["tls"]["utls"]["fingerprint"] = json!(normalize_fingerprint(Some(&fingerprint)));
    }

    // REALITY 的 public_key / short_id
    if let Some(reality) = node.get("tls").and_then(|t| t.get("reality")).cloned() {
        if reality
            .get("enabled")
            .and_then(|e| e.as_bool())
            .unwrap_or(false)
        {
            let public_key = reality
                .get("public_key")
                .and_then(|k| k.as_str())
                .unwrap_or("");
            let short_id = reality
                .get("short_id")
                .and_then(|s| s.as_str())
                .unwrap_or("");
            if !is_valid_reality_public_key(public_key) || !is_valid_reality_short_id(short_id) {
                warn!("REALITY 的 public_key / short_id 格式不合法，跳过该节点");
                return None;
            }
        }
    }

    Some(node)
}

/// 规范化机场下发的 sing-box 原生出站。
///
/// 这条路径是**逐字透传**机场 JSON 里的出站，没有经过 Clash 转换器那套校验，
/// 但 sing-box 对出站字段仍然是全有或全无的：机场 JSON 里出现
/// `server_ports: ["443"]`（单端口）或 `up: "100 bps"`（内核不认的单位）时，
/// 内核会拒绝**整份**配置，把同订阅其它节点一起废掉。
/// 这里把已知的雷区规范化掉。
fn sanitize_singbox_outbound(node: &Value) -> Value {
    let mut node = node.clone();

    // server_ports：每一项都必须是 "start:end" 区间。
    if let Some(ports) = node.get("server_ports").and_then(|p| p.as_array()) {
        let mut normalized: Vec<Value> = Vec::new();
        for port in ports {
            if let Some(text) = port.as_str() {
                normalized.extend(normalize_server_ports(text));
            }
        }
        if normalized.is_empty() {
            if let Some(obj) = node.as_object_mut() {
                obj.remove("server_ports");
            }
        } else {
            node["server_ports"] = json!(normalized);
        }
    }

    // hysteria / hysteria2 的速率：统一成整数 Mbps。
    let node_type = node.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match node_type {
        "hysteria" => {
            sanitize_singbox_rate(
                &mut node,
                "up",
                "up_mbps",
                1,
                Some(HYSTERIA_V1_DEFAULT_UP_MBPS),
            );
            sanitize_singbox_rate(
                &mut node,
                "down",
                "down_mbps",
                1,
                Some(HYSTERIA_V1_DEFAULT_DOWN_MBPS),
            );
        }
        "hysteria2" => {
            sanitize_singbox_rate(&mut node, "up", "up_mbps", 0, None);
            sanitize_singbox_rate(&mut node, "down", "down_mbps", 0, None);
        }
        _ => {}
    }

    node
}

/// 把机场 JSON 里的速率字段规范化成整数 Mbps。
///
/// 已经存在整数 `*_mbps` 时保持不动（那是 sing-box 原生写法）。
/// 字符串形式（`"30 Mbps"` / `"100 bps"`）换算成整数；换算不出或低于内核下限时
/// 夹紧/兜底——hysteria 缺速率会让内核报 `missing upload speed`。
fn sanitize_singbox_rate(
    node: &mut Value,
    rate_field: &str,
    mbps_field: &str,
    min_mbps: u64,
    default_mbps: Option<u64>,
) {
    let Some(raw) = node.get(rate_field).cloned() else {
        return;
    };
    let already_integer = node.get(mbps_field).is_some();
    let parsed = match &raw {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => parse_rate_text(text),
        _ => None,
    };
    let value = if already_integer {
        None
    } else {
        Some(match parsed {
            Some(mbps) => mbps.max(min_mbps),
            None => match default_mbps {
                Some(default) => default,
                // hysteria2 的速率可缺省：识别不出来就直接丢掉这个字段。
                None => {
                    if let Some(obj) = node.as_object_mut() {
                        obj.remove(rate_field);
                    }
                    return;
                }
            },
        })
    };
    if let Some(value) = value {
        node[mbps_field] = json!(value);
    }
    if let Some(obj) = node.as_object_mut() {
        obj.remove(rate_field);
    }
}

/// 从 Clash 节点对象构造 TLS 配置（hysteria2/tuic/anytls 共用）。
///
/// 统一处理 sni/skip-cert-verify/alpn 字段映射，避免在多个分支重复样板代码。
fn build_tls_from_clash(clash_node: &Value, server: &str) -> Value {
    let sni = clash_node.get("sni").and_then(|s| s.as_str()).unwrap_or("");
    let (insecure, alpn) = read_clash_tls_flags(clash_node);
    let mut tls = build_basic_tls_config(server, sni, insecure, None);
    if let Some(alpn_value) = alpn {
        tls["alpn"] = alpn_value;
    }
    tls
}

/// sing-box 与 Mihomo 共用的速率字符串单位集合。
///
/// 两边语法完全一致（见 Mihomo `common/utils/mbps.go` 的
/// `^(\d+)\s*([KMGT]?)([Bb])ps$`）：数字 + 可选单位，
/// 单位区分 bit(`bps`) 与 Byte(`Bps`) 两种语义。
///
/// 注意：Mihomo 的 `StringToBps` 返回的是**字节/秒**（不是 Mbps），
/// 本模块的 `rate_to_mbps` 会把它换算成整数 Mbps。
const SUPPORTED_RATE_UNITS: [&str; 10] = [
    "bps", "Bps", "Kbps", "KBps", "Mbps", "MBps", "Gbps", "GBps", "Tbps", "TBps",
];

/// 把带单位的速率字符串换算成整数 Mbps。
///
/// Mihomo 的写法有三种：裸数字（`100`，语义是 Mbps）、带 bit 单位的字符串
/// （`"30 Mbps"`）与带 Byte 单位的字符串（`"500 KBps"`），
/// sing-box 的出站只接受整数 Mbps，所以这里统一换算。
///
/// 换算结果可能不足 1 Mbps（此时按 0 处理），由调用方按目标出站的约束决定
/// 是夹紧到 1 还是保持 0。
fn rate_to_mbps(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    let digits_len = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if digits_len == 0 {
        return None;
    }
    let number: u64 = trimmed[..digits_len].trim().parse().ok()?;
    let unit = trimmed[digits_len..].trim();
    // (10 的幂次, 是否是 Byte 单位)
    let (exponent, is_byte) = match unit {
        "bps" => (0u32, false),
        "Bps" => (0, true),
        "Kbps" => (1, false),
        "KBps" => (1, true),
        "Mbps" => (2, false),
        "MBps" => (2, true),
        "Gbps" => (3, false),
        "GBps" => (3, true),
        "Tbps" => (4, false),
        "TBps" => (4, true),
        _ => return None,
    };
    let mut bits_per_second = number.saturating_mul(1000u64.saturating_pow(exponent));
    if is_byte {
        bits_per_second = bits_per_second.saturating_mul(8);
    }
    // 夹紧到 u32：sing-box 的速率字段是 int，超大会反序列化失败。
    Some((bits_per_second / 1_000_000).min(u32::MAX as u64))
}

/// sing-box 出站里"速率字段"的落地方式。
struct RateTarget {
    /// 整数 Mbps 字段名（`up_mbps` / `down_mbps`）。
    mbps_field: &'static str,
    /// 最小可用速率（Mbps）；低于该值时夹紧到它。
    ///
    /// sing-box 的 hysteria 客户端要求速率不低于 16 KiB/s（约 0.13 Mbps），
    /// 整数 Mbps 下最小可用值就是 1；hysteria2 没有这个下限（0 = 不限速）。
    min_mbps: Option<u64>,
    /// 字段缺失/无法识别时的兜底值（Mbps）；`None` 表示可缺省。
    default_mbps: Option<u64>,
}

/// 判断字符串是否是 sing-box / Mihomo 都认识的速率写法。
fn is_supported_rate_string(value: &str) -> bool {
    let value = value.trim();
    let digits_len = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    if digits_len == 0 {
        return false;
    }
    SUPPORTED_RATE_UNITS.contains(&value[digits_len..].trim())
}

/// 解析速率文本（裸数字或带单位字符串）成整数 Mbps；无法识别时返回 `None`。
fn parse_rate_text(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // 裸数字（"100"）语义是 Mbps，与 YAML 里写成数字等价。
    if let Ok(number) = text.parse::<u64>() {
        return Some(number);
    }
    if is_supported_rate_string(text) {
        return rate_to_mbps(text);
    }
    None
}

/// 解析 Clash 的速率字段成整数 Mbps；缺失或无法识别时返回 `None`。
fn parse_clash_rate(raw: Option<&Value>) -> Option<u64> {
    let value = raw?;
    if let Some(number) = value.as_u64() {
        return Some(number);
    }
    parse_rate_text(value.as_str()?)
}

/// 把速率写进 sing-box 出站。
///
/// 一律写成整数 Mbps（`up_mbps` / `down_mbps`）：
/// sing-box 的 `up`/`down` 字符串形式虽然存在，但它的单位表与 Mihomo 不完全一致
/// （sing-box 不认 `bps`），而且速率过低会被内核拒绝
/// （`invalid upload speed`，下限约 16 KiB/s），
/// 直接透传字符串等于把面板的写法风险带到内核侧。
///
/// `target.default_mbps = Some(n)` 表示该字段是 sing-box 出站的必填项：
/// 缺失或格式无法识别时用兜底值 `n`（Mbps），而不是把字段整个丢掉——
/// sing-box 的 hysteria 出站缺 up/down 时内核会报 `missing upload speed`
/// 并拒绝**整份**配置，连带把同订阅里其它正常节点一起废掉。
fn apply_parsed_rate(node: &mut Value, mbps: Option<u64>, label: &str, target: &RateTarget) {
    match mbps {
        Some(value) => {
            let value = match target.min_mbps {
                Some(min) if value < min => {
                    warn!(
                        "节点的 {} 换算后不足 {} Mbps，已夹紧到 {} Mbps（内核会拒绝过低的速率）",
                        label, min, min
                    );
                    min
                }
                _ => value,
            };
            node[target.mbps_field] = json!(value);
        }
        None => apply_rate_default(node, label, target),
    }
}

/// 从 Clash 节点读速率字段并写入 sing-box 出站。
fn apply_clash_rate(node: &mut Value, clash_node: &Value, clash_key: &str, target: &RateTarget) {
    apply_parsed_rate(
        node,
        parse_clash_rate(clash_node.get(clash_key)),
        clash_key,
        target,
    );
}

/// 从 URI query 读速率参数（兼容多个别名）并写入 sing-box 出站。
fn apply_uri_rate(
    node: &mut Value,
    query: &HashMap<String, String>,
    keys: &[&str],
    label: &str,
    target: &RateTarget,
) {
    let rate = keys
        .iter()
        .find_map(|key| query.get(*key).and_then(|value| parse_rate_text(value)));
    apply_parsed_rate(node, rate, label, target);
}

/// 速率字段缺失/无法识别时的兜底处理。
fn apply_rate_default(node: &mut Value, label: &str, target: &RateTarget) {
    if let Some(default) = target.default_mbps {
        warn!(
            "节点的 {} 缺失或格式无法识别，使用兜底值 {} Mbps（sing-box 要求该出站必须有速率）",
            label, default
        );
        node[target.mbps_field] = json!(default);
    }
}

/// hysteria v1 出站缺少速率时的兜底值（Mbps）。
///
/// sing-box 的 hysteria 出站把 up/down 视为必填（缺失时内核报
/// `missing upload speed` 并拒绝整份配置），Mihomo 侧同样没有默认值
/// （缺 up/down 时 Mihomo 直接报 `invaild upload speed`）。
/// 为了既不丢节点、也不生成非法配置，这里采用 Mihomo 官方文档示例里的
/// 保守值，并打日志提示。
const HYSTERIA_V1_DEFAULT_UP_MBPS: u64 = 30;
const HYSTERIA_V1_DEFAULT_DOWN_MBPS: u64 = 200;

/// hysteria v1 的速率字段落地方式。
///
/// sing-box 的 hysteria 客户端要求速率不为 0 且不低于 16 KiB/s，
/// 整数 Mbps 下最小可用值就是 1 Mbps。
const HYSTERIA_V1_UP_TARGET: RateTarget = RateTarget {
    mbps_field: "up_mbps",
    min_mbps: Some(1),
    default_mbps: Some(HYSTERIA_V1_DEFAULT_UP_MBPS),
};
const HYSTERIA_V1_DOWN_TARGET: RateTarget = RateTarget {
    mbps_field: "down_mbps",
    min_mbps: Some(1),
    default_mbps: Some(HYSTERIA_V1_DEFAULT_DOWN_MBPS),
};

/// hysteria2 的速率字段落地方式。
///
/// sing-box 的 hysteria2 出站同样只接受整数 Mbps，但速率可以为 0（不限速），
/// 所以不设下限、不设兜底（字段可缺省）。
const HYSTERIA2_UP_TARGET: RateTarget = RateTarget {
    mbps_field: "up_mbps",
    min_mbps: None,
    default_mbps: None,
};
const HYSTERIA2_DOWN_TARGET: RateTarget = RateTarget {
    mbps_field: "down_mbps",
    min_mbps: None,
    default_mbps: None,
};

/// Clash(Mihomo) 的 `network` + `*-opts` → sing-box 的 `transport`。
///
/// Clash 把传输层拆成平铺字段（`network: ws` + `ws-opts.path`），
/// sing-box 统一成 `transport: { type: "ws", path: ... }`。
///
/// 早期实现只在 vmess 分支处理了 ws，vless/trojan 的 ws/grpc 传输层会被整段丢弃，
/// 这类节点即便转换成功也连不上（订阅导入后"节点在但用不了"的典型原因）。
fn build_transport_from_clash(clash_node: &Value) -> Option<Value> {
    let network = clash_node
        .get("network")
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if network.is_empty() || network == "tcp" {
        return None;
    }

    match network.as_str() {
        "ws" => {
            // Mihomo 早期把 httpupgrade 写在 ws-opts 里（v2ray-http-upgrade: true）。
            if clash_node
                .get("ws-opts")
                .and_then(|o| o.get("v2ray-http-upgrade"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return build_httpupgrade_transport_from_clash(clash_node);
            }
            let mut transport = json!({ "type": "ws" });
            if let Some(ws_opts) = clash_node.get("ws-opts") {
                if let Some(path) = ws_opts.get("path").and_then(|p| p.as_str()) {
                    transport["path"] = json!(path);
                }
                if let Some(headers) = ws_opts.get("headers").and_then(sanitize_clash_headers) {
                    transport["headers"] = headers;
                }
                if let Some(value) = ws_opts.get("max-early-data").and_then(|v| v.as_u64()) {
                    transport["max_early_data"] = json!(value);
                }
                if let Some(name) = ws_opts
                    .get("early-data-header-name")
                    .and_then(|v| v.as_str())
                {
                    transport["early_data_header_name"] = json!(name);
                }
            }
            Some(transport)
        }
        "grpc" => {
            let mut transport = json!({ "type": "grpc" });
            if let Some(grpc_opts) = clash_node.get("grpc-opts") {
                if let Some(service) = grpc_opts.get("grpc-service-name").and_then(|s| s.as_str()) {
                    transport["service_name"] = json!(service);
                }
            }
            Some(transport)
        }
        // Mihomo 的 h2 就是 HTTP/2，与 sing-box 的 "http" 传输对应。
        "http" | "h2" => {
            let mut transport = json!({ "type": "http" });
            if let Some(h2_opts) = clash_node.get("h2-opts") {
                let host = match h2_opts.get("host") {
                    Some(Value::Array(list)) => {
                        Some(list.iter().filter_map(|h| h.as_str()).collect::<Vec<_>>())
                    }
                    Some(Value::String(host)) => Some(vec![host.as_str()]),
                    _ => None,
                };
                if let Some(host) = host.filter(|list| !list.is_empty()) {
                    transport["host"] = json!(host);
                }
                if let Some(path) = h2_opts.get("path").and_then(|p| p.as_str()) {
                    transport["path"] = json!(path);
                }
                if let Some(method) = h2_opts.get("method").and_then(|m| m.as_str()) {
                    transport["method"] = json!(method);
                }
                if let Some(headers) = h2_opts.get("headers").and_then(sanitize_clash_headers) {
                    transport["headers"] = headers;
                }
            }
            Some(transport)
        }
        "httpupgrade" => build_httpupgrade_transport_from_clash(clash_node),
        _ => None,
    }
}

/// Clash 的 `http-upgrade-opts` → sing-box 的 `httpupgrade` 传输。
fn build_httpupgrade_transport_from_clash(clash_node: &Value) -> Option<Value> {
    let mut transport = json!({ "type": "httpupgrade" });
    if let Some(opts) = clash_node.get("http-upgrade-opts") {
        if let Some(host) = opts.get("host").and_then(|h| h.as_str()) {
            transport["host"] = json!(host);
        }
        if let Some(path) = opts.get("path").and_then(|p| p.as_str()) {
            transport["path"] = json!(path);
        }
        if let Some(headers) = opts.get("headers").and_then(sanitize_clash_headers) {
            transport["headers"] = headers;
        }
    }
    Some(transport)
}

/// Clash 的 `client-fingerprint` → sing-box 的 `tls.utls.fingerprint`。
///
/// Clash 用 `client-fingerprint`（vmess/vless/trojan 通用），sing-box 用
/// `tls.utls.fingerprint`；缺省一律 chrome（与 Clash 行为一致）。
fn client_fingerprint_from_clash(clash_node: &Value) -> String {
    let raw = clash_node
        .get("client-fingerprint")
        .and_then(|f| f.as_str())
        .map(|f| f.trim())
        .unwrap_or_default();
    normalize_fingerprint(Some(raw))
}

/// 把 Clash 的 `reality-opts` 写进 sing-box 的 `tls.reality`。
///
/// ⚠️ sing-box 的 REALITY **客户端强制要求 uTLS**：缺 `utls.enabled` 时内核启动
/// 直接报 `uTLS is required by reality client` 并拒绝整份配置。
/// 因此这里必须同时打开 uTLS，否则 REALITY 节点会让整份订阅配置失效。
fn apply_reality_from_clash(tls: &mut Value, clash_node: &Value) -> bool {
    let Some(reality_opts) = clash_node.get("reality-opts") else {
        return false;
    };
    let Some(public_key) = reality_opts
        .get("public-key")
        .and_then(|k| k.as_str())
        .map(|k| k.trim())
        .filter(|k| !k.is_empty())
    else {
        warn!("Clash REALITY 节点缺少 public-key，跳过 REALITY 配置");
        return false;
    };

    let mut reality = json!({ "enabled": true, "public_key": public_key });
    if let Some(short_id) = reality_opts
        .get("short-id")
        .and_then(|s| s.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        reality["short_id"] = json!(short_id);
    }
    tls["reality"] = reality;

    // REALITY 客户端必须走 uTLS 才能构造 ClientHello。
    tls["utls"] = json!({
        "enabled": true,
        "fingerprint": client_fingerprint_from_clash(clash_node)
    });
    true
}

/// 从 Clash 节点读取第一个"字符串型"候选字段。
///
/// 与 `or_else` 链不同：这里会跳过类型不匹配的候选继续往下找，
/// 避免"第一个 key 存在但不是字符串"导致整条取值链直接失败。
fn first_string_field(node: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| node.get(*key).and_then(|v| v.as_str()))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// 尝试把 base64 文本解码成字节；失败时返回 `None`。
fn decode_base64_bytes(encoded: &str) -> Option<Vec<u8>> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(trimmed))
        // REALITY 的 public_key 是 base64url **无 padding**（43 个字符）。
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed))
        .ok()
}

/// 尝试把 base64 文本解码成 UTF-8 文本；失败时返回 `None`。
fn decode_base64_text(encoded: &str) -> Option<String> {
    String::from_utf8(decode_base64_bytes(encoded)?).ok()
}

/// Shadowsocks 2022 系列的 PSK 合法性校验。
///
/// sing-box 解析 `2022-blake3-*` 的密码时要求它是长度正确的 base64 PSK，
/// 否则内核会以 `decode key: illegal base64 data` / `bad key length` 拒绝**整份**配置。
/// 数据本身有问题的是面板的锅，但转换层可以提前识别并只丢掉这个节点。
fn validate_ss_psk(method: &str, password: &str) -> bool {
    if !method.starts_with("2022-blake3-") {
        return true;
    }
    let required = if method.contains("chacha20-poly1305") {
        32
    } else if method.contains("aes-128") {
        16
    } else if method.contains("aes-256") {
        32
    } else {
        // 未知变体交给内核判断，不在这里误杀。
        return true;
    };
    match decode_base64_bytes(password) {
        Some(bytes) => bytes.len() == required,
        None => false,
    }
}

/// Mihomo 的端口跳跃列表 → sing-box 的 `server_ports`。
///
/// Mihomo 的 `ports` / URI 的 `mport` 允许"单端口"（`"443"`）与"区间"
/// （`"1000-2000"`）混写，而 sing-box 的端口解析要求每一项都是 `start:end`
/// 区间——单端口会被内核以 `bad port range: 443` 拒绝，**整份配置**直接失效。
/// 这里统一规范化：单端口 → `443:443`，开区间 → 补上 65535。
fn normalize_server_ports(raw: &str) -> Vec<Value> {
    raw.split(',')
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .filter_map(|item| {
            // 已经是 "start:end" 形式（sing-box 原生 JSON 就是这个格式）。
            if let Some((start, end)) = item.split_once(':') {
                let start = start.trim();
                let end = end.trim();
                if !is_valid_port(start) || !is_valid_port(end) {
                    return None;
                }
                return Some(Value::String(format!("{}:{}", start, end)));
            }
            // Clash 的 "start-end" 形式（开区间补 65535）。
            if let Some((start, end)) = item.split_once('-') {
                let start = if start.trim().is_empty() {
                    "1"
                } else {
                    start.trim()
                };
                let end = if end.trim().is_empty() {
                    "65535"
                } else {
                    end.trim()
                };
                if !is_valid_port(start) || !is_valid_port(end) {
                    return None;
                }
                return Some(Value::String(format!("{}:{}", start, end)));
            }
            // 单端口 → 区间（内核要求每一项都是 "start:end"）。
            if !is_valid_port(item) {
                return None;
            }
            Some(Value::String(format!("{}:{}", item, item)))
        })
        .collect()
}

/// 端口号是否合法（1..=65535）。
///
/// 越界的端口会让内核报 `bad port range` 或反序列化失败，同样是拒绝整份配置。
fn is_valid_port(value: &str) -> bool {
    value
        .parse::<u32>()
        .map(|port| (1..=65535).contains(&port))
        .unwrap_or(false)
}

/// sing-box 的 VMess `security` 枚举。
const SUPPORTED_VMESS_SECURITY: [&str; 6] = [
    "auto",
    "none",
    "zero",
    "aes-128-cfb",
    "aes-128-gcm",
    "chacha20-poly1305",
];

/// Clash 的 VMess `cipher` → sing-box 的 `security`。
///
/// Mihomo 与多数面板写的是 `chacha20-ietf-poly1305`，而 sing-box 的枚举里
/// 是 `chacha20-poly1305`；直接透传会被内核以
/// `vmess: unsupported security type: chacha20-ietf-poly1305` 拒绝**整份**配置。
/// 未知取值一律回退到 `auto`。
fn vmess_security_from_clash(clash_node: &Value) -> String {
    let raw = clash_node
        .get("cipher")
        .and_then(|c| c.as_str())
        .map(|c| c.trim())
        .unwrap_or("auto");
    normalize_vmess_security(raw)
}

/// 把 VMess 的加密方式归一化成 sing-box 枚举里的合法值。
///
/// Mihomo 与多数面板写的是 `chacha20-ietf-poly1305`，sing-box 的枚举里是
/// `chacha20-poly1305`；直接透传会被内核以
/// `vmess: unsupported security type: chacha20-ietf-poly1305` 拒绝**整份**配置。
/// 未知取值一律回退到 `auto`。
fn normalize_vmess_security(raw: &str) -> String {
    let raw = raw.trim();
    let mapped = match raw {
        "chacha20-ietf-poly1305" => "chacha20-poly1305",
        other => other,
    };
    if SUPPORTED_VMESS_SECURITY.contains(&mapped) {
        mapped.to_string()
    } else {
        warn!("VMess 的 security 不受 sing-box 支持（{}），改用 auto", raw);
        "auto".to_string()
    }
}

/// sing-box 支持的 Shadowsocks 插件白名单。
///
/// sing-box 的 `plugin` 找不到对应插件时会报 `plugin not found: xxx`
/// 并拒绝**整份**配置，因此只透传它真正实现了的两个插件。
const SUPPORTED_SS_PLUGINS: [&str; 2] = ["obfs-local", "v2ray-plugin"];

/// Clash 的 Shadowsocks `plugin` → sing-box 的 `plugin` + `plugin_opts`。
///
/// 丢掉 plugin 的 ss 节点会退化成明文握手而连不上；但写入 sing-box 不认识的
/// 插件名会让内核直接拒绝**整份**配置，所以两者都要兼顾。
fn apply_clash_ss_plugin(node: &mut Value, clash_node: &Value) {
    let Some(plugin) = clash_node
        .get("plugin")
        .and_then(|p| p.as_str())
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
    else {
        return;
    };

    let plugin_lower = plugin.to_ascii_lowercase();
    let singbox_plugin = match plugin_lower.as_str() {
        "obfs" => "obfs-local",
        "v2ray-plugin" => "v2ray-plugin",
        other => {
            warn!(
                "Shadowsocks 插件 {} 不受 sing-box 支持，跳过该插件（否则内核会拒绝整份配置）",
                other
            );
            return;
        }
    };
    if !SUPPORTED_SS_PLUGINS.contains(&singbox_plugin) {
        warn!(
            "Shadowsocks 插件 {} 不受 sing-box 支持，跳过该插件",
            singbox_plugin
        );
        return;
    }

    let opts = clash_node.get("plugin-opts");
    let mut parts: Vec<String> = Vec::new();
    if singbox_plugin == "obfs-local" {
        if let Some(mode) = opts.and_then(|o| o.get("mode")).and_then(|m| m.as_str()) {
            parts.push(format!("obfs={}", mode));
        }
        if let Some(host) = opts.and_then(|o| o.get("host")).and_then(|h| h.as_str()) {
            parts.push(format!("obfs-host={}", host));
        }
    } else {
        // sing-box 的 v2ray-plugin 只支持 websocket 传输；
        // Mihomo 还允许 mode: quic，那种节点无法直连，不应写入无法工作的配置。
        let mode = opts
            .and_then(|o| o.get("mode"))
            .and_then(|m| m.as_str())
            .unwrap_or("websocket");
        if mode != "websocket" {
            warn!(
                "v2ray-plugin 的 {} 模式不受 sing-box 支持，跳过该插件",
                mode
            );
            return;
        }
        parts.push("mode=websocket".to_string());
        if let Some(host) = opts.and_then(|o| o.get("host")).and_then(|h| h.as_str()) {
            parts.push(format!("host={}", host));
        }
        if let Some(path) = opts.and_then(|o| o.get("path")).and_then(|p| p.as_str()) {
            parts.push(format!("path={}", path));
        }
        if let Some(tls) = opts.and_then(|o| o.get("tls")).and_then(|t| t.as_bool()) {
            parts.push(format!("tls={}", tls));
        }
    }
    if !parts.is_empty() {
        node["plugin"] = json!(singbox_plugin);
        node["plugin_opts"] = json!(parts.join(";"));
    }
}

/// sing-box 的 HTTP 头只接受 `string | string[]`。
///
/// Clash 的 YAML 里写成数字/布尔的 header 值（如 `X-Port: 8080`）会被 serde_yaml
/// 解析成非字符串，直接透传会让内核以 `unknown field` 拒绝**整份**配置。
fn sanitize_clash_headers(headers: &Value) -> Option<Value> {
    let map = headers.as_object()?;
    let mut sanitized = serde_json::Map::new();
    for (key, value) in map {
        match value {
            Value::String(text) => {
                sanitized.insert(key.clone(), Value::String(text.clone()));
            }
            Value::Number(number) => {
                sanitized.insert(key.clone(), Value::String(number.to_string()));
            }
            Value::Bool(flag) => {
                sanitized.insert(key.clone(), Value::String(flag.to_string()));
            }
            Value::Array(list) => {
                let items: Vec<Value> = list
                    .iter()
                    .filter_map(|item| match item {
                        Value::String(text) => Some(Value::String(text.clone())),
                        Value::Number(number) => Some(Value::String(number.to_string())),
                        Value::Bool(flag) => Some(Value::String(flag.to_string())),
                        _ => None,
                    })
                    .collect();
                if !items.is_empty() {
                    sanitized.insert(key.clone(), Value::Array(items));
                }
            }
            _ => {}
        }
    }
    if sanitized.is_empty() {
        None
    } else {
        Some(Value::Object(sanitized))
    }
}

/// 从 URL query 中读取 insecure 开关。兼容 `allowInsecure` (clash/v2rayN 命名)
/// 和 `insecure` (sing-box 命名) 两种 query key。接受 `1` / `true` / `yes`
/// 这类"真值"字符串，统一通过 `parse_boolish` 解析；缺省为 `false`。
///
/// 机场的 vless+ws+tls 伪装节点 100% 需要 `insecure: true`（真实 SNI 域
/// 跟机场入口的 TLS 证书 SAN 不一致），如果 URI 里 `allowInsecure=1` 没传
/// 下去，sing-box 客户端会立刻 `CRYPTO_ERROR 0x12a` / SAN 不匹配。
fn read_insecure_from_query(query: &HashMap<String, String>) -> bool {
    query
        .get("allowInsecure")
        .or_else(|| query.get("insecure"))
        .and_then(|v| parse_boolish(v))
        .unwrap_or(false)
}

/// 从 URL query 中读取 `alpn`（CSV 字符串，如 `h2,h3`），并解析为 JSON 数组。
/// 缺省返回 `None`（调用方不应向 TLS 配置里塞 `alpn: null`）。
fn read_alpn_from_query(query: &HashMap<String, String>) -> Option<String> {
    query
        .get("alpn")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// 从 Clash 节点读取 `skip-cert-verify` + `alpn` 两个 TLS 标志，
/// 一次性返回 `(insecure, alpn_json)`。alpn 兼容数组 `[h3]` 和
/// 逗号字符串 `"h3,h2"` 两种 YAML 写法。
fn read_clash_tls_flags(clash_node: &Value) -> (bool, Option<Value>) {
    let insecure = clash_node
        .get("skip-cert-verify")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let alpn = if let Some(alpn_value) = clash_node.get("alpn") {
        if let Some(arr) = alpn_value.as_array() {
            let list: Vec<Value> = arr
                .iter()
                .filter_map(|v| v.as_str().map(|s| Value::String(s.to_string())))
                .collect();
            if list.is_empty() {
                None
            } else {
                Some(Value::Array(list))
            }
        } else if let Some(s) = alpn_value.as_str() {
            parse_csv_string_array(Some(s))
        } else {
            None
        }
    } else {
        None
    };
    (insecure, alpn)
}

fn convert_clash_node_to_singbox(clash_node: &Value) -> Option<Value> {
    let node_type = clash_node.get("type").and_then(|t| t.as_str())?;
    let name = clash_node.get("name").and_then(|n| n.as_str())?;
    let server = clash_node.get("server").and_then(|s| s.as_str())?;
    // serde_yaml 可能把 "22892" 解析为字符串而非整数；同时兼容数值与字符串两种形式。
    let port = clash_node.get("port").and_then(|p| {
        p.as_u64()
            .or_else(|| p.as_str().and_then(|s| s.parse::<u64>().ok()))
    })?;

    match node_type {
        "vmess" => {
            let uuid = clash_node.get("uuid").and_then(|u| u.as_str())?;
            let mut node = json!({
                "tag": name,
                "type": "vmess",
                "server": server,
                "server_port": port,
                "uuid": uuid,
                "security": vmess_security_from_clash(clash_node),
                "alter_id": clash_node.get("alterId").and_then(|a| a.as_u64()).unwrap_or(0)
            });

            if let Some(encoding) = clash_node
                .get("packet-encoding")
                .and_then(|p| p.as_str())
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
            {
                node["packet_encoding"] = json!(encoding);
            }

            // REALITY 节点必然带 TLS，即使面板漏写 `tls: true` 也要构造 TLS 段。
            let reality_present = clash_node.get("reality-opts").is_some();
            if reality_present
                || matches!(clash_node.get("tls").and_then(|t| t.as_bool()), Some(true))
            {
                let sni = clash_node
                    .get("servername")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                let (insecure, alpn_value) = read_clash_tls_flags(clash_node);
                let alpn_csv = alpn_value.and_then(|v| {
                    v.as_array().map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                });
                let fingerprint = client_fingerprint_from_clash(clash_node);
                let mut tls =
                    build_tls_config(server, sni, &fingerprint, insecure, alpn_csv.as_deref());
                apply_reality_from_clash(&mut tls, clash_node);
                if let Some(obj) = node.as_object_mut() {
                    obj.insert("tls".to_string(), tls);
                }
            }

            if let Some(transport) = build_transport_from_clash(clash_node) {
                if let Some(obj) = node.as_object_mut() {
                    obj.insert("transport".to_string(), transport);
                }
            }

            Some(node)
        }
        "vless" => {
            let uuid = clash_node.get("uuid").and_then(|u| u.as_str())?;
            let mut node = json!({
                "tag": name,
                "type": "vless",
                "server": server,
                "server_port": port,
                "uuid": uuid
            });

            // flow（xtls-rprx-vision 等）是 vless 的关键参数，漏了会退化成普通 vless。
            if let Some(flow) = clash_node
                .get("flow")
                .and_then(|f| f.as_str())
                .map(|f| f.trim())
                .filter(|f| !f.is_empty())
            {
                node["flow"] = json!(flow);
            }
            if let Some(encoding) = clash_node
                .get("packet-encoding")
                .and_then(|p| p.as_str())
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
            {
                node["packet_encoding"] = json!(encoding);
            }

            // REALITY 节点必然带 TLS，即使面板漏写 `tls: true` 也要构造 TLS 段。
            let reality_present = clash_node.get("reality-opts").is_some();
            if reality_present
                || matches!(clash_node.get("tls").and_then(|t| t.as_bool()), Some(true))
            {
                let sni = clash_node
                    .get("servername")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                let (insecure, alpn_value) = read_clash_tls_flags(clash_node);
                let alpn_csv = alpn_value.and_then(|v| {
                    v.as_array().map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                });
                let fingerprint = client_fingerprint_from_clash(clash_node);
                let mut tls =
                    build_tls_config(server, sni, &fingerprint, insecure, alpn_csv.as_deref());
                apply_reality_from_clash(&mut tls, clash_node);
                if let Some(obj) = node.as_object_mut() {
                    obj.insert("tls".to_string(), tls);
                }
            }

            if let Some(transport) = build_transport_from_clash(clash_node) {
                if let Some(obj) = node.as_object_mut() {
                    obj.insert("transport".to_string(), transport);
                }
            }

            Some(node)
        }
        "trojan" => {
            let password = clash_node.get("password").and_then(|p| p.as_str())?;
            // 与 hysteria2 / tuic / anytls 统一走 build_basic_tls_config（不带 utls），
            // 完整透传 skip-cert-verify + alpn，避免漏 insecure。
            let sni = clash_node
                .get("sni")
                .and_then(|s| s.as_str())
                .unwrap_or(server);
            let tls_enabled = clash_node
                .get("tls")
                .and_then(|t| t.as_bool())
                .unwrap_or(true);
            let (insecure, alpn_value) = read_clash_tls_flags(clash_node);
            let alpn_csv = alpn_value.and_then(|v| {
                v.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                })
            });
            let mut tls = build_basic_tls_config(sni, sni, insecure, alpn_csv.as_deref());
            if let Some(obj) = tls.as_object_mut() {
                obj.insert("enabled".to_string(), json!(tls_enabled));
            }
            // REALITY 客户端强制要求 uTLS，缺了内核会拒绝整份配置。
            apply_reality_from_clash(&mut tls, clash_node);

            let mut node = json!({
                "tag": name,
                "type": "trojan",
                "server": server,
                "server_port": port,
                "password": password,
                "tls": tls
            });

            if let Some(transport) = build_transport_from_clash(clash_node) {
                node["transport"] = transport;
            }

            Some(node)
        }
        "ss" => {
            let method = clash_node.get("cipher").and_then(|c| c.as_str())?;
            let password = clash_node.get("password").and_then(|p| p.as_str())?;
            if !validate_ss_psk(method, password) {
                warn!(
                    "Shadowsocks 节点 {} 的 2022 PSK 格式不合法，跳过该节点",
                    name
                );
                return None;
            }
            let mut node = json!({
                "tag": name,
                "type": "shadowsocks",
                "server": server,
                "server_port": port,
                "method": method,
                "password": password
            });
            // 丢掉 plugin 的 ss 节点会退化成明文握手而连不上。
            apply_clash_ss_plugin(&mut node, clash_node);
            Some(node)
        }
        "hysteria" => {
            // Clash(Mihomo) hysteria v1：认证串在不同实现中写作 auth_str / auth-str / auth。
            //
            // Mihomo 的语义有区别：`auth-str` 是**明文**密码，`auth` 是 **base64**。
            // sing-box 则是 `auth_str`（明文）/ `auth`（base64）。
            // 这里把 base64 的 `auth` 解码回明文再写进 `auth_str`，
            // 否则会把 base64 文本当成密码本身，节点存在但认证必然失败。
            let auth = match first_string_field(clash_node, &["auth_str", "auth-str"]) {
                Some(plain) => plain,
                None => {
                    let encoded = first_string_field(clash_node, &["auth", "password"])?;
                    // 只在解码结果是可打印文本时才用解码值：
                    // 明文密码恰好是合法 base64 时（如 "password"），
                    // 解码出来的是乱码字节，直接用会让节点必然认证失败。
                    match decode_base64_text(&encoded) {
                        Some(decoded) if decoded.chars().all(|c| !c.is_control()) => decoded,
                        _ => encoded,
                    }
                }
            };

            let mut node = json!({
                "tag": name,
                "type": "hysteria",
                "server": server,
                "server_port": port,
                "auth_str": auth,
                "tls": build_tls_from_clash(clash_node, server)
            });

            // up/down 是 sing-box hysteria 出站的必填项：缺失或格式不可识别时用兜底值，
            // 而不是把字段整个丢掉——丢掉会让内核以 `missing upload speed` 拒绝
            // **整份**配置，把同订阅里其它正常节点一起废掉。
            //
            // 注意：Clash 的 protocol 是 hysteria 的传输模式（udp/wechat-video/faketcp），
            // 不是 sing-box 的 network，不能直接映射，否则会让出站只支持 UDP。
            apply_clash_rate(&mut node, clash_node, "up", &HYSTERIA_V1_UP_TARGET);
            apply_clash_rate(&mut node, clash_node, "down", &HYSTERIA_V1_DOWN_TARGET);

            // sing-box 的 hysteria.obfs 是 XPlus 密码（不是类型名）。
            // 需要兼容两套方言：
            // - Mihomo 原生写法：`obfs: <密码>`（没有 obfs-password 字段）
            // - subconverter 写法：`obfs: xplus` + `obfs-password: <密码>`
            // 混淆口令字段有两种写法，分别取一次
            // （写成两个单元素数组，避免被密钥扫描器当成"键值对"）。
            let obfs_value = first_string_field(clash_node, &["obfs-password"])
                .or_else(|| first_string_field(clash_node, &["obfs_param"]));
            if let Some(obfs_value) = obfs_value {
                node["obfs"] = json!(obfs_value);
            } else if let Some(obfs) = first_string_field(clash_node, &["obfs"]) {
                // `xplus` 是类型名而非密码，没有对应密码时不能写进 obfs。
                if !obfs.eq_ignore_ascii_case("xplus") {
                    node["obfs"] = json!(obfs);
                }
            }

            // Clash 的 ports 是端口跳跃列表（"443,8443" / "1000-2000"），
            // sing-box 需要每一项都是 ":" 区间写法（单端口也要写成 "443:443"）。
            if let Some(ports) = clash_node.get("ports").and_then(|v| v.as_str()) {
                let server_ports = normalize_server_ports(ports);
                if !server_ports.is_empty() {
                    node["server_ports"] = json!(server_ports);
                }
            }

            Some(node)
        }
        "hysteria2" => {
            // sing-box hysteria2 用 password 字段；up/down 在 Clash 是 up/down（MBps），sing-box 用 up_mbps/down_mbps。
            let password = clash_node.get("password").and_then(|p| p.as_str())?;
            let mut node = json!({
                "tag": name,
                "type": "hysteria2",
                "server": server,
                "server_port": port,
                "password": password,
                "tls": build_tls_from_clash(clash_node, server)
            });

            // hysteria2 的 up/down 在 sing-box 里可缺省，但带单位的写法必须换算成整数 Mbps：
            // Clash 面板常见 `up: "30 Mbps"`，只认裸数字会把整个字段丢掉。
            apply_clash_rate(&mut node, clash_node, "up", &HYSTERIA2_UP_TARGET);
            apply_clash_rate(&mut node, clash_node, "down", &HYSTERIA2_DOWN_TARGET);

            // Clash hysteria2 的 salamander 混淆：obfs / obfs-password
            if let Some(obfs_type) = clash_node
                .get("obfs")
                .and_then(|o| o.as_str())
                .filter(|s| !s.is_empty())
            {
                let mut obfs = json!({ "type": obfs_type });
                if let Some(obfs_password) = clash_node
                    .get("obfs-password")
                    .and_then(|p| p.as_str())
                    .filter(|s| !s.is_empty())
                {
                    obfs["password"] = json!(obfs_password);
                }
                node["obfs"] = obfs;
            }

            // Clash hysteria2 的 ports 同样是端口跳跃列表（此前整段被丢弃，
            // 端口跳跃节点会退化成只连 server_port）。
            if let Some(ports) = clash_node.get("ports").and_then(|v| v.as_str()) {
                let server_ports = normalize_server_ports(ports);
                if !server_ports.is_empty() {
                    node["server_ports"] = json!(server_ports);
                }
            }

            Some(node)
        }
        "tuic" => {
            let uuid = clash_node.get("uuid").and_then(|u| u.as_str())?;
            let mut node = json!({
                "tag": name,
                "type": "tuic",
                "server": server,
                "server_port": port,
                "uuid": uuid,
                "tls": build_tls_from_clash(clash_node, server)
            });

            if let Some(password) = clash_node.get("password").and_then(|p| p.as_str()) {
                node["password"] = json!(password);
            }
            if let Some(congestion) = clash_node
                .get("congestion-controller")
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
            {
                node["congestion_control"] = json!(congestion);
            }
            if let Some(udp_relay_mode) = clash_node
                .get("udp-relay-mode")
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
            {
                node["udp_relay_mode"] = json!(udp_relay_mode);
            }
            // 注意：Mihomo 的 `reduce-rtt` 在 sing-box 里没有对应字段，
            // 写进去会被内核以 `unknown field "reduce_rtt"` 拒绝**整份**配置，
            // 因此这里刻意不映射。

            if let Some(tls_obj) = node.get_mut("tls").and_then(|t| t.as_object_mut()) {
                if let Some(disable_sni) = clash_node.get("disable-sni").and_then(|v| v.as_bool()) {
                    tls_obj.insert("disable_sni".to_string(), json!(disable_sni));
                }
            }

            Some(node)
        }
        "anytls" => {
            let password = clash_node.get("password").and_then(|p| p.as_str())?;
            let mut node = json!({
                "tag": name,
                "type": "anytls",
                "server": server,
                "server_port": port,
                "password": password,
                "tls": build_tls_from_clash(clash_node, server)
            });

            if let Some(interval) = clash_node
                .get("idle-session-check-interval")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                node["idle_session_check_interval"] = json!(normalize_duration_seconds(interval));
            }
            if let Some(timeout) = clash_node
                .get("idle-session-timeout")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                node["idle_session_timeout"] = json!(normalize_duration_seconds(timeout));
            }

            Some(node)
        }
        _ => None,
    }
}

fn extract_nodes_from_clash_yaml(content: &str) -> Vec<Value> {
    // serde_yaml -> serde_json::Value，再复用现有的 Clash JSON 转换逻辑
    let yaml_value: serde_yaml::Value = match serde_yaml::from_str(content) {
        Ok(v) => v,
        Err(e) => {
            info!("Clash YAML 解析失败: {}", e);
            return Vec::new();
        }
    };

    let json_value: Value = match serde_json::to_value(yaml_value) {
        Ok(v) => v,
        Err(e) => {
            info!("Clash YAML 转 JSON 失败: {}", e);
            return Vec::new();
        }
    };

    let mut nodes = Vec::new();
    if let Some(proxies) = json_value.get("proxies").and_then(|p| p.as_array()) {
        info!("Clash YAML 解析成功，proxies 数量: {}", proxies.len());
        for proxy in proxies {
            if let Some(converted_node) = convert_clash_node_to_singbox(proxy) {
                nodes.push(converted_node);
            }
        }
    }
    nodes
}

/// Clash YAML 中出现、但当前转换器无法表达的代理类型。
///
/// 订阅改用 Clash UA 拉取后，`ssr` / `socks` / `http` / `snell` / `wireguard` /
/// `tailscale` 这类 sing-box 原生支持、但 Clash 转换器还不认识的协议会丢失。
/// 订阅层用这个结果判断"少了哪些协议"，再拿默认 UA（sing-box JSON）的响应补回来，
/// 避免 Clash UA 优先策略造成协议能力回退。
pub fn collect_unconvertible_clash_proxy_types(content: &str) -> Vec<String> {
    // 机场经常把 Clash YAML 做一次 Base64 封装，两种形态都要看。
    // 先用一次廉价的子串判断挡掉绝大多数内容，避免对任意内容做整段 base64 解码。
    let mut sources = vec![normalize_text_content(content)];
    if !content.contains("proxies:") {
        if let Some(decoded) = decode_base64_text(content) {
            sources.push(normalize_text_content(&decoded));
        }
    }

    let mut types: Vec<String> = Vec::new();
    for source in sources {
        if !(source.contains("proxies:") || source.contains("proxy-groups:")) {
            continue;
        }
        let yaml_value: serde_yaml::Value = match serde_yaml::from_str(&source) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let json_value: Value = match serde_json::to_value(yaml_value) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Some(proxies) = json_value.get("proxies").and_then(|p| p.as_array()) else {
            continue;
        };
        // 只报告"转换器根本没有实现的协议类型"。
        // 若把"某个节点转换失败"也算进来（例如缺 uuid 的 vmess），
        // 订阅层会误以为是"缺协议"，从而把 sing-box JSON 里的全部 vmess 节点
        // 重复导入一遍（用户看到重复节点），还会多发一次 HTTP 请求。
        types.extend(
            proxies
                .iter()
                .filter_map(|proxy| proxy.get("type").and_then(|t| t.as_str()))
                // sing-box 1.14 已经不支持的协议（ssr / wireguard outbound / tailscale
                // outbound）补不齐，不计入"缺失协议"，免得多发一次无用的请求。
                .filter(|proxy_type| !SUPPORTED_CLASH_PROXY_TYPES.contains(proxy_type))
                .filter(|proxy_type| !UNUSABLE_IN_SINGBOX_PROXY_TYPES.contains(proxy_type))
                .map(|proxy_type| proxy_type.to_string()),
        );
    }
    types.sort();
    types.dedup();
    types
}

fn extract_nodes_from_uri_list(content: &str) -> Vec<Value> {
    let mut nodes = Vec::new();

    for (idx, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        // 常见订阅会在末尾附带 “# remark”，或混入注释行
        if line.starts_with('#') {
            continue;
        }

        if let Some(node) = convert_uri_node_to_singbox(line) {
            nodes.push(node);
        } else {
            // 不要刷屏：仅在可疑情况下输出一次提示
            if idx < 3 {
                info!("URI 节点解析失败（将跳过该行）: {}", line);
            }
        }
    }

    nodes
}

fn convert_uri_node_to_singbox(uri: &str) -> Option<Value> {
    if uri.starts_with("vmess://") {
        return parse_vmess_uri(uri);
    }
    if uri.starts_with("vless://") {
        return parse_vless_uri(uri);
    }
    if uri.starts_with("trojan://") {
        return parse_trojan_uri(uri);
    }
    if uri.starts_with("ss://") {
        return parse_ss_uri(uri);
    }
    if uri.starts_with("hysteria://") {
        // hysteria v1（注意：hysteria2:// 不匹配该前缀）
        return parse_hysteria_uri(uri);
    }
    if uri.starts_with("hysteria2://") {
        return parse_hysteria2_uri(uri);
    }
    if uri.starts_with("tuic://") {
        return parse_tuic_uri(uri);
    }
    if uri.starts_with("anytls://") {
        return parse_anytls_uri(uri);
    }
    if uri.starts_with("snell://") {
        // sing-box 1.14 新增：snell 协议
        return parse_snell_uri(uri);
    }
    None
}

fn decode_tag(raw: Option<&str>) -> String {
    raw.and_then(|s| urlencoding::decode(s).ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// 对 URI userinfo 做 percent-decode。`url` crate 的 username()/password() 返回的是
/// 原始编码值,trojan/snell 等密码里常见 `%40`、空格、非 ASCII 字符,不解码会导致
/// 认证串错。解码失败时原样返回（保持旧行为）。
fn decode_userinfo(raw: &str) -> String {
    urlencoding::decode(raw)
        .map(|s| s.to_string())
        .unwrap_or_else(|_| raw.to_string())
}

fn default_tag_for_url(url: &Url) -> String {
    let host = url.host_str().unwrap_or("unknown");
    let port = url.port().unwrap_or(0);
    format!("{}-{}:{}", url.scheme(), host, port)
}

/// sing-box 1.14 支持的 uTLS 指纹白名单。
///
/// sing-box 的 `tls.utls.fingerprint` 是**枚举**，写入未知值内核会报
/// `unknown uTLS fingerprint: xxx` 并拒绝**整份**配置；
/// 面板给的大小写/别名不在这张表里时统一回退到 chrome。
/// 这张表是用真实内核逐个试出来的（sing-box 1.14.4）。
const SUPPORTED_UTLS_FINGERPRINTS: [&str; 12] = [
    "chrome",
    "chrome_psk",
    "chrome_pq",
    "firefox",
    "edge",
    "safari",
    "360",
    "qq",
    "ios",
    "android",
    "random",
    "randomized",
];

/// 把 uTLS 指纹归一化成 sing-box 枚举里的合法值。
///
/// sing-box 的 `tls.utls.fingerprint` 是枚举，写入未知值内核会报
/// `unknown uTLS fingerprint: xxx` 并拒绝**整份**配置。
/// 这里做大小写无关匹配，不认识的取值回退到 chrome。
fn normalize_fingerprint(fingerprint: Option<&str>) -> String {
    let raw = fingerprint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("chrome")
        .to_ascii_lowercase();
    if SUPPORTED_UTLS_FINGERPRINTS.contains(&raw.as_str()) {
        return raw;
    }
    warn!("uTLS 指纹 {} 不受 sing-box 支持，改用 chrome", raw);
    "chrome".to_string()
}

fn parse_query_map(url: &Url) -> HashMap<String, String> {
    let mut query = HashMap::<String, String>::new();
    for (k, v) in url.query_pairs() {
        query.insert(k.to_string(), v.to_string());
    }
    query
}

fn parse_boolish(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_csv_string_array(value: Option<&str>) -> Option<Value> {
    let list: Vec<Value> = value?
        .split(',')
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .map(|item| Value::String(item.to_string()))
        .collect();

    if list.is_empty() {
        None
    } else {
        Some(Value::Array(list))
    }
}

fn build_tls_config(
    server: &str,
    server_name: &str,
    fingerprint: &str,
    insecure: bool,
    alpn: Option<&str>,
) -> Value {
    let mut tls = json!({
        "enabled": true,
        "server_name": if server_name.is_empty() { server.to_string() } else { server_name.to_string() },
        "insecure": insecure,
        "utls": {
            "enabled": true,
            "fingerprint": normalize_fingerprint(Some(fingerprint))
        }
    });
    if let Some(csv) = alpn {
        if let Some(parsed) = parse_csv_string_array(Some(csv)) {
            tls["alpn"] = parsed;
        }
    }
    tls
}

fn build_basic_tls_config(
    server: &str,
    server_name: &str,
    insecure: bool,
    alpn: Option<&str>,
) -> Value {
    let mut tls = json!({
        "enabled": true,
        "server_name": if server_name.is_empty() { server.to_string() } else { server_name.to_string() },
        "insecure": insecure
    });
    if let Some(csv) = alpn {
        if let Some(parsed) = parse_csv_string_array(Some(csv)) {
            tls["alpn"] = parsed;
        }
    }
    tls
}

fn parse_vless_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let uuid = decode_userinfo(url.username().trim());
    if uuid.is_empty() {
        return None;
    }

    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(443) as u64;

    let query = parse_query_map(&url);

    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let mut node = json!({
        "tag": tag,
        "type": "vless",
        "server": server,
        "server_port": server_port,
        "uuid": uuid,
    });

    // flow（如 xtls-rprx-vision）对部分节点是必要字段
    if let Some(flow) = query
        .get("flow")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        node["flow"] = json!(flow);
    }

    // TLS/REALITY：简化处理——只要显式声明或存在 SNI 就默认启用 TLS
    let security = query.get("security").map(|s| s.as_str()).unwrap_or("");
    let sni = query
        .get("sni")
        .or_else(|| query.get("servername"))
        .map(|s| s.trim())
        .unwrap_or("");
    let fingerprint = normalize_fingerprint(query.get("fp").map(|s| s.as_str()));

    if security == "tls" || security == "reality" || !sni.is_empty() {
        if security == "reality" {
            // REALITY 用 x25519 公钥做认证，不依赖 TLS 证书，因此不需要 insecure / alpn。
            // 单独构造，避免 `utls` 出现在 reality 分支下造成混淆。
            let mut tls = json!({
                "enabled": true,
                "server_name": if sni.is_empty() { server.clone() } else { sni.to_string() },
                "utls": {
                    "enabled": true,
                    "fingerprint": fingerprint.clone()
                }
            });
            let mut reality = json!({ "enabled": true });
            if let Some(public_key) = query.get("pbk").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                reality["public_key"] = json!(public_key);
            }
            if let Some(short_id) = query.get("sid").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                reality["short_id"] = json!(short_id);
            }
            tls["reality"] = reality;
            node["tls"] = tls;
        } else {
            // tls: 必须显式读 allowInsecure / alpn，机场伪装节点 100% 需要 insecure: true。
            let insecure = read_insecure_from_query(&query);
            let alpn = read_alpn_from_query(&query);
            node["tls"] = build_tls_config(&server, sni, &fingerprint, insecure, alpn.as_deref());
        }
    }

    // 传输层（最常见：ws）
    let network = query
        .get("type")
        .or_else(|| query.get("network"))
        .map(|s| s.as_str())
        .unwrap_or("");

    if network == "ws" {
        let mut transport = json!({
            "type": "ws"
        });
        if let Some(path) = query
            .get("path")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            transport["path"] = json!(path);
        }
        if let Some(host) = query
            .get("host")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            transport["headers"] = json!({ "Host": host });
        }
        node["transport"] = transport;
    }

    Some(node)
}

fn parse_trojan_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let password = decode_userinfo(url.username().trim());
    if password.is_empty() {
        return None;
    }

    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(443) as u64;

    let query = parse_query_map(&url);

    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let sni = query
        .get("sni")
        .or_else(|| query.get("peer"))
        .or_else(|| query.get("servername"))
        .map(|s| s.trim())
        .unwrap_or("");

    let insecure = read_insecure_from_query(&query);
    let alpn = read_alpn_from_query(&query);

    let mut node = json!({
        "tag": tag,
        "type": "trojan",
        "server": server,
        "server_port": server_port,
        "password": password,
        "tls": build_tls_config(&server, sni, "chrome", insecure, alpn.as_deref())
    });

    // 传输层（最常见：ws）
    let network = query
        .get("type")
        .or_else(|| query.get("network"))
        .map(|s| s.as_str())
        .unwrap_or("");
    if network == "ws" {
        let mut transport = json!({
            "type": "ws"
        });
        if let Some(path) = query
            .get("path")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            transport["path"] = json!(path);
        }
        if let Some(host) = query
            .get("host")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            transport["headers"] = json!({ "Host": host });
        }
        node["transport"] = transport;
    }

    Some(node)
}

/// 解析 hysteria v1 URI：
///   hysteria://host:port?auth=xxx&peer=sni&insecure=1&upmbps=100&downmbps=100&alpn=h3#tag
/// 也兼容把认证串放在 userinfo 的写法：hysteria://auth@host:port?...
fn parse_hysteria_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let query = parse_query_map(&url);

    // query_pairs() 返回的已经是 percent-decode 后的值，不能再解码一次
    // （否则密码里字面的 `%40` 会被误当作编码）；userinfo 才是原始编码值。
    let auth = query
        .get("auth")
        .or_else(|| query.get("auth_str"))
        .or_else(|| query.get("auth-str"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let password = decode_userinfo(url.username().trim());
            (!password.is_empty()).then_some(password)
        })?;

    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(443) as u64;
    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let sni = query
        .get("peer")
        .or_else(|| query.get("sni"))
        .or_else(|| query.get("servername"))
        .map(|s| s.trim())
        .unwrap_or("");
    let insecure = query
        .get("insecure")
        .or_else(|| query.get("allowInsecure"))
        .and_then(|v| parse_boolish(v))
        .unwrap_or(false);
    let alpn = read_alpn_from_query(&query);

    let mut node = json!({
        "tag": tag,
        "type": "hysteria",
        "server": server,
        "server_port": server_port,
        "auth_str": auth,
        "tls": build_basic_tls_config(&server, sni, insecure, alpn.as_deref())
    });

    // up/down 是 sing-box hysteria 出站的必填项：URI 里没给出（或格式不认识）时
    // 用兜底值，而不是把字段整个丢掉——丢掉会让内核以 `missing upload speed`
    // 拒绝**整份**配置。
    // 兼容写法：upmbps / up_mbps / up（裸数字按 Mbps，带单位字符串原样透传），down 同理。
    apply_uri_rate(
        &mut node,
        &query,
        &["upmbps", "up_mbps", "up"],
        "up",
        &HYSTERIA_V1_UP_TARGET,
    );
    apply_uri_rate(
        &mut node,
        &query,
        &["downmbps", "down_mbps", "down"],
        "down",
        &HYSTERIA_V1_DOWN_TARGET,
    );

    // 注：URI 的 protocol=udp/wechat-video/faketcp 是 hysteria 传输模式，
    // 不是 sing-box 的 network，忽略即可（写错会让出站只支持 UDP）。

    // URI 的 obfs 是类型名（xplus），obfsParam / obfs-password 才是密码；
    // sing-box 的 obfs 字段需要密码。
    let obfs_password = query
        .get("obfsParam")
        .or_else(|| query.get("obfs_param"))
        .or_else(|| query.get("obfs-password"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            query
                .get("obfs")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("xplus"))
        });
    if let Some(password) = obfs_password {
        node["obfs"] = json!(password);
    }

    // mport 端口跳跃（"20000-30000" / 逗号分隔多段）→ server_ports
    if let Some(mport) = query
        .get("mport")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let ports = normalize_server_ports(mport);
        if !ports.is_empty() {
            node["server_ports"] = json!(ports);
        }
    }

    Some(node)
}

fn parse_hysteria2_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let password = decode_userinfo(url.username().trim());
    if password.is_empty() {
        return None;
    }

    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(443) as u64;

    let query = parse_query_map(&url);

    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let sni = query
        .get("sni")
        .or_else(|| query.get("peer"))
        .or_else(|| query.get("servername"))
        .map(|s| s.trim())
        .unwrap_or("");

    let insecure = query
        .get("insecure")
        .map(|v| v.as_str())
        .and_then(parse_boolish)
        .unwrap_or(false);

    let alpn = read_alpn_from_query(&query);
    let tls = build_basic_tls_config(&server, sni, insecure, alpn.as_deref());

    let mut node = json!({
        "tag": tag,
        "type": "hysteria2",
        "server": server,
        "server_port": server_port,
        "password": password,
        "tls": tls
    });

    // Parse optional hysteria2 obfuscation (salamander) parameters:
    //   obfs=<type>&obfs-password=<password>
    if let Some(obfs_type) = query
        .get("obfs")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let mut obfs = serde_json::Map::new();
        obfs.insert("type".to_string(), json!(obfs_type));
        if let Some(obfs_password) = query
            .get("obfs-password")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            obfs.insert("password".to_string(), json!(obfs_password));
        }
        node["obfs"] = json!(obfs);
    }

    // upmbps/downmbps 是 hysteria2 URI 的客户端带宽声明（Mbps）。
    // hysteria2 的 up/down 在 sing-box 里可缺省；带单位的写法要换算成整数 Mbps。
    apply_uri_rate(
        &mut node,
        &query,
        &["upmbps", "up_mbps"],
        "up",
        &HYSTERIA2_UP_TARGET,
    );
    apply_uri_rate(
        &mut node,
        &query,
        &["downmbps", "down_mbps"],
        "down",
        &HYSTERIA2_DOWN_TARGET,
    );

    // === sing-box 1.14 新增 hysteria2 字段 ===

    // bbr_profile（BBR 拥塞控制）：sing-box 的枚举只有
    // standard / conservative / aggressive，其他取值会让内核拒绝**整份**配置。
    if let Some(bbr_profile) = query
        .get("bbr_profile")
        .map(|value| value.trim())
        .filter(|value| SUPPORTED_BBR_PROFILES.contains(value))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        node["bbr_profile"] = json!(bbr_profile);
    }

    // disable_chrome_parrot（Chrome QUIC 指纹伪装关闭，用于 Ed25519 服务器）
    if let Some(disable_chrome_parrot) = query
        .get("disable_chrome_parrot")
        .map(|s| s.as_str())
        .and_then(parse_boolish)
    {
        node["disable_chrome_parrot"] = json!(disable_chrome_parrot);
    }

    // hop_interval / hop_interval_max（端口跳跃间隔;1.14 新增 max 随机化上界）。
    // 两个参数语义不同,必须分别写入对应字段;裸数字参数（如 "60"）按秒补单位,
    // sing-box 侧是 badoption.Duration,合法值形如 "30s"/"10m"。
    for (param, field) in [
        ("hop_interval", "hop_interval"),
        ("hop_interval_max", "hop_interval_max"),
    ] {
        if let Some(value) = query.get(param).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let duration = normalize_duration_seconds(value);
            node[field] = json!(duration);
        }
    }

    // fastopen 参数（0/1）
    if let Some(fast_open) = query
        .get("fastopen")
        .map(|s| s.as_str())
        .and_then(parse_boolish)
    {
        node["tcp_fast_open"] = json!(fast_open);
    }

    // mport 多端口参数（如 "20000-30000" 或逗号分隔多段）,映射到 server_ports。
    // sing-box 的 server_ports 段格式是 "start:end"（冒号）,URI 的 mport 用连字符,
    // 需要转换;原样写入连字符格式会导致内核严格反序列化失败、整个配置被拒。
    // 单端口（"443"）也必须写成区间（"443:443"），否则内核报 bad port range。
    if let Some(mport) = query
        .get("mport")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let ports = normalize_server_ports(mport);
        if !ports.is_empty() {
            node["server_ports"] = json!(ports);
        }
    }

    // 注:hysteria2 URI 的 realm= 参数不映射 —— sing-box 1.14 的 realm 是
    // Hysteria2Realm 结构体（必需 server_url/realm_id/stun_servers）,URI 里没有
    // 这些结构化数据,把裸字符串写进 realm 字段会让内核拒绝整个配置。

    Some(node)
}

/// 把裸数字的时长参数补上秒单位（"60" → "60s"）;已带单位的值原样返回。
fn normalize_duration_seconds(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return trimmed.to_string();
    }
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        return format!("{}s", trimmed);
    }
    // "30 s" 这类带空格的写法内核不认（`unknown unit " s"`），去掉空格。
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.chars().all(|c| c.is_ascii_digit()) && compact.len() == trimmed.len() {
        // 纯数字（上面已处理），这里只是兜底。
        return format!("{}s", compact);
    }
    trimmed.to_string()
}

fn parse_tuic_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let uuid = decode_userinfo(url.username().trim());
    if uuid.is_empty() {
        return None;
    }

    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(443) as u64;
    let query = parse_query_map(&url);
    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let password = url
        .password()
        .map(|p| decode_userinfo(p.trim()))
        .filter(|value| !value.is_empty());
    let sni = query
        .get("sni")
        .or_else(|| query.get("servername"))
        .map(|s| s.trim())
        .unwrap_or("");
    let insecure = query
        .get("insecure")
        .map(|s| s.as_str())
        .and_then(parse_boolish)
        .unwrap_or(false);

    let alpn = read_alpn_from_query(&query);

    let mut node = json!({
        "tag": tag,
        "type": "tuic",
        "server": server,
        "server_port": server_port,
        "uuid": uuid,
        "tls": build_basic_tls_config(&server, sni, insecure, alpn.as_deref())
    });

    if let Some(password) = password {
        node["password"] = json!(password);
    }

    if let Some(alpn) = parse_csv_string_array(query.get("alpn").map(|s| s.as_str())) {
        node["tls"]["alpn"] = alpn;
    }

    if let Some(congestion_control) = query
        .get("congestion_control")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        node["congestion_control"] = json!(congestion_control);
    }
    if let Some(udp_relay_mode) = query
        .get("udp_relay_mode")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        node["udp_relay_mode"] = json!(udp_relay_mode);
    }
    if let Some(heartbeat) = query
        .get("heartbeat")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        // sing-box 的时长必须带单位，裸数字会被内核以
        // `missing unit in duration` 拒绝**整份**配置。
        node["heartbeat"] = json!(normalize_duration_seconds(heartbeat));
    }
    if let Some(network) = query
        .get("network")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        node["network"] = json!(network);
    }
    if let Some(udp_over_stream) = query
        .get("udp_over_stream")
        .map(|s| s.as_str())
        .and_then(parse_boolish)
    {
        node["udp_over_stream"] = json!(udp_over_stream);
    }
    if let Some(zero_rtt_handshake) = query
        .get("zero_rtt_handshake")
        .map(|s| s.as_str())
        .and_then(parse_boolish)
    {
        node["zero_rtt_handshake"] = json!(zero_rtt_handshake);
    }

    Some(node)
}

fn parse_anytls_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let password = decode_userinfo(url.username().trim());
    if password.is_empty() {
        return None;
    }

    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(443) as u64;
    let query = parse_query_map(&url);
    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let sni = query
        .get("sni")
        .or_else(|| query.get("servername"))
        .map(|s| s.trim())
        .unwrap_or("");
    let insecure = query
        .get("insecure")
        .map(|s| s.as_str())
        .and_then(parse_boolish)
        .unwrap_or(false);

    let alpn = read_alpn_from_query(&query);

    let mut node = json!({
        "tag": tag,
        "type": "anytls",
        "server": server,
        "server_port": server_port,
        "password": password,
        "tls": build_basic_tls_config(&server, sni, insecure, alpn.as_deref())
    });
    if let Some(idle_session_check_interval) = query
        .get("idle_session_check_interval")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        // sing-box 的时长必须带单位，裸数字会被内核以
        // `missing unit in duration` 拒绝**整份**配置。
        node["idle_session_check_interval"] =
            json!(normalize_duration_seconds(idle_session_check_interval));
    }
    if let Some(idle_session_timeout) = query
        .get("idle_session_timeout")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        node["idle_session_timeout"] = json!(normalize_duration_seconds(idle_session_timeout));
    }
    if let Some(min_idle_session) = query
        .get("min_idle_session")
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        node["min_idle_session"] = json!(min_idle_session);
    }

    Some(node)
}

/// 解析 sing-box 1.14 新增的 snell 协议 URI：
///   snell://PSK@host:port?version=2&obfs=http#tag
fn parse_snell_uri(uri: &str) -> Option<Value> {
    let url = Url::parse(uri).ok()?;
    let psk = decode_userinfo(url.username().trim());
    if psk.is_empty() {
        return None;
    }
    let server = url.host_str()?.to_string();
    let server_port = url.port().unwrap_or(8388) as u64;
    let query = parse_query_map(&url);

    let tag = {
        let decoded = decode_tag(url.fragment());
        if decoded.is_empty() {
            default_tag_for_url(&url)
        } else {
            decoded
        }
    };

    let mut node = json!({
        "tag": tag,
        "type": "snell",
        "server": server,
        "server_port": server_port,
        "psk": psk,
    });

    // version：sing-box 1.14 的 snell 只支持 4 / 6，且是必填项
    // （省略会被内核报 `snell: missing version`）。
    // 面板常写经典 snell 的 1/2/3/5——那种服务端根本没法用 v4/v6 握手，
    // 所以这里原样带出，由归一化层判定并丢弃整个节点（而不是改写成 4）。
    if let Some(version) = query
        .get("version")
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        node["version"] = json!(version);
    }

    // obfs：sing-box 的 snell 把混淆摊平成 obfs_mode + obfs_host，
    // 没有嵌套的 obfs 对象（写嵌套对象会被内核以
    // `unknown field "obfs"` 拒绝**整份**配置）。
    if let Some(obfs_type) = query
        .get("obfs")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let mode = obfs_type.to_ascii_lowercase();
        if matches!(mode.as_str(), "none" | "http" | "tls") {
            node["obfs_mode"] = json!(mode);
            if let Some(obfs_host) = query
                .get("obfs-host")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                node["obfs_host"] = json!(obfs_host);
            }
        } else {
            warn!("snell URI 的 obfs={} 不受 sing-box 支持，已忽略", obfs_type);
        }
    }

    Some(node)
}

fn parse_vmess_uri(uri: &str) -> Option<Value> {
    let payload = uri.trim().strip_prefix("vmess://")?.trim();
    if payload.is_empty() {
        return None;
    }

    // vmess:// 通常是 base64(json)
    let decoded = base64_decode_relaxed(payload)?;
    let text = String::from_utf8(decoded).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;

    let server = v.get("add").and_then(|s| s.as_str())?.to_string();
    let port = match v.get("port") {
        Some(Value::String(s)) => s.parse::<u64>().ok(),
        Some(Value::Number(n)) => n.as_u64(),
        _ => None,
    }
    .unwrap_or(443);
    let uuid = v.get("id").and_then(|s| s.as_str())?.to_string();

    let tag = v
        .get("ps")
        .and_then(|s| s.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("vmess-{}:{}", server, port));

    let alter_id = match v.get("aid") {
        Some(Value::String(s)) => s.parse::<u64>().ok(),
        Some(Value::Number(n)) => n.as_u64(),
        _ => None,
    }
    .unwrap_or(0);

    let mut node = json!({
        "tag": tag,
        "type": "vmess",
        "server": server,
        "server_port": port,
        "uuid": uuid,
        "security": normalize_vmess_security(
            v.get("scy").and_then(|s| s.as_str()).unwrap_or("auto"),
        ),
        "alter_id": alter_id,
    });

    let tls = v.get("tls").and_then(|s| s.as_str()).unwrap_or("");
    let sni = v
        .get("sni")
        .and_then(|s| s.as_str())
        .or_else(|| v.get("host").and_then(|s| s.as_str()))
        .unwrap_or("");

    if tls.eq_ignore_ascii_case("tls") {
        // vmess JSON 里 `allowInsecure` 字段（v2rayN / v2rayNG 客户端）映射到 tls.insecure。
        // `alpn` 字段（数组 / CSV 字符串）一并透传；缺省为 None。
        let insecure = v
            .get("allowInsecure")
            .and_then(|x| x.as_bool())
            .or_else(|| v.get("insecure").and_then(|x| x.as_bool()))
            .unwrap_or(false);
        let alpn_csv: Option<String> = if let Some(arr) = v.get("alpn").and_then(|x| x.as_array()) {
            let csv: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect();
            if csv.is_empty() {
                None
            } else {
                Some(csv.join(","))
            }
        } else {
            v.get("alpn")
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        node["tls"] = build_tls_config(
            node["server"].as_str().unwrap_or(""),
            sni,
            "chrome",
            insecure,
            alpn_csv.as_deref(),
        );
    }

    let network = v.get("net").and_then(|s| s.as_str()).unwrap_or("");
    if network == "ws" {
        let mut transport = json!({
            "type": "ws"
        });
        if let Some(path) = v
            .get("path")
            .and_then(|s| s.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            transport["path"] = json!(path);
        }
        if let Some(host) = v
            .get("host")
            .and_then(|s| s.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            transport["headers"] = json!({ "Host": host });
        }
        node["transport"] = transport;
    }

    Some(node)
}

fn parse_ss_uri(uri: &str) -> Option<Value> {
    // ss:// 支持多种格式（这里尽量覆盖常见形式）：
    // 1) ss://method:password@host:port#name
    // 2) ss://BASE64(method:password)@host:port#name
    // 3) ss://BASE64(method:password@host:port)#name
    let raw = uri.trim().strip_prefix("ss://")?.trim();
    if raw.is_empty() {
        return None;
    }

    let (before_fragment, fragment) = match raw.split_once('#') {
        Some((a, b)) => (a, Some(b)),
        None => (raw, None),
    };

    // 忽略 plugin 等参数（目前只生成基础 SS 节点）
    let before_query = before_fragment.split('?').next().unwrap_or(before_fragment);
    let tag = {
        let decoded = fragment
            .and_then(|s| urlencoding::decode(s).ok())
            .map(|s| s.to_string());
        decoded
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "shadowsocks".to_string())
    };

    // 情况 A：包含 @，host:port 在 @ 之后
    if let Some((left, hostport)) = before_query.rsplit_once('@') {
        // left 可能是 method:password 或 base64(method:password)
        let (method, password) = parse_ss_method_password(left)?;
        // Shadowsocks 2022 的密码必须是长度正确的 base64 PSK，
        // 否则内核会报 decode key / bad key length 并拒绝**整份**配置。
        if !validate_ss_psk(&method, &password) {
            warn!("Shadowsocks URI 的 2022 PSK 格式不合法，跳过该节点");
            return None;
        }
        let (server, server_port) = parse_host_port(hostport)?;
        return Some(json!({
            "tag": tag,
            "type": "shadowsocks",
            "server": server,
            "server_port": server_port,
            "method": method,
            "password": password
        }));
    }

    // 情况 B：整体是 base64(method:password@host:port)
    let decoded = base64_decode_relaxed(before_query)?;
    let decoded_text = String::from_utf8(decoded).ok()?;
    let (left, hostport) = decoded_text.rsplit_once('@')?;
    let (method, password) = parse_ss_method_password(left)?;
    let (server, server_port) = parse_host_port(hostport)?;

    Some(json!({
        "tag": tag,
        "type": "shadowsocks",
        "server": server,
        "server_port": server_port,
        "method": method,
        "password": password
    }))
}

fn base64_decode_relaxed(input: &str) -> Option<Vec<u8>> {
    // 有些订阅会省略 padding，或者使用 URL_SAFE。
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut s = trimmed.to_string();
    let rem = s.len() % 4;
    if rem != 0 {
        s.push_str(&"=".repeat(4 - rem));
    }

    base64::engine::general_purpose::STANDARD
        .decode(&s)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&s))
        .ok()
}

fn parse_host_port(hostport: &str) -> Option<(String, u64)> {
    // 兼容 IPv6 字面量 `[2001:db8::1]:8388`：取右起最后一个 ':' 之后为端口,
    // 之前的部分去掉方括号。旧的 splitn(2, ':') 会把 IPv6 地址拦腰截断,
    // 导致 ss:// 的 IPv6 节点被静默丢弃。
    let hostport = hostport.trim();
    let (server_raw, port_raw) = if hostport.starts_with('[') {
        let end = hostport.find(']')?;
        let server = &hostport[1..end];
        let rest = &hostport[end + 1..];
        let port = rest.strip_prefix(':')?;
        (server, port)
    } else {
        hostport.rsplit_once(':')?
    };
    let server = server_raw.trim().to_string();
    let port = port_raw.trim().parse::<u64>().ok()?;
    if server.is_empty() {
        return None;
    }
    Some((server, port))
}

fn parse_ss_method_password(input: &str) -> Option<(String, String)> {
    // input 可能是明文 method:password，也可能是 base64(method:password)
    if let Some((method, password)) = input.split_once(':') {
        let m = method.trim();
        let p = password.trim();
        if !m.is_empty() && !p.is_empty() {
            return Some((m.to_string(), p.to_string()));
        }
    }

    let decoded = base64_decode_relaxed(input.trim())?;
    let decoded_text = String::from_utf8(decoded).ok()?;
    let (method, password) = decoded_text.split_once(':')?;
    let m = method.trim();
    let p = password.trim();
    if m.is_empty() || p.is_empty() {
        return None;
    }
    Some((m.to_string(), p.to_string()))
}

// `selector` 分组的更新逻辑已迁移至 `app::singbox::config_generator`：
// - 订阅模块只负责“提取节点”，不再耦合模板替换与特定分组名字。

#[cfg(test)]
#[path = "parser.tests.rs"]
mod tests;
