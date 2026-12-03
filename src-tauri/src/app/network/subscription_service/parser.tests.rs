use super::extract_nodes_from_subscription;

#[test]
fn parse_uri_list_vless_trojan() {
    let content = r#"
trojan://password@example.com:443?allowInsecure=1&type=ws&sni=example.com#Trojan%20Node
vless://26a1d547-b031-4139-9fc5-6671e1d0408a@example.com:443?type=tcp&encryption=none&security=tls&flow=xtls-rprx-vision&sni=example.com#VLESS%20Node
"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "trojan");
    assert_eq!(nodes[1]["type"].as_str().unwrap(), "vless");
}

#[test]
fn parse_vless_reality_uri_preserves_reality_fields() {
    let content = "vless://26a1d547-b031-4139-9fc5-6671e1d0408a@example.com:443?type=tcp&encryption=none&security=reality&pbk=ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE&sid=0011223344556677&fp=firefox&sni=www.example.com&flow=xtls-rprx-vision#VLESS%20Reality";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "vless");
    assert_eq!(nodes[0]["flow"].as_str().unwrap(), "xtls-rprx-vision");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "www.example.com"
    );
    assert_eq!(
        nodes[0]["tls"]["utls"]["fingerprint"].as_str().unwrap(),
        "firefox"
    );
    assert!(nodes[0]["tls"]["reality"]["enabled"].as_bool().unwrap());
    assert_eq!(
        nodes[0]["tls"]["reality"]["public_key"].as_str().unwrap(),
        "ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE"
    );
    assert_eq!(
        nodes[0]["tls"]["reality"]["short_id"].as_str().unwrap(),
        "0011223344556677"
    );
}

#[test]
fn parse_vless_reality_uri_defaults_fingerprint_to_chrome() {
    let content = "vless://26a1d547-b031-4139-9fc5-6671e1d0408a@example.com:443?type=tcp&encryption=none&security=reality&pbk=ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE&sid=0011223344556677&sni=www.example.com#VLESS%20Reality";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 1);
    assert_eq!(
        nodes[0]["tls"]["utls"]["fingerprint"].as_str().unwrap(),
        "chrome"
    );
    assert_eq!(
        nodes[0]["tls"]["reality"]["public_key"].as_str().unwrap(),
        "ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE"
    );
    assert_eq!(
        nodes[0]["tls"]["reality"]["short_id"].as_str().unwrap(),
        "0011223344556677"
    );
}

#[test]
fn parse_clash_yaml_ss() {
    let yaml = r#"
proxies:
  - name: "ss-test"
    type: ss
    server: 1.1.1.1
    port: 8388
    cipher: aes-128-gcm
    password: "pass"
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "shadowsocks");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "ss-test");
}

#[test]
fn parse_uri_list_hysteria2() {
    let content =
        "hysteria2://password@example.com:443?peer=example.com&insecure=1&alpn=h3#Hysteria2";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria2");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "Hysteria2");
}

#[test]
fn parse_uri_list_hysteria2_with_obfs() {
    let content = concat!(
        "hysteria2://password123@example.com:443",
        "?obfs=salamander&obfs-password=obfs-secret",
        "&sni=example.com&alpn=h3,h2,http/1.1",
        "&insecure=0&upmbps=100&downmbps=200",
        "&fastopen=1&mport=443,8443#hy2-obfs"
    );
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria2");
    assert_eq!(nodes[0]["password"].as_str().unwrap(), "password123");
    assert_eq!(nodes[0]["server"].as_str().unwrap(), "example.com");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 443);
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "example.com"
    );
    assert_eq!(nodes[0]["tls"]["alpn"][0].as_str().unwrap(), "h3");
    assert_eq!(nodes[0]["obfs"]["type"].as_str().unwrap(), "salamander");
    assert_eq!(
        nodes[0]["obfs"]["password"].as_str().unwrap(),
        "obfs-secret"
    );
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 100);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
    assert!(nodes[0]["tcp_fast_open"].as_bool().unwrap());
    // sing-box 的 server_ports 每项都必须是 "start:end" 区间（单端口也要写成 "443:443"），
    // 否则内核报 bad port range 并拒绝整份配置。
    assert_eq!(nodes[0]["server_ports"][0].as_str().unwrap(), "443:443");
    assert_eq!(nodes[0]["server_ports"][1].as_str().unwrap(), "8443:8443");
}

#[test]
fn parse_uri_list_tuic_basic() {
    let content = "tuic://2DD61D93-75D8-4DA4-AC0E-6AECE7EAC365:hello@example.com:10443#TUIC";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "tuic");
    assert_eq!(nodes[0]["server"].as_str().unwrap(), "example.com");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 10443);
    assert_eq!(
        nodes[0]["uuid"].as_str().unwrap(),
        "2DD61D93-75D8-4DA4-AC0E-6AECE7EAC365"
    );
    assert_eq!(nodes[0]["password"].as_str().unwrap(), "hello");
    assert!(nodes[0]["tls"]["enabled"].as_bool().unwrap());
}

#[test]
fn parse_uri_list_tuic_with_options() {
    let content = concat!(
        "tuic://2DD61D93-75D8-4DA4-AC0E-6AECE7EAC365:hello@example.com:10443",
        "?congestion_control=bbr",
        "&udp_relay_mode=native",
        "&udp_over_stream=1",
        "&zero_rtt_handshake=true",
        "&heartbeat=10s",
        "&network=tcp",
        "&alpn=h3,hq-29",
        "&sni=edge.example.com",
        "&insecure=1",
        "#TUIC%20Advanced"
    );
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "TUIC Advanced");
    assert_eq!(nodes[0]["congestion_control"].as_str().unwrap(), "bbr");
    assert_eq!(nodes[0]["udp_relay_mode"].as_str().unwrap(), "native");
    assert!(nodes[0]["udp_over_stream"].as_bool().unwrap());
    assert!(nodes[0]["zero_rtt_handshake"].as_bool().unwrap());
    assert_eq!(nodes[0]["heartbeat"].as_str().unwrap(), "10s");
    assert_eq!(nodes[0]["network"].as_str().unwrap(), "tcp");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "edge.example.com"
    );
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert_eq!(nodes[0]["tls"]["alpn"][0].as_str().unwrap(), "h3");
    assert_eq!(nodes[0]["tls"]["alpn"][1].as_str().unwrap(), "hq-29");
}

#[test]
fn parse_uri_list_anytls_basic() {
    let content = "anytls://secret@example.com:443?sni=cdn.example.com#AnyTLS";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "anytls");
    assert_eq!(nodes[0]["server"].as_str().unwrap(), "example.com");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 443);
    assert_eq!(nodes[0]["password"].as_str().unwrap(), "secret");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "cdn.example.com"
    );
}

#[test]
fn parse_uri_list_anytls_with_idle_options() {
    let content = concat!(
        "anytls://secret@example.com:8443",
        "?sni=cdn.example.com",
        "&alpn=h2,http/1.1",
        "&insecure=true",
        "&idle_session_check_interval=45s",
        "&idle_session_timeout=90s",
        "&min_idle_session=5"
    );
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "anytls-example.com:8443");
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert_eq!(nodes[0]["tls"]["alpn"][0].as_str().unwrap(), "h2");
    assert_eq!(nodes[0]["tls"]["alpn"][1].as_str().unwrap(), "http/1.1");
    assert_eq!(
        nodes[0]["idle_session_check_interval"].as_str().unwrap(),
        "45s"
    );
    assert_eq!(nodes[0]["idle_session_timeout"].as_str().unwrap(), "90s");
    assert_eq!(nodes[0]["min_idle_session"].as_u64().unwrap(), 5);
}

#[test]
fn extract_json_outbounds_should_include_tuic_and_anytls() {
    let content = r#"{
  "outbounds": [
    {
      "type": "tuic",
      "tag": "tuic-node",
      "server": "tuic.example.com",
      "server_port": 10443,
      "uuid": "2DD61D93-75D8-4DA4-AC0E-6AECE7EAC365",
      "password": "hello",
      "tls": {
        "enabled": true
      }
    },
    {
      "type": "anytls",
      "tag": "anytls-node",
      "server": "anytls.example.com",
      "server_port": 443,
      "password": "secret",
      "tls": {
        "enabled": true
      }
    }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "tuic");
    assert_eq!(nodes[1]["type"].as_str().unwrap(), "anytls");
}

#[test]
fn mixed_uri_list_should_parse_old_and_new_protocols() {
    let content = r#"
vless://26a1d547-b031-4139-9fc5-6671e1d0408a@example.com:443?security=tls&sni=example.com#VLESS
tuic://2DD61D93-75D8-4DA4-AC0E-6AECE7EAC365:hello@tuic.example.com:10443#TUIC
anytls://secret@anytls.example.com:443?sni=cdn.example.com#AnyTLS
hysteria2://password@hy2.example.com:443?peer=example.com#Hysteria2
"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");

    assert_eq!(nodes.len(), 4);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "vless");
    assert_eq!(nodes[1]["type"].as_str().unwrap(), "tuic");
    assert_eq!(nodes[2]["type"].as_str().unwrap(), "anytls");
    assert_eq!(nodes[3]["type"].as_str().unwrap(), "hysteria2");
}

// --- issue #61：Clash YAML 路径下 hysteria2 / tuic / anytls 转换 ---

#[test]
fn parse_clash_yaml_hysteria2() {
    let yaml = r#"
proxies:
  - name: "hy2-test"
    type: hysteria2
    server: 203.10.99.66
    port: 26892
    sni: v3-web-prime.douyinvod.com
    up: 50
    down: 50
    skip-cert-verify: true
    password: "secret-pass"
    obfs: salamander
    obfs-password: "obfs-secret-pass"
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria2");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "hy2-test");
    assert_eq!(nodes[0]["server"].as_str().unwrap(), "203.10.99.66");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 26892);
    assert_eq!(nodes[0]["password"].as_str().unwrap(), "secret-pass");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "v3-web-prime.douyinvod.com"
    );
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 50);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 50);
    assert_eq!(nodes[0]["obfs"]["type"].as_str().unwrap(), "salamander");
    assert_eq!(
        nodes[0]["obfs"]["password"].as_str().unwrap(),
        "obfs-secret-pass"
    );
}

#[test]
fn parse_clash_yaml_hysteria_v1() {
    // 面板下发的 Clash YAML 里 hysteria v1 用 auth_str + up/down + protocol。
    let yaml = r#"
proxies:
  - { name: hy1, server: hy1.example.com, port: 8443, udp: true, skip-cert-verify: true, sni: example.com, type: hysteria, auth_str: example-auth, up: 100, down: 100, protocol: udp }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "hy1");
    assert_eq!(nodes[0]["server"].as_str().unwrap(), "hy1.example.com");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 8443);
    assert_eq!(nodes[0]["auth_str"].as_str().unwrap(), "example-auth");
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 100);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 100);
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "example.com"
    );
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    // Clash 的 protocol 是 hysteria 传输模式，不能映射成 sing-box 的 network。
    assert!(nodes[0].get("network").is_none());
}

#[test]
fn parse_clash_yaml_hysteria_v1_auth_dash_and_ports() {
    let yaml = r#"
proxies:
  - name: hy1
    type: hysteria
    server: hy1.example.com
    port: 443
    auth-str: example-auth
    obfs: xplus
    obfs-password: example-obfs
    ports: "20000-30000,443"
    sni: example.com
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["auth_str"].as_str().unwrap(), "example-auth");
    assert_eq!(nodes[0]["obfs"].as_str().unwrap(), "example-obfs");
    assert_eq!(nodes[0]["server_ports"][0].as_str().unwrap(), "20000:30000");
    assert_eq!(nodes[0]["server_ports"][1].as_str().unwrap(), "443:443");
}

#[test]
fn parse_uri_list_hysteria_v1() {
    let content = "hysteria://example.com:443?auth=example-auth&peer=cdn.example.com&insecure=1&upmbps=100&downmbps=50&alpn=h3&obfsParam=example-obfs#Hy%20Node";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "Hy Node");
    assert_eq!(nodes[0]["auth_str"].as_str().unwrap(), "example-auth");
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 100);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 50);
    assert_eq!(nodes[0]["obfs"].as_str().unwrap(), "example-obfs");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "cdn.example.com"
    );
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert_eq!(nodes[0]["tls"]["alpn"][0].as_str().unwrap(), "h3");
}

#[test]
fn parse_uri_list_hysteria_v1_auth_is_decoded_once() {
    // query 参数由 url crate 解码一次；解析器不能再解一次，
    // 否则 `%2540`（字面 `%40`）会被多解一层。
    let content = "hysteria://example.com:443?auth=pa%2540ss#Hy";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes[0]["auth_str"].as_str().unwrap(), "pa%40ss");
}

#[test]
fn extract_json_outbounds_should_include_hysteria_v1() {
    // 面板的 sing-box 目标仍会下发 hysteria(v1)，不能因为白名单缺失而静默丢弃。
    let content = r#"{
  "outbounds": [
    {
      "type": "hysteria",
      "tag": "hy1-node",
      "server": "hy1.example.com",
      "server_port": 8443,
      "auth_str": "example-auth",
      "up_mbps": 100,
      "down_mbps": 100,
      "tls": { "enabled": true, "insecure": true, "server_name": "example.com" }
    }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "hy1-node");
}

#[test]
fn parse_clash_yaml_tuic() {
    let yaml = r#"
proxies:
  - name: "tuic-test"
    type: tuic
    server: tuic.example.com
    port: 22892
    uuid: 4c4e0c2e-645d-4b9d-a479-697e94629d71
    password: "secret-pass"
    alpn: [h3]
    udp-relay-mode: native
    congestion-controller: bbr
    disable-sni: false
    reduce-rtt: false
    skip-cert-verify: true
    sni: www.bing.com
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "tuic");
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "tuic-test");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 22892);
    assert_eq!(
        nodes[0]["uuid"].as_str().unwrap(),
        "4c4e0c2e-645d-4b9d-a479-697e94629d71"
    );
    assert_eq!(nodes[0]["password"].as_str().unwrap(), "secret-pass");
    assert_eq!(nodes[0]["tls"]["alpn"][0].as_str().unwrap(), "h3");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "www.bing.com"
    );
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert_eq!(nodes[0]["congestion_control"].as_str().unwrap(), "bbr");
    assert_eq!(nodes[0]["udp_relay_mode"].as_str().unwrap(), "native");
}

#[test]
fn parse_clash_yaml_port_as_string() {
    // serde_yaml 可能把 "22892" 解析为字符串，必须兼容，否则整条节点被丢弃。
    let yaml = r#"
proxies:
  - name: "str-port"
    type: hysteria2
    server: example.com
    port: "443"
    password: "p"
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria2");
    assert_eq!(nodes[0]["server_port"].as_u64().unwrap(), 443);
}

#[test]
fn parse_clash_yaml_multiple_protocols() {
    // 综合：确认同一份订阅里 vmess/ss/hysteria2/tuic 都能被转换（不再静默丢弃）。
    let yaml = r#"
proxies:
  - {name: vm, type: vmess, server: a.com, port: 443, uuid: u1, cipher: auto}
  - {name: hy2, type: hysteria2, server: b.com, port: 443, password: p1}
  - {name: tu, type: tuic, server: c.com, port: 443, uuid: u2}
  - {name: ss, type: ss, server: d.com, port: 8388, cipher: aes-128-gcm, password: p2}
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 4);
    let types: Vec<&str> = nodes.iter().map(|n| n["type"].as_str().unwrap()).collect();
    assert!(types.contains(&"vmess"));
    assert!(types.contains(&"hysteria2"));
    assert!(types.contains(&"tuic"));
    assert!(types.contains(&"shadowsocks"));
}

// -----------------------------------------------------------------------------
// 回归 #66：vless / vmess / trojan URI 与 Clash YAML 必须正确透传
//   tls.insecure (allowInsecure / skip-cert-verify) + tls.alpn。
// 之前 parser 漏读这些字段，机场 vless+ws+tls 伪装节点会触发 sing-box 客户端
// CRYPTO_ERROR 0x12a / SAN 不匹配。
// -----------------------------------------------------------------------------

#[test]
fn parse_vless_uri_tls_propagates_insecure_and_alpn() {
    // 模拟用户当前订阅：vless + ws + tls 伪装，URI 里没显式 allowInsecure。
    // 修复后我们必须把 allowInsecure / alpn 写入生成的 tls JSON。
    let content = "vless://26a1d547-b031-4139-9fc5-6671e1d0408a@hk1.example.com:443?type=ws&security=tls&sni=update.microsoft.com&alpn=h2,h3&allowInsecure=1&path=/&host=hk1.example.com#HK01";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "vless");
    assert_eq!(
        nodes[0]["tls"]["server_name"].as_str().unwrap(),
        "update.microsoft.com"
    );
    assert!(
        nodes[0]["tls"]["insecure"].as_bool().unwrap(),
        "insecure must be true"
    );
    let alpn = nodes[0]["tls"]["alpn"]
        .as_array()
        .expect("alpn must be array");
    assert_eq!(alpn[0].as_str().unwrap(), "h2");
    assert_eq!(alpn[1].as_str().unwrap(), "h3");
}

#[test]
fn parse_vless_uri_tls_defaults_insecure_false() {
    // 不带 allowInsecure 时，insecure 必须显式为 false（不是缺失）。
    let content =
        "vless://26a1d547-b031-4139-9fc5-6671e1d0408a@a.com:443?security=tls&sni=example.com#V";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(!nodes[0]["tls"]["insecure"].as_bool().unwrap());
    // 没 alpn query 就不应写 alpn 字段
    assert!(nodes[0]["tls"].get("alpn").is_none());
}

#[test]
fn parse_vless_uri_reality_has_no_insecure_and_no_utls() {
    // REALITY 不依赖证书验证：必须没有 insecure 字段（或 false），且不应有 alpn。
    let content = "vless://26a1d547-b031-4139-9fc5-6671e1d0408a@a.com:443?security=reality&pbk=ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE&sid=0011223344556677&sni=www.example.com&fp=firefox#R";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    let tls = &nodes[0]["tls"];
    assert!(tls["reality"]["enabled"].as_bool().unwrap());
    // 修复后 reality 分支独立构造，不再走 build_tls_config，因此不应有 insecure 字段
    assert!(
        tls.get("insecure").is_none(),
        "reality must not emit insecure field"
    );
    assert!(
        tls.get("alpn").is_none(),
        "reality must not emit alpn field"
    );
}

#[test]
fn parse_vmess_uri_propagates_allow_insecure_and_alpn() {
    // vmess URI 是 base64(json)；构造一个含 allowInsecure + alpn 数组的 JSON
    // 然后 base64 编码。
    let inner = r#"{"v":"2","ps":"vm","add":"a.com","port":"443","id":"00000000-0000-0000-0000-000000000000","aid":"0","net":"ws","tls":"tls","sni":"example.com","alpn":["h2","h3"],"allowInsecure":true}"#;
    let payload = base64_encode(inner);
    let content = format!("vmess://{}", payload);
    let nodes = extract_nodes_from_subscription(&content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    let alpn = nodes[0]["tls"]["alpn"]
        .as_array()
        .expect("alpn must be array");
    assert_eq!(alpn.len(), 2);
    assert_eq!(alpn[0].as_str().unwrap(), "h2");
}

#[test]
fn parse_vmess_uri_defaults_insecure_false() {
    let inner = r#"{"v":"2","ps":"vm","add":"a.com","port":"443","id":"00000000-0000-0000-0000-000000000000","aid":"0","tls":"tls","sni":"example.com"}"#;
    let content = format!("vmess://{}", base64_encode(inner));
    let nodes = extract_nodes_from_subscription(&content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(!nodes[0]["tls"]["insecure"].as_bool().unwrap());
}

#[test]
fn parse_trojan_uri_propagates_allow_insecure_and_alpn() {
    let content = "trojan://pw@a.com:443?allowInsecure=1&sni=example.com&alpn=h2,h3#T";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    let alpn = nodes[0]["tls"]["alpn"]
        .as_array()
        .expect("alpn must be array");
    assert_eq!(alpn[0].as_str().unwrap(), "h2");
    assert_eq!(alpn[1].as_str().unwrap(), "h3");
}

#[test]
fn parse_clash_yaml_vless_propagates_skip_cert_verify_and_alpn() {
    let yaml = r#"
proxies:
  - name: "vless-tls"
    type: vless
    server: hk.example.com
    port: 443
    uuid: 26a1d547-b031-4139-9fc5-6671e1d0408a
    tls: true
    servername: update.microsoft.com
    skip-cert-verify: true
    alpn: [h2, h3]
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    let alpn = nodes[0]["tls"]["alpn"]
        .as_array()
        .expect("alpn must be array");
    assert_eq!(alpn[0].as_str().unwrap(), "h2");
    assert_eq!(alpn[1].as_str().unwrap(), "h3");
}

#[test]
fn parse_clash_yaml_vmess_propagates_skip_cert_verify_and_alpn() {
    let yaml = r#"
proxies:
  - name: "vmess-tls"
    type: vmess
    server: hk.example.com
    port: 443
    uuid: 26a1d547-b031-4139-9fc5-6671e1d0408a
    cipher: auto
    alterId: 0
    tls: true
    servername: update.microsoft.com
    skip-cert-verify: true
    alpn:
      - h2
      - h3
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    let alpn = nodes[0]["tls"]["alpn"]
        .as_array()
        .expect("alpn must be array");
    assert_eq!(alpn.len(), 2);
    assert_eq!(alpn[0].as_str().unwrap(), "h2");
    assert_eq!(alpn[1].as_str().unwrap(), "h3");
}

#[test]
fn parse_clash_yaml_trojan_propagates_skip_cert_verify_and_alpn() {
    let yaml = r#"
proxies:
  - name: "trojan-tls"
    type: trojan
    server: hk.example.com
    port: 443
    password: "pw"
    sni: update.microsoft.com
    skip-cert-verify: true
    alpn: "h2,h3"
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    let alpn = nodes[0]["tls"]["alpn"]
        .as_array()
        .expect("alpn must be array");
    assert_eq!(alpn[0].as_str().unwrap(), "h2");
    assert_eq!(alpn[1].as_str().unwrap(), "h3");
}

#[test]
fn parse_clash_yaml_hysteria2_regression_still_works() {
    // 之前 #65 修过的 hysteria2 解析补全不能被这次改动破坏。
    let yaml = r#"
proxies:
  - name: "hy2"
    type: hysteria2
    server: hk.example.com
    port: 443
    password: "pw"
    sni: example.com
    skip-cert-verify: true
    alpn:
      - h3
    obfs: salamander
    obfs-password: "obf"
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["type"].as_str().unwrap(), "hysteria2");
    assert!(nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert_eq!(nodes[0]["tls"]["alpn"][0].as_str().unwrap(), "h3");
    assert_eq!(nodes[0]["obfs"]["type"].as_str().unwrap(), "salamander");
    assert_eq!(nodes[0]["obfs"]["password"].as_str().unwrap(), "obf");
}

#[test]
fn parse_clash_yaml_vless_default_insecure_false_and_no_alpn() {
    // 没 skip-cert-verify / alpn 时，insecure 必须为 false，alpn 字段不出现。
    let yaml = r#"
proxies:
  - name: "vless-default"
    type: vless
    server: hk.example.com
    port: 443
    uuid: 26a1d547-b031-4139-9fc5-6671e1d0408a
    tls: true
    servername: example.com
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(!nodes[0]["tls"]["insecure"].as_bool().unwrap());
    assert!(nodes[0]["tls"].get("alpn").is_none());
}

// vmess URI 的 base64 编码辅助（保持测试文件自包含）
fn base64_encode(input: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(input.as_bytes())
}

// ===== 协议保真与速率字段回归测试 =====

#[test]
fn parse_clash_yaml_hysteria_v1_keeps_rate_with_unit() {
    // Mihomo 官方文档的写法就是带单位的字符串：up: "30 Mbps"。
    // 早期实现只认裸数字，会把整个字段丢掉 → 内核报 missing upload speed
    // 并拒绝**整份**配置（连带把同订阅其它节点一起废掉）。
    let yaml = r#"
proxies:
  - { name: hy1, server: hy1.example.com, port: 443, type: hysteria, auth_str: auth, up: "30 Mbps", down: "200 Mbps", sni: example.com }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    // 统一写成整数 Mbps：sing-box 的 up/down 字符串形式单位表与 Mihomo 不一致
    // （不认 bps），且速率过低会被内核拒绝（invalid upload speed）。
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 30);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
    assert!(nodes[0].get("up").is_none());
    assert!(nodes[0].get("down").is_none());
}

#[test]
fn parse_clash_yaml_hysteria_v1_without_rate_uses_fallback() {
    // sing-box 的 hysteria 出站把 up/down 视为必填（缺了内核报 missing upload speed
    // 并拒绝整份配置）。缺速率时用兜底值，而不是丢节点或生成非法配置。
    let yaml = r#"
proxies:
  - { name: hy1, server: hy1.example.com, port: 443, type: hysteria, auth_str: auth, sni: example.com }
  - { name: ok, server: ok.example.com, port: 443, type: hysteria, auth_str: auth, up: 50, down: 100 }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 30);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
    assert_eq!(nodes[1]["up_mbps"].as_u64().unwrap(), 50);
    assert_eq!(nodes[1]["down_mbps"].as_u64().unwrap(), 100);
}

#[test]
fn parse_clash_yaml_hysteria2_keeps_rate_with_unit() {
    // hysteria2 的 sing-box 出站只接受整数 up_mbps/down_mbps，
    // 带单位的写法必须换算而不是丢弃。
    let yaml = r#"
proxies:
  - { name: hy2, server: hy2.example.com, port: 443, type: hysteria2, password: pw, up: "30 Mbps", down: "200 Mbps", sni: example.com }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 30);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
    assert!(
        nodes[0].get("up").is_none(),
        "hysteria2 不接受 up 字符串字段"
    );
}

#[test]
fn parse_clash_yaml_hysteria2_converts_byte_rate_to_mbps() {
    // KBps 是 Byte 语义（1 KBps = 8 Kbps），换算必须区分 bit / Byte。
    let yaml = r#"
proxies:
  - { name: hy2, server: hy2.example.com, port: 443, type: hysteria2, password: pw, up: "1 Gbps", down: "500 KBps" }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 1000);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 4);
}

#[test]
fn parse_clash_yaml_vless_reality_is_preserved() {
    // REALITY 节点一旦丢掉 reality-opts 就完全连不上；
    // 且 sing-box 的 REALITY 客户端强制要求 uTLS（否则内核拒绝整份配置）。
    let yaml = r#"
proxies:
  - name: reality-node
    type: vless
    server: example.com
    port: 443
    uuid: 00000000-0000-0000-0000-000000000000
    tls: true
    servername: www.microsoft.com
    client-fingerprint: chrome
    flow: xtls-rprx-vision
    reality-opts:
      public-key: ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE
      short-id: abcd
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["flow"].as_str().unwrap(), "xtls-rprx-vision");
    let reality = &nodes[0]["tls"]["reality"];
    assert!(reality["enabled"].as_bool().unwrap());
    assert_eq!(
        reality["public_key"].as_str().unwrap(),
        "ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE"
    );
    assert_eq!(reality["short_id"].as_str().unwrap(), "abcd");
    // REALITY 必须配合 uTLS，否则内核报 uTLS is required by reality client。
    assert!(nodes[0]["tls"]["utls"]["enabled"].as_bool().unwrap());
    assert_eq!(
        nodes[0]["tls"]["utls"]["fingerprint"].as_str().unwrap(),
        "chrome"
    );
}

#[test]
fn parse_clash_yaml_vless_ws_transport_is_preserved() {
    let yaml = r#"
proxies:
  - name: ws-node
    type: vless
    server: example.com
    port: 443
    uuid: 00000000-0000-0000-0000-000000000000
    tls: true
    servername: example.com
    network: ws
    ws-opts:
      path: /path
      headers:
        Host: example.com
      max-early-data: 2048
      early-data-header-name: Sec-WebSocket-Protocol
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    let transport = &nodes[0]["transport"];
    assert_eq!(transport["type"].as_str().unwrap(), "ws");
    assert_eq!(transport["path"].as_str().unwrap(), "/path");
    assert_eq!(
        transport["headers"]["Host"].as_str().unwrap(),
        "example.com"
    );
    assert_eq!(transport["max_early_data"].as_u64().unwrap(), 2048);
    assert_eq!(
        transport["early_data_header_name"].as_str().unwrap(),
        "Sec-WebSocket-Protocol"
    );
}

#[test]
fn parse_clash_yaml_grpc_transport_is_preserved() {
    let yaml = r#"
proxies:
  - name: grpc-node
    type: trojan
    server: example.com
    port: 443
    password: pw
    sni: example.com
    network: grpc
    grpc-opts:
      grpc-service-name: mysvc
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["transport"]["type"].as_str().unwrap(), "grpc");
    assert_eq!(
        nodes[0]["transport"]["service_name"].as_str().unwrap(),
        "mysvc"
    );
}

#[test]
fn parse_clash_yaml_ss_plugin_is_preserved() {
    let yaml = r#"
proxies:
  - name: ss-node
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: pw
    plugin: obfs
    plugin-opts:
      mode: tls
      host: example.com
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["plugin"].as_str().unwrap(), "obfs-local");
    let opts = nodes[0]["plugin_opts"].as_str().unwrap();
    assert!(opts.contains("obfs=tls"), "plugin_opts: {}", opts);
    assert!(
        opts.contains("obfs-host=example.com"),
        "plugin_opts: {}",
        opts
    );
}

#[test]
fn parse_uri_hysteria_v1_without_rate_uses_fallback() {
    // URI 缺 up/down 同样会让内核拒绝整份配置，用兜底值而不是丢节点。
    let content = "hysteria://example.com:443?auth=example-auth#Hy";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 30);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
}

#[test]
fn parse_uri_hysteria_v1_keeps_rate_with_unit() {
    let content = "hysteria://example.com:443?auth=example-auth&up=30%20Mbps&down=200%20Mbps#Hy";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 30);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
}

/// vmess:// URI 的载荷（明文 JSON，测试里再 base64 编码）。
const VMESS_URI_PAYLOAD: &str = r#"{"v":"2","ps":"vmess-bytes","add":"example.com","port":"443","id":"00000000-0000-0000-0000-000000000000","aid":"0","scy":"chacha20-ietf-poly1305","net":"tcp","type":"none","host":"","path":"","tls":"","sni":"example.com"}"#;

/// 找到随包发布的 sing-box 内核；找不到时返回 `None`（测试会跳过）。
///
/// 内核由 `pnpm kernel:fetch` 下载到 `src-tauri/resources/kernel/<平台>/<架构>/`，
/// CI 与本地都可能没有，因此这里做可选查找。
fn find_bundled_kernel() -> Option<std::path::PathBuf> {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for platform in ["windows", "linux", "macos"] {
        let name = if platform == "windows" {
            "sing-box.exe"
        } else {
            "sing-box"
        };
        for arch in ["amd64", "arm64"] {
            let candidate = manifest
                .join("resources")
                .join("kernel")
                .join(platform)
                .join(arch)
                .join(name);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 转换结果必须能被真实内核接受。
///
/// sing-box 的出站字段是**全有或全无**：一个字段不合法的出站会让内核拒绝
/// **整份**配置，把同订阅里其它正常节点一起废掉。
/// 因此转换逻辑改动的守门测试必须跑一遍真实的 `sing-box check`，
/// 只断言 JSON 形状是发现不了这类问题的（内核才会告诉你字段集对不对）。
///
/// 覆盖三条入口：Clash YAML 转换、URI 解析、机场 sing-box JSON 透传，
/// 并且**逐个出站**校验——这样任何一个节点出问题都会被抓到，
/// 而不是"整体一起通过、掩盖掉其中一颗坏节点"。
#[test]
fn converted_outbounds_should_pass_sing_box_check() {
    let Some(kernel) = find_bundled_kernel() else {
        // CI 里已经加了 kernel fetch（见 .github/workflows/ci.yml），
        // 因此 CI 上找不到内核说明流程出了问题，必须让测试失败而不是静默跳过。
        if std::env::var("CI").is_ok() {
            panic!("CI 里找不到随包内核，sing-box check 门禁被跳过了");
        }
        eprintln!("跳过：未找到随包内核（先执行 pnpm kernel:fetch）");
        return;
    };

    let clash_yaml = r#"
proxies:
  - name: reality-node
    type: vless
    server: example.com
    port: 443
    uuid: 00000000-0000-0000-0000-000000000000
    tls: true
    servername: www.microsoft.com
    client-fingerprint: chrome
    flow: xtls-rprx-vision
    reality-opts:
      public-key: ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE
      short-id: 0011223344556677
  - name: ws-node
    type: vless
    server: example.com
    port: 443
    uuid: 00000000-0000-0000-0000-000000000001
    tls: true
    servername: example.com
    network: ws
    ws-opts:
      path: /path
      headers:
        Host: example.com
        X-Port: 8080
  - name: grpc-node
    type: trojan
    server: example.com
    port: 443
    password: pw
    sni: example.com
    network: grpc
    grpc-opts:
      grpc-service-name: mysvc
  - name: h2-node
    type: vmess
    server: example.com
    port: 443
    uuid: 00000000-0000-0000-0000-000000000002
    alterId: 0
    cipher: chacha20-ietf-poly1305
    tls: true
    servername: example.com
    network: h2
    h2-opts:
      host:
        - example.com
      path: /h2
  - name: hy1-unit
    type: hysteria
    server: example.com
    port: 443
    auth_str: auth
    up: "30 Mbps"
    down: "200 Mbps"
    sni: example.com
    ports: "443,8443"
  - name: hy2-unit
    type: hysteria2
    server: example.com
    port: 443
    password: pw
    up: "30 Mbps"
    down: "200 Mbps"
    sni: example.com
    ports: "20000-30000"
  - name: ss-obfs
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: pw
    plugin: obfs
    plugin-opts:
      mode: tls
      host: example.com
  - name: tuic-node
    type: tuic
    server: example.com
    port: 443
    uuid: 00000000-0000-0000-0000-000000000003
    password: pw
    sni: example.com
    congestion-controller: bbr
    udp-relay-mode: native
    reduce-rtt: true
  - name: anytls-node
    type: anytls
    server: example.com
    port: 443
    password: pw
    sni: example.com
    idle-session-check-interval: 30
    idle-session-timeout: 30
"#;

    // URI 列表入口：每个协议各一条。
    let uri_list = [
        &format!("vmess://{}", base64_encode(VMESS_URI_PAYLOAD)),
        "vless://00000000-0000-0000-0000-000000000001@example.com:443?security=tls&sni=example.com&type=ws&path=%2Fpath#vless",
        "trojan://pw@example.com:443?sni=example.com#trojan",
        "ss://YWVzLTEyOC1nY206cHc@example.com:443#ss",
        "hysteria://example.com:443?auth=auth&peer=example.com&upmbps=100&downmbps=100&alpn=h3#hy1",
        "hysteria2://pw@example.com:443?sni=example.com&upmbps=100&downmbps=100#hy2",
        "tuic://00000000-0000-0000-0000-000000000003:pw@example.com:443?sni=example.com&congestion_control=bbr&udp_relay_mode=native#tuic",
        "anytls://pw@example.com:443?sni=example.com#anytls",
        "snell://psk@example.com:8388?version=4&obfs=http&obfs-host=example.com#snell",
    ]
    .join("\n");

    // 机场下发的 sing-box JSON（逐字透传路径）。
    let provider_json = r#"{
  "outbounds": [
    { "type": "trojan", "tag": "p-trojan", "server": "a.example.com", "server_port": 443, "password": "pw",
      "tls": { "enabled": true, "server_name": "a.example.com" } },
    { "type": "hysteria", "tag": "p-hy1", "server": "b.example.com", "server_port": 443, "auth_str": "pw",
      "up": "100 bps", "down": "200 Mbps", "server_ports": ["443"],
      "tls": { "enabled": true, "server_name": "b.example.com" } },
    { "type": "vmess", "tag": "p-vmess", "server": "c.example.com", "server_port": 443,
      "uuid": "00000000-0000-0000-0000-000000000004", "security": "chacha20-ietf-poly1305", "alter_id": 0,
      "tls": { "enabled": true, "server_name": "c.example.com" } },
    { "type": "shadowsocksr", "tag": "p-ssr", "server": "d.example.com", "server_port": 443 },
    { "type": "tailscale", "tag": "p-ts", "server": "e.example.com" },
    { "type": "wireguard", "tag": "p-wg" }
  ]
}"#;

    // 恶意输入：这些值内核都不认，必须被丢弃或被规范化，
    // 绝不能原样进入配置（否则内核会拒绝整份配置）。
    let hostile_clash = r#"
proxies:
  - { name: bad-cipher, type: ss, server: example.com, port: 443, cipher: chacha20, password: pw }
  - { name: bad-flow, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000005, tls: true, servername: example.com, flow: xtls-rprx-vision-udp443 }
  - { name: bad-obfs, type: hysteria2, server: example.com, port: 443, password: pw, obfs: salamander }
  - { name: bad-obfs-type, type: hysteria2, server: example.com, port: 443, password: pw, obfs: bogus, obfs-password: pw }
  - { name: bad-cc, type: tuic, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000006, password: pw, sni: example.com, congestion-controller: bbr2 }
  - { name: bad-psk, type: ss, server: example.com, port: 443, cipher: 2022-blake3-aes-128-gcm, password: "not-base64!!" }
  - { name: bad-reality, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000007, tls: true, servername: example.com, reality-opts: { public-key: "zz!", short-id: "abc" } }
  - { name: bad-sid, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000008, tls: true, servername: example.com, reality-opts: { public-key: ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE, short-id: "00112233445566770123" } }
  - { name: bad-rate, type: hysteria, server: example.com, port: 443, auth_str: pw, up: "100 bps", down: "200 Mbps" }
  - { name: bad-ports, type: hysteria, server: example.com, port: 443, auth_str: pw, up: 50, down: 100, ports: "1-65536" }
"#;

    let corpora: Vec<(&str, &str)> = vec![
        ("Clash YAML", clash_yaml),
        ("URI 列表", uri_list.as_str()),
        ("机场 JSON", provider_json),
        ("恶意 Clash YAML", hostile_clash),
    ];

    let mut checked = 0usize;
    for (label, content) in corpora {
        let nodes = extract_nodes_from_subscription(content).expect("should parse");
        for node in &nodes {
            // 逐个出站校验：任何一颗坏节点都会被抓住。
            let config = serde_json::json!({ "log": { "level": "warn" }, "outbounds": [node] });
            let config_path = std::env::temp_dir().join(format!(
                "sing_box_check_gate_{}_{}.json",
                std::process::id(),
                checked
            ));
            checked += 1;
            std::fs::write(&config_path, serde_json::to_string(&config).unwrap()).unwrap();

            let mut command = std::process::Command::new(&kernel);
            command.arg("check").arg("-c").arg(&config_path);
            crate::platform::configure_std_command(&mut command);
            let output = command.output().expect("failed to run sing-box check");

            assert!(
                output.status.success(),
                "{}：出站 {:?} 未通过 sing-box check：\n{}\n{}",
                label,
                node.get("tag").and_then(|t| t.as_str()).unwrap_or(""),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let _ = std::fs::remove_file(&config_path);
        }
    }
    assert!(checked > 0, "门禁没有覆盖到任何节点");
}

// ===== 内核字段约束回归测试 =====

#[test]
fn parse_clash_yaml_server_ports_normalizes_single_port() {
    // sing-box 的 server_ports 每项都必须是 "start:end"，
    // 单端口写成 "443" 会被内核以 bad port range 拒绝**整份**配置。
    let yaml = r#"
proxies:
  - { name: hy1, server: hy1.example.com, port: 443, type: hysteria, auth_str: auth, up: 50, down: 100, ports: "443,8443,1000-2000" }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes[0]["server_ports"][0].as_str().unwrap(), "443:443");
    assert_eq!(nodes[0]["server_ports"][1].as_str().unwrap(), "8443:8443");
    assert_eq!(nodes[0]["server_ports"][2].as_str().unwrap(), "1000:2000");
}

#[test]
fn parse_clash_yaml_hysteria2_keeps_server_ports() {
    // Clash hysteria2 的 ports（端口跳跃）此前整段被丢弃。
    let yaml = r#"
proxies:
  - { name: hy2, server: hy2.example.com, port: 443, type: hysteria2, password: pw, up: 50, down: 100, ports: "20000-30000" }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes[0]["server_ports"][0].as_str().unwrap(), "20000:30000");
}

#[test]
fn parse_clash_yaml_rate_is_always_integer_mbps() {
    // sing-box 不认 bps 单位，且速率过低会被内核拒绝（invalid upload speed），
    // 因此统一换算成整数 Mbps 并夹紧到 1。
    let yaml = r#"
proxies:
  - { name: low, server: a.example.com, port: 443, type: hysteria, auth_str: auth, up: "100 bps", down: "100 Kbps" }
  - { name: zero, server: b.example.com, port: 443, type: hysteria, auth_str: auth, up: 0, down: 0 }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 2);
    // 100 bps → 0 Mbps → 夹紧到 1；100 Kbps → 0 Mbps → 夹紧到 1。
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 1);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 1);
    // 显式的 0 同样不能交给内核（会报 missing upload speed），夹紧到最小可用值。
    assert_eq!(nodes[1]["up_mbps"].as_u64().unwrap(), 1);
    assert_eq!(nodes[1]["down_mbps"].as_u64().unwrap(), 1);
}

#[test]
fn parse_clash_yaml_unknown_ss_plugin_is_dropped() {
    // sing-box 找不到插件时会报 plugin not found 并拒绝**整份**配置。
    let yaml = r#"
proxies:
  - { name: ss-node, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: pw, plugin: shadow-tls }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].get("plugin").is_none());
    assert!(nodes[0].get("plugin_opts").is_none());
}

#[test]
fn parse_clash_yaml_unknown_fingerprint_falls_back_to_chrome() {
    // sing-box 的 uTLS 指纹是枚举，未知值会让内核拒绝**整份**配置。
    let yaml = r#"
proxies:
  - { name: vless-node, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, tls: true, servername: example.com, client-fingerprint: Chrome }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(
        nodes[0]["tls"]["utls"]["fingerprint"].as_str().unwrap(),
        "chrome"
    );
}

#[test]
fn parse_clash_yaml_vmess_cipher_is_mapped_to_singbox_enum() {
    // Mihomo 写 chacha20-ietf-poly1305，sing-box 的枚举是 chacha20-poly1305。
    let yaml = r#"
proxies:
  - { name: vmess-node, type: vmess, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, alterId: 0, cipher: chacha20-ietf-poly1305, tls: true, servername: example.com }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes[0]["security"].as_str().unwrap(), "chacha20-poly1305");
}

#[test]
fn parse_clash_yaml_hysteria_v1_decodes_base64_auth() {
    // Mihomo 的 `auth` 是 base64，`auth-str` 才是明文；
    // 直接把 base64 文本当密码会导致节点存在但认证必然失败。
    let yaml = format!(
        r#"
proxies:
  - {{ name: hy1, server: hy1.example.com, port: 443, type: hysteria, auth: {}, up: 50, down: 100 }}
"#,
        base64_encode("secret-pass")
    );
    let nodes = extract_nodes_from_subscription(&yaml).expect("should parse");
    assert_eq!(nodes[0]["auth_str"].as_str().unwrap(), "secret-pass");
}

#[test]
fn parse_clash_yaml_h2_network_maps_to_http_transport() {
    // Mihomo 的 network: h2 等价于 sing-box 的 http 传输。
    let yaml = r#"
proxies:
  - { name: h2-node, type: vmess, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, alterId: 0, cipher: auto, tls: true, servername: example.com, network: h2, h2-opts: { host: [example.com], path: /h2 } }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes[0]["transport"]["type"].as_str().unwrap(), "http");
    assert_eq!(nodes[0]["transport"]["path"].as_str().unwrap(), "/h2");
    assert_eq!(
        nodes[0]["transport"]["host"][0].as_str().unwrap(),
        "example.com"
    );
}

#[test]
fn parse_clash_yaml_invalid_ss_2022_psk_is_dropped() {
    // 2022-blake3 的密码必须是长度正确的 base64 PSK，
    // 否则内核报 decode key / bad key length 并拒绝**整份**配置。
    let yaml = r#"
proxies:
  - { name: ss-bad, type: ss, server: example.com, port: 443, cipher: 2022-blake3-aes-128-gcm, password: "not-base64!!" }
  - { name: ss-ok, type: ss, server: example.com, port: 443, cipher: 2022-blake3-aes-128-gcm, password: ZmFrZS1wc2stMTZieXRlIQ== }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "ss-ok");
}

// ===== 内核字段约束回归测试（第二轮） =====

#[test]
fn parse_uri_snell_should_use_supported_version_and_flat_obfs() {
    // sing-box 1.14 的 snell 只支持 version 4/6，且 obfs 是扁平的
    // obfs_mode + obfs_host（没有嵌套 obfs 对象）。
    let content = "snell://psk@example.com:8388?version=4&obfs=http&obfs-host=example.com#Snell";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["version"].as_u64().unwrap(), 4);
    assert_eq!(nodes[0]["obfs_mode"].as_str().unwrap(), "http");
    assert_eq!(nodes[0]["obfs_host"].as_str().unwrap(), "example.com");
    assert!(nodes[0].get("obfs").is_none());
}

#[test]
fn parse_uri_snell_unsupported_version_is_dropped() {
    // 经典 snell 的 1/2/3/5 与 sing-box 1.14 的 v4/v6 握手不兼容，
    // 留着只是"在列表里但连不上"，直接丢弃。
    let content = "snell://psk@example.com:8388?version=2&obfs=http&obfs-host=example.com#Snell";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert!(nodes.is_empty(), "不支持的 snell version 不应生成节点");
}

#[test]
fn parse_uri_vmess_security_should_map_to_singbox_enum() {
    // vmess:// 的 scy 与 Clash 的 cipher 是同一个字段，同样需要归一化。
    let payload = base64_encode(
        r#"{"v":"2","ps":"vmess-bytes","add":"example.com","port":"443","id":"00000000-0000-0000-0000-000000000000","aid":"0","scy":"chacha20-ietf-poly1305","net":"tcp","type":"none","host":"","path":"","tls":"","sni":"example.com"}"#,
    );
    let content = format!("vmess://{}", payload);
    let nodes = extract_nodes_from_subscription(&content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["security"].as_str().unwrap(), "chacha20-poly1305");
}

#[test]
fn parse_uri_ss_invalid_2022_psk_is_dropped() {
    let content = "ss://2022-blake3-aes-128-gcm:not-base64!!@example.com:443#ss";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert!(nodes.is_empty(), "非法的 2022 PSK 不应生成节点");
}

#[test]
fn parse_clash_yaml_tuic_drops_unsupported_reduce_rtt() {
    // sing-box 的 tuic 出站没有 reduce_rtt 字段，写进去内核会拒绝整份配置。
    let yaml = r#"
proxies:
  - { name: tuic-node, type: tuic, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, password: pw, sni: example.com, reduce-rtt: true }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].get("reduce_rtt").is_none());
}

#[test]
fn extract_json_outbounds_should_drop_removed_or_invalid_types() {
    // shadowsocksr 在 sing-box 1.6 已被移除；tailscale 在 1.14 是 endpoint 而非 outbound。
    let content = r#"{
  "outbounds": [
    { "type": "shadowsocksr", "tag": "ssr", "server": "a.example.com", "server_port": 443 },
    { "type": "tailscale", "tag": "ts", "server": "b.example.com" },
    { "type": "trojan", "tag": "ok", "server": "c.example.com", "server_port": 443, "password": "pw" }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "ok");
}

#[test]
fn extract_json_outbounds_should_normalize_server_ports_and_rates() {
    // 机场 JSON 是逐字透传的，单端口 server_ports 与内核不认的速率单位
    // 都会让内核拒绝整份配置。
    let content = r#"{
  "outbounds": [
    {
      "type": "hysteria",
      "tag": "hy1",
      "server": "a.example.com",
      "server_port": 443,
      "auth_str": "auth",
      "up": "100 bps",
      "down": "200 Mbps",
      "server_ports": ["443"],
      "tls": { "enabled": true, "server_name": "a.example.com" }
    }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["server_ports"][0].as_str().unwrap(), "443:443");
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 1);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
    assert!(nodes[0].get("up").is_none());
}

#[test]
fn parse_uri_anytls_durations_should_carry_units() {
    // sing-box 的时长必须带单位，裸数字会被内核拒绝整份配置。
    let content = "anytls://pw@example.com:443?sni=example.com&idle_session_check_interval=30&idle_session_timeout=30#anytls";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        nodes[0]["idle_session_check_interval"].as_str().unwrap(),
        "30s"
    );
    assert_eq!(nodes[0]["idle_session_timeout"].as_str().unwrap(), "30s");
}

#[test]
fn parse_uri_hysteria2_bbr_profile_should_be_whitelisted() {
    let content = "hysteria2://pw@example.com:443?sni=example.com&bbr_profile=1#hy2";
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].get("bbr_profile").is_none());
}

#[test]
fn parse_clash_yaml_hysteria_v1_auth_plaintext_should_not_be_decoded() {
    // 明文密码恰好是合法 base64 时（"password"），不能被解成乱码。
    let yaml = r#"
proxies:
  - { name: hy1, server: hy1.example.com, port: 443, type: hysteria, auth: password, up: 50, down: 100 }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes[0]["auth_str"].as_str().unwrap(), "password");
}

// ===== 内核枚举约束回归测试（第三轮） =====

#[test]
fn parse_clash_yaml_unknown_ss_cipher_is_dropped() {
    // Clash 经典的 chacha20 / plain 内核并不支持（`unknown method: xxx`）。
    let yaml = r#"
proxies:
  - { name: ss-bad, type: ss, server: example.com, port: 443, cipher: chacha20, password: pw }
  - { name: ss-ok, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: pw }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "ss-ok");
}

#[test]
fn parse_clash_yaml_unknown_vless_flow_is_ignored() {
    // sing-box 只认 xtls-rprx-vision。
    let yaml = r#"
proxies:
  - { name: vless-node, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, tls: true, servername: example.com, flow: xtls-rprx-vision-udp443 }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].get("flow").is_none());
}

#[test]
fn parse_clash_yaml_hysteria2_obfs_without_password_is_ignored() {
    // sing-box 的 hysteria2 obfs 必须带密码，否则报 missing obfs password。
    let yaml = r#"
proxies:
  - { name: hy2-node, type: hysteria2, server: example.com, port: 443, password: pw, obfs: salamander }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].get("obfs").is_none());
}

#[test]
fn parse_clash_yaml_unknown_tuic_congestion_control_is_ignored() {
    let yaml = r#"
proxies:
  - { name: tuic-node, type: tuic, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, password: pw, sni: example.com, congestion-controller: bbr2 }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].get("congestion_control").is_none());
}

#[test]
fn parse_clash_yaml_invalid_reality_key_is_dropped() {
    // public_key 必须是 base64url 的 32 字节；short_id 必须是偶数长度的 hex，
    // 且不能超过 8 字节（超长会让内核 panic）。
    let yaml = r#"
proxies:
  - { name: bad-pk, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, tls: true, servername: example.com, reality-opts: { public-key: "zz!", short-id: "0011223344556677" } }
  - { name: bad-sid, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, tls: true, servername: example.com, reality-opts: { public-key: ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE, short-id: "00112233445566770123" } }
  - { name: ok, type: vless, server: example.com, port: 443, uuid: 00000000-0000-0000-0000-000000000000, tls: true, servername: example.com, reality-opts: { public-key: ZmFrZS1yZWFsaXR5LWtleS0zMi1ieXRlcy1sb25nISE, short-id: "0011223344556677" } }
"#;
    let nodes = extract_nodes_from_subscription(yaml).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "ok");
}

#[test]
fn extract_json_outbounds_should_drop_unsupported_types() {
    // wireguard outbound 在 sing-box 1.13 被移除，tailscale 在 1.14 是 endpoint。
    let content = r#"{
  "outbounds": [
    { "type": "wireguard", "tag": "wg" },
    { "type": "tailscale", "tag": "ts", "server": "b.example.com" },
    { "type": "trojan", "tag": "ok", "server": "c.example.com", "server_port": 443, "password": "pw" }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["tag"].as_str().unwrap(), "ok");
}

#[test]
fn extract_json_outbounds_should_normalize_vmess_security() {
    // 机场 JSON 里的 security 与 Clash 的 cipher 是同一个字段，同样要归一化。
    let content = r#"{
  "outbounds": [
    { "type": "vmess", "tag": "v", "server": "a.example.com", "server_port": 443,
      "uuid": "00000000-0000-0000-0000-000000000000", "security": "chacha20-ietf-poly1305", "alter_id": 0 }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["security"].as_str().unwrap(), "chacha20-poly1305");
}

#[test]
fn extract_json_hysteria_without_rate_should_get_fallback() {
    // 机场 JSON 的 hysteria 没有速率时内核会报 missing upload speed。
    let content = r#"{
  "outbounds": [
    { "type": "hysteria", "tag": "h", "server": "a.example.com", "server_port": 443, "auth_str": "pw",
      "tls": { "enabled": true, "server_name": "a.example.com" } }
  ]
}"#;
    let nodes = extract_nodes_from_subscription(content).expect("should parse");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["up_mbps"].as_u64().unwrap(), 30);
    assert_eq!(nodes[0]["down_mbps"].as_u64().unwrap(), 200);
}
