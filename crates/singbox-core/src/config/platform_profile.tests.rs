//! 平台 profile 对配置输出的影响（守护测试）。
//!
//! 这些用例守住 A1 的核心契约：
//! 1. **桌面 profile 的输出与平台抽象引入前逐字节一致**（零行为变化）；
//! 2. **移动端 profile 真的改变了输出**（不是形参没人验证）；
//! 3. **生成路径与补丁路径一致**——不出现「订阅更新写出的配置」与
//!    「全新生成的配置」在 `services` 字段上分叉。

use crate::config::config_intent::ConfigIntent;
use crate::config::paths::GenPaths;
use crate::model::state_model::AppConfig;
use crate::platform::{Platform, PlatformProfile};
use serde_json::{json, Value};
use std::path::PathBuf;

fn test_gen_paths() -> GenPaths {
    GenPaths {
        kernel_work_dir: Some(PathBuf::from("test-kernel-work-dir")),
        rule_set_cache_dir: None,
    }
}

fn services_of(config: &Value) -> Option<&Vec<Value>> {
    config.get("services").and_then(|v| v.as_array())
}

/// 桌面 profile：配置里必须有 api service（桌面端靠它提供 gRPC-Web）。
#[test]
fn desktop_profile_writes_api_service() {
    let profile = PlatformProfile::desktop();
    let config = crate::config::config_generator::generate_base_config_with_profile(
        &AppConfig::default(),
        &test_gen_paths(),
        &profile,
    );

    let services = services_of(&config).expect("桌面 profile 应写出 services");
    assert_eq!(services.len(), 1, "桌面只应有 api 一个 service");
    assert_eq!(
        services[0].get("type").and_then(|v| v.as_str()),
        Some("api")
    );
}

/// 移动端 profile：**不写** api service。
///
/// 进程内 libbox 自带 `CommandServer`（`command.sock` + 原生 gRPC），
/// 多开一个 gRPC-Web 端口既没用又扩大攻击面。
#[test]
fn mobile_profile_omits_api_service() {
    let profile = PlatformProfile::mobile(Platform::Android);
    let config = crate::config::config_generator::generate_base_config_with_profile(
        &AppConfig::default(),
        &test_gen_paths(),
        &profile,
    );

    assert!(
        services_of(&config).is_none(),
        "移动端不应写 services（实际：{:?}）",
        config.get("services")
    );
}

/// 桌面 profile 的输出必须与「平台抽象引入前」逐字段一致。
///
/// 这是「桌面端零行为变化」的护栏：一旦有人改了桌面默认值，
/// 黄金样本之外还有这道断言兜底（黄金样本只覆盖 4 组配置）。
#[test]
fn desktop_profile_output_matches_legacy_default() {
    let app_config = AppConfig::default();

    // 旧路径：不带平台 profile（等价于桌面语义）
    let legacy =
        crate::config::config_generator::generate_base_config(&app_config, &test_gen_paths());

    // 新路径：显式桌面 profile
    let desktop = crate::config::config_generator::generate_base_config_with_profile(
        &app_config,
        &test_gen_paths(),
        &PlatformProfile::desktop(),
    );

    assert_eq!(
        legacy, desktop,
        "桌面 profile 的输出必须与引入平台抽象前完全一致"
    );
}

/// 补丁路径必须与生成路径一致地对待 api service。
///
/// 否则「订阅更新写出的配置」与「全新生成的配置」会在 `services` 上分叉。
#[test]
fn patch_path_respects_platform_profile() {
    let app_config = AppConfig::default();

    // 移动端：补丁后不应出现 services
    let mut mobile_config = json!({ "log": {}, "inbounds": [], "outbounds": [] });
    let mobile_intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    let ownership = crate::config::ownership::Ownership::inferred(&mobile_config);
    crate::config::settings_patch::apply_intent_to_config(
        &mut mobile_config,
        &mobile_intent,
        &ownership,
        &test_gen_paths(),
    );
    assert!(
        services_of(&mobile_config).is_none(),
        "移动端补丁路径不应写 services（实际：{:?}）",
        mobile_config.get("services")
    );

    // 桌面：补丁后应有 api service
    let mut desktop_config = json!({ "log": {}, "inbounds": [], "outbounds": [] });
    let desktop_intent =
        ConfigIntent::from_app_config(&app_config).with_platform(&PlatformProfile::desktop());
    let desktop_ownership = crate::config::ownership::Ownership::inferred(&desktop_config);
    crate::config::settings_patch::apply_intent_to_config(
        &mut desktop_config,
        &desktop_intent,
        &desktop_ownership,
        &test_gen_paths(),
    );
    let services = services_of(&desktop_config).expect("桌面补丁路径应写出 services");
    assert_eq!(
        services[0].get("type").and_then(|v| v.as_str()),
        Some("api")
    );
}

/// 订阅更新路径（生成骨架 + 注入节点）也必须尊重平台 profile。
///
/// 这是移动端最常见的一条路径：用户在「订阅」页点更新 → 活动配置被整份重写。
/// 若这条路径不写 profile，移动端就会开出一个无鉴权的 gRPC 控制端口。
#[test]
fn node_generation_path_respects_platform_profile() {
    let app_config = AppConfig::default();
    let nodes = vec![json!({
        "type": "shadowsocks",
        "tag": "test-node",
        "server": "example.com",
        "server_port": 8388,
        "method": "aes-256-gcm",
        "password": "secret"
    })];

    // 移动端：节点注入路径不应产生 services
    let mobile = crate::config::config_generator::generate_config_with_nodes(
        &app_config,
        &nodes,
        &test_gen_paths(),
        &PlatformProfile::mobile(Platform::Android),
    )
    .expect("生成失败");
    assert!(
        services_of(&mobile).is_none(),
        "移动端订阅路径不应写 services（实际：{:?}）",
        mobile.get("services")
    );
    assert_eq!(
        tun_inbounds_of(&mobile)
            .first()
            .and_then(|tun| tun.get("stack"))
            .and_then(|v| v.as_str()),
        Some("gvisor"),
        "移动端订阅路径生成的 TUN 也必须使用 gvisor 协议栈"
    );

    // 桌面端：保持原有行为（写 api service）
    let desktop = crate::config::config_generator::generate_config_with_nodes(
        &app_config,
        &nodes,
        &test_gen_paths(),
        &PlatformProfile::desktop(),
    )
    .expect("生成失败");
    let services = services_of(&desktop).expect("桌面端应写出 services");
    assert_eq!(
        services[0].get("type").and_then(|v| v.as_str()),
        Some("api"),
        "桌面端订阅路径仍应写 api service"
    );
}

/// 移动端补丁路径必须**清除**历史配置里已有的 api service。
///
/// 只「不新增」是不够的：桌面端写的配置、或早期移动端版本写的配置，
/// 可能已经带着 `type: "api"`。安卓上 127.0.0.1 是跨应用共享的 loopback，
/// 留着就等于开着一个无鉴权的内核控制端口。
#[test]
fn mobile_patch_removes_existing_api_service() {
    let app_config = AppConfig::default();
    let mut config = json!({
        "log": {},
        "inbounds": [],
        "outbounds": [],
        "services": [
            { "type": "api", "listen": "127.0.0.1", "listen_port": 12081 }
        ]
    });

    let intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    let ownership = crate::config::ownership::Ownership::inferred(&config);
    crate::config::settings_patch::apply_intent_to_config(
        &mut config,
        &intent,
        &ownership,
        &test_gen_paths(),
    );

    assert!(
        services_of(&config).is_none(),
        "移动端补丁后不应残留 api service（实际：{:?}）",
        config.get("services")
    );
}

/// 移动端的「只改端口」补丁路径也必须清除残留的 api service。
///
/// 这条路径处理的是**外来配置**（用户导入的第三方配置）——
/// 别人给的配置里可能带着 `type: "api"`，不清掉就会在安卓上
/// 开出一个无鉴权的内核控制端口。
#[test]
fn mobile_ports_only_patch_removes_existing_api_service() {
    let app_config = AppConfig::default();
    let mut config = json!({
        "inbounds": [{ "type": "mixed", "tag": "mixed-in", "listen_port": 1080 }],
        "services": [
            { "type": "api", "listen": "127.0.0.1", "listen_port": 12081 }
        ]
    });

    let intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    crate::config::settings_patch::apply_port_settings_only_with_intent(&mut config, &intent);

    assert!(
        services_of(&config).is_none(),
        "移动端「只改端口」补丁后不应残留 api service（实际：{:?}）",
        config.get("services")
    );

    // 桌面端行为不变：只改端口，**不**补也不删 api service
    let mut desktop_config = json!({
        "inbounds": [{ "type": "mixed", "tag": "mixed-in", "listen_port": 1080 }],
        "services": [
            { "type": "api", "listen": "127.0.0.1", "listen_port": 12081 }
        ]
    });
    let desktop_intent =
        ConfigIntent::from_app_config(&app_config).with_platform(&PlatformProfile::desktop());
    crate::config::settings_patch::apply_port_settings_only_with_intent(
        &mut desktop_config,
        &desktop_intent,
    );
    assert!(
        services_of(&desktop_config).is_some(),
        "桌面端「只改端口」补丁不应动 services"
    );
}

fn tun_inbounds_of(config: &Value) -> Vec<&Value> {
    config
        .get("inbounds")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter(|inbound| inbound.get("type").and_then(|v| v.as_str()) == Some("tun"))
                .collect()
        })
        .unwrap_or_default()
}

/// 移动端**必须**有 TUN inbound，即使 `AppConfig.tun_enabled` 是 false。
///
/// 这是「VPN 连上了但不代理流量」的根因：libbox 只有在配置里有 `tun`
/// 时才会回调 `PlatformInterface.openTun`，`VpnService` 才会 `establish()`。
/// 移动端 UI 又把 TUN 开关隐藏了（`supports_system_proxy` 恒 false），
/// 用户没有任何途径把它打开。
#[test]
fn mobile_profile_forces_tun_inbound() {
    let app_config = AppConfig::default();
    assert!(!app_config.tun_enabled, "前置：默认配置的 TUN 是关闭的");

    let mobile = crate::config::config_generator::generate_base_config_with_profile(
        &app_config,
        &test_gen_paths(),
        &PlatformProfile::mobile(Platform::Android),
    );
    assert_eq!(
        tun_inbounds_of(&mobile).len(),
        1,
        "移动端生成路径必须强制带一条 tun inbound（实际：{:?}）",
        mobile.get("inbounds")
    );

    // 桌面端行为不变：用户没开 TUN 就没有 tun inbound
    let desktop = crate::config::config_generator::generate_base_config_with_profile(
        &app_config,
        &test_gen_paths(),
        &PlatformProfile::desktop(),
    );
    assert!(
        tun_inbounds_of(&desktop).is_empty(),
        "桌面端不应被强制加 tun inbound（实际：{:?}）",
        desktop.get("inbounds")
    );
}

/// 外来配置（订阅原始配置）只打端口补丁时，移动端也必须补出 TUN。
///
/// 第三方订阅配置通常只有 mixed/http inbound。少了这一步，
/// 「使用原始配置」模式下 VPN 同样不会接管流量。
#[test]
fn mobile_ports_only_patch_adds_missing_tun() {
    let app_config = AppConfig::default();
    let mut mobile_config = json!({
        "inbounds": [{ "type": "mixed", "tag": "mixed-in", "listen_port": 1080 }],
        "outbounds": []
    });
    let mobile_intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    crate::config::settings_patch::apply_port_settings_only_with_intent(
        &mut mobile_config,
        &mobile_intent,
    );
    assert_eq!(
        tun_inbounds_of(&mobile_config).len(),
        1,
        "移动端「只改端口」补丁必须补出 tun inbound（实际：{:?}）",
        mobile_config.get("inbounds")
    );

    // 桌面端行为不变：只改端口，不补 tun
    let mut desktop_config = json!({
        "inbounds": [{ "type": "mixed", "tag": "mixed-in", "listen_port": 1080 }],
        "outbounds": []
    });
    let desktop_intent =
        ConfigIntent::from_app_config(&app_config).with_platform(&PlatformProfile::desktop());
    crate::config::settings_patch::apply_port_settings_only_with_intent(
        &mut desktop_config,
        &desktop_intent,
    );
    assert!(
        tun_inbounds_of(&desktop_config).is_empty(),
        "桌面端「只改端口」补丁不应补 tun inbound（实际：{:?}）",
        desktop_config.get("inbounds")
    );
}

/// 已有 tun inbound 时不能重复插入（用户可能写了自定义地址 / 排除规则）。
///
/// 唯一会被平台要求改写的是 `stack`（见 `mobile_ports_only_patch_forces_existing_tun_stack`），
/// 其余字段（tag / mtu / 地址）必须原样保留。
#[test]
fn mobile_ports_only_patch_keeps_existing_tun() {
    let app_config = AppConfig::default();
    let mut config = json!({
        "inbounds": [
            { "type": "mixed", "tag": "mixed-in", "listen_port": 1080 },
            { "type": "tun", "tag": "my-custom-tun", "mtu": 9000 }
        ],
        "outbounds": []
    });

    let intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    crate::config::settings_patch::apply_port_settings_only_with_intent(&mut config, &intent);

    let tun = tun_inbounds_of(&config);
    assert_eq!(tun.len(), 1, "不应重复插入 tun inbound");
    assert_eq!(
        tun[0].get("tag").and_then(|v| v.as_str()),
        Some("my-custom-tun"),
        "已有的 tun inbound 必须保留用户自定义的 tag"
    );
    assert_eq!(
        tun[0].get("mtu").and_then(|v| v.as_u64()),
        Some(9000),
        "已有的 tun inbound 必须保留用户配置的 MTU"
    );
}

/// 移动端 TUN 必须使用 `gvisor` 协议栈。
///
/// `system` / `mixed` 的 TCP 走内核 socketpair 转发，实测在 Android 上
/// TCP 连接全部超时（只有走 UDP/QUIC 的浏览器还能上网）。
/// 这是平台事实，不是用户选项：设置里即使保存了 `system` / `mixed`
/// 也不生效，必须以平台事实覆盖。
#[test]
fn mobile_profile_forces_gvisor_stack() {
    for configured in ["system", "mixed", "gvisor"] {
        let app_config = AppConfig {
            tun_stack: configured.to_string(),
            ..Default::default()
        };

        let mobile = crate::config::config_generator::generate_base_config_with_profile(
            &app_config,
            &test_gen_paths(),
            &PlatformProfile::mobile(Platform::Android),
        );

        let tun = tun_inbounds_of(&mobile);
        assert_eq!(tun.len(), 1, "移动端必须有一条 tun inbound");
        assert_eq!(
            tun[0].get("stack").and_then(|v| v.as_str()),
            Some("gvisor"),
            "移动端无论配置里写什么，TUN 栈都必须是 gvisor（配置值：{}）",
            configured
        );
    }
}

/// 桌面端仍然尊重用户配置的协议栈（不能被移动端的平台事实带偏）。
#[test]
fn desktop_profile_keeps_configured_tun_stack() {
    let app_config = AppConfig {
        tun_enabled: true,
        tun_stack: "system".to_string(),
        ..Default::default()
    };

    let desktop = crate::config::config_generator::generate_base_config_with_profile(
        &app_config,
        &test_gen_paths(),
        &PlatformProfile::desktop(),
    );

    let tun = tun_inbounds_of(&desktop);
    assert_eq!(tun.len(), 1, "桌面端开启 TUN 后应有一条 tun inbound");
    assert_eq!(
        tun[0].get("stack").and_then(|v| v.as_str()),
        Some("system"),
        "桌面端必须保留用户配置的协议栈"
    );
}

/// 外来配置里已经存在的 tun inbound 也要在移动端被修正为 gvisor。
///
/// 「使用订阅原始配置」只走 `apply_port_settings_only_with_intent`，
/// 不会重建 inbounds；历史配置或第三方配置里的 `system` / `mixed`
/// 会让 Android 上所有 TCP 连接超时。
#[test]
fn mobile_ports_only_patch_forces_existing_tun_stack() {
    let app_config = AppConfig::default();
    let mut config = json!({
        "inbounds": [
            { "type": "tun", "tag": "custom-tun", "stack": "mixed" }
        ],
        "outbounds": []
    });
    let intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    crate::config::settings_patch::apply_port_settings_only_with_intent(&mut config, &intent);

    let tun = tun_inbounds_of(&config);
    assert_eq!(tun.len(), 1, "不应重复插入 tun inbound");
    assert_eq!(
        tun[0].get("stack").and_then(|v| v.as_str()),
        Some("gvisor"),
        "移动端已有 tun inbound 的协议栈必须被修正为 gvisor"
    );

    // 桌面端行为不变：外来配置的 tun 原样保留
    let mut desktop_config = json!({
        "inbounds": [
            { "type": "tun", "tag": "custom-tun", "stack": "mixed" }
        ],
        "outbounds": []
    });
    let desktop_intent =
        ConfigIntent::from_app_config(&app_config).with_platform(&PlatformProfile::desktop());
    crate::config::settings_patch::apply_port_settings_only_with_intent(
        &mut desktop_config,
        &desktop_intent,
    );
    let desktop_tun = tun_inbounds_of(&desktop_config);
    assert_eq!(
        desktop_tun[0].get("stack").and_then(|v| v.as_str()),
        Some("mixed"),
        "桌面端不得改写外来配置的协议栈"
    );
}

/// 拥有的配置走完整补丁路径时，移动端同样必须保留 TUN。
#[test]
fn mobile_patch_path_keeps_tun_inbound() {
    let app_config = AppConfig::default();
    let mut config = json!({ "log": {}, "inbounds": [], "outbounds": [] });
    let intent = ConfigIntent::from_app_config(&app_config)
        .with_platform(&PlatformProfile::mobile(Platform::Android));
    let ownership = crate::config::ownership::Ownership::inferred(&config);
    crate::config::settings_patch::apply_intent_to_config(
        &mut config,
        &intent,
        &ownership,
        &test_gen_paths(),
    );

    assert_eq!(
        tun_inbounds_of(&config).len(),
        1,
        "移动端完整补丁路径必须写出 tun inbound（实际：{:?}）",
        config.get("inbounds")
    );
}
