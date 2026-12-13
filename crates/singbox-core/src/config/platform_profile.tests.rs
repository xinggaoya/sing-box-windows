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
