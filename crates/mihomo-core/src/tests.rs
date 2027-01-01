use super::*;
use serde_json::json;
use singbox_core::config::config_generator;
use singbox_core::config::paths::GenPaths;
use singbox_core::model::state_model::AppConfig;

fn generated_config(app_config: &AppConfig, nodes: Vec<Value>) -> Value {
    config_generator::generate_config_with_nodes(
        app_config,
        &nodes,
        &GenPaths::default(),
        &singbox_core::platform::PlatformProfile::desktop(),
    )
    .expect("生成 sing-box 配置失败")
}

#[test]
fn compiles_generated_config_into_valid_mihomo_shape() {
    let app_config = AppConfig {
        singbox_fake_dns_enabled: false,
        ..AppConfig::default()
    };
    let nodes = vec![
        json!({
            "tag": "香港 01",
            "type": "vmess",
            "server": "hk.example.com",
            "server_port": 443,
            "uuid": "11111111-1111-1111-1111-111111111111",
            "security": "auto",
            "alter_id": 0,
            "tls": {
                "enabled": true,
                "server_name": "hk.example.com",
                "insecure": true,
                "utls": { "enabled": true, "fingerprint": "chrome" }
            },
            "transport": { "type": "ws", "path": "/ws", "headers": { "Host": "cdn.example.com" } }
        }),
        json!({
            "tag": "日本 01",
            "type": "trojan",
            "server": "jp.example.com",
            "server_port": 443,
            "password": "secret",
            "tls": { "enabled": true, "server_name": "jp.example.com" }
        }),
    ];
    let singbox = generated_config(&app_config, nodes);
    let compiled = compile_config(&singbox, &app_config).expect("编译 Mihomo 配置失败");

    assert_eq!(compiled.proxy_count, 2);
    assert!(compiled.skipped_nodes.is_empty());
    assert!(compiled.config["proxies"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| { p["name"] == "香港 01" && p["type"] == "vmess" && p["network"] == "ws" }));
    let groups = compiled.config["proxy-groups"].as_array().unwrap();
    assert!(groups
        .iter()
        .any(|g| g["name"] == "自动选择" && g["type"] == "url-test"));
    assert!(groups
        .iter()
        .any(|g| g["name"] == "手动切换" && g["type"] == "select"));
    let rules = compiled.config["rules"].as_array().unwrap();
    assert!(rules.iter().any(|r| r == "GEOSITE,cn,DIRECT"));
    assert!(rules.iter().any(|r| r == "GEOIP,CN,DIRECT"));
    assert!(rules
        .last()
        .and_then(Value::as_str)
        .is_some_and(|r| r == "MATCH,手动切换"));

    let parsed = parse_yaml(&compiled.yaml).expect("YAML 应可回读");
    assert_eq!(parsed["mixed-port"], 12080);
    assert_eq!(parsed["external-controller"], "127.0.0.1:12081");
}

#[test]
fn custom_rules_and_tun_are_compiled() {
    let app_config = AppConfig {
        tun_enabled: true,
        allow_lan_access: true,
        ..AppConfig::default()
    };
    let mut singbox = generated_config(
        &app_config,
        vec![json!({
            "tag": "节点 A",
            "type": "vless",
            "server": "a.example.com",
            "server_port": 443,
            "uuid": "11111111-1111-1111-1111-111111111111",
            "tls": { "enabled": true, "server_name": "a.example.com" }
        })],
    );
    singbox["route"]["rules"].as_array_mut().unwrap().insert(
        0,
        json!({ "domain_suffix": ["example.com"], "outbound": "direct" }),
    );

    let compiled = compile_config(&singbox, &app_config).expect("编译失败");
    assert!(compiled.config["tun"]["enable"].as_bool().unwrap());
    assert_eq!(compiled.config["allow-lan"], true);
    assert!(compiled.config["rules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r == "DOMAIN-SUFFIX,example.com,DIRECT"));
}

#[test]
fn unsupported_nodes_are_skipped_without_breaking_config() {
    let app_config = AppConfig::default();
    let singbox = json!({
        "inbounds": [{ "type": "mixed", "tag": "mixed-in", "listen": "127.0.0.1", "listen_port": 7890 }],
        "services": [{ "type": "api", "listen_port": 9090 }],
        "outbounds": [
            { "type": "selector", "tag": "手动切换", "outbounds": ["direct", "神秘节点"] },
            { "type": "direct", "tag": "direct" },
            { "type": "unknown-proto", "tag": "神秘节点", "server": "x", "server_port": 1 }
        ],
        "route": { "rules": [], "final": "direct" }
    });
    let compiled = compile_config(&singbox, &app_config).expect("编译失败");
    assert_eq!(compiled.proxy_count, 0);
    assert_eq!(compiled.skipped_nodes.len(), 1);
    assert_eq!(compiled.config["external-controller"], "127.0.0.1:9090");
    assert_eq!(compiled.config["proxy-groups"][0]["proxies"][0], "DIRECT");
    assert_eq!(
        compiled.config["rules"].as_array().unwrap().last().unwrap(),
        "MATCH,DIRECT"
    );
}

#[test]
fn compiled_yaml_passes_real_mihomo_check_when_binary_is_provided() {
    let Ok(binary) = std::env::var("MIHOMO_BIN") else {
        return;
    };
    let app_config = AppConfig::default();
    let nodes = vec![
        json!({
            "tag": "节点 A",
            "type": "vless",
            "server": "a.example.com",
            "server_port": 443,
            "uuid": "11111111-1111-1111-1111-111111111111",
            "tls": {
                "enabled": true,
                "server_name": "a.example.com",
                "utls": { "enabled": true, "fingerprint": "chrome" }
            }
        }),
        json!({
            "tag": "节点 B",
            "type": "hysteria2",
            "server": "b.example.com",
            "server_port": 443,
            "password": "secret",
            "tls": { "enabled": true, "server_name": "b.example.com" }
        }),
    ];
    let singbox = generated_config(&app_config, nodes);
    let compiled = compile_config(&singbox, &app_config).expect("编译失败");
    let path = std::env::temp_dir().join(format!("mihomo-core-check-{}.yaml", std::process::id()));
    std::fs::write(&path, &compiled.yaml).expect("写入临时配置失败");
    if let Ok(dump_path) = std::env::var("MIHOMO_DUMP_PATH") {
        std::fs::write(dump_path, &compiled.yaml).expect("写入导出配置失败");
    }
    let output = std::process::Command::new(binary)
        .args(["-t", "-f", path.to_string_lossy().as_ref()])
        .output()
        .expect("启动 mihomo 失败");
    let _ = std::fs::remove_file(&path);
    assert!(
        output.status.success(),
        "mihomo -t 校验失败:\nstdout: {}\nstderr: {}\nyaml:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        compiled.yaml
    );
}

#[test]
fn parses_interval_and_fake_ip_helpers() {
    assert_eq!(parse_interval_seconds("3m"), 180);
    assert_eq!(parse_interval_seconds("30s"), 30);
    assert_eq!(parse_interval_seconds("90"), 90);
}
