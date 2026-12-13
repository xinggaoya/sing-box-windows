//! 订阅转换结果的**真实内核校验**门禁。
//!
//! 这个用例必须留在应用 crate（`src-tauri`）里，不能随解析器搬进共享核心：
//! 它要拉起随包发布的 `sing-box` 二进制做 `check`，而内核路径是相对
//! `CARGO_MANIFEST_DIR/resources/kernel/` 解析的——只有应用 crate 里才有那份资源。
//!
//! 解析逻辑本身在共享核心（`singbox_core::subscription::parser`），这里只借用它。

use singbox_core::subscription::parser::extract_nodes_from_subscription;

// vmess URI 的 base64 编码辅助（与解析器测试文件各自自包含）
fn base64_encode(input: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(input.as_bytes())
}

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
            crate::shared::utils::process_util::configure_std_command(&mut command);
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
