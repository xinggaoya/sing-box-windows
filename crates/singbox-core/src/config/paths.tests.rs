//! 路径注入（[`GenPaths`]）的回归测试。
//!
//! 共享核心不能自己去读桌面端的全局状态：内核工作目录与 rule-set 本地缓存目录
//! 由调用方注入。这里的测试守住两条语义：
//!
//! 1. 路径**缺失**时，配置里**不写**对应字段（`log.output` / `initial_path`）；
//! 2. 路径**存在**时，写出的路径与注入的目录一致。

use super::*;
use crate::config::common::ensure_kernel_log_output;
use crate::config::config_generator::generate_base_config;
use crate::model::state_model::AppConfig;
use serde_json::{json, Value};
use std::path::PathBuf;

#[test]
fn generate_base_config_without_paths_omits_log_output_and_initial_path() {
    let config = generate_base_config(&AppConfig::default(), &GenPaths::default());

    // log 段必须存在：若整段被丢掉，下面的断言会退化成恒真而抓不到回归
    let log = config
        .get("log")
        .and_then(Value::as_object)
        .expect("log 段应存在");
    assert!(
        !log.contains_key("output"),
        "路径缺失时不应写 log.output，实际: {:?}",
        log
    );

    let rule_sets = config["route"]["rule_set"]
        .as_array()
        .expect("route.rule_set 应为数组");
    // rule_set 不能为空：否则循环体不执行，断言同样会退化成恒真
    assert!(!rule_sets.is_empty(), "route.rule_set 不应为空");
    for rs in rule_sets {
        assert!(
            rs.get("initial_path").is_none(),
            "rule-set 缓存目录缺失时不应写 initial_path，实际: {}",
            rs
        );
    }
}

#[test]
fn generate_base_config_with_paths_writes_log_output_and_initial_path() {
    let kernel_dir = PathBuf::from("/tmp/kernel-dir");
    let cache_dir = PathBuf::from("/tmp/rs-cache");
    let paths = GenPaths {
        kernel_work_dir: Some(kernel_dir.clone()),
        rule_set_cache_dir: Some(cache_dir.clone()),
    };

    let config = generate_base_config(&AppConfig::default(), &paths);

    // 期望值用 Path::join 拼：Windows 上分隔符是 `\`，写死 `/` 会误判。
    assert_eq!(
        config["log"]["output"],
        json!(kernel_dir
            .join("sing-box.log")
            .to_string_lossy()
            .to_string())
    );

    let rs = &config["route"]["rule_set"].as_array().unwrap()[0];
    let tag = rs["tag"].as_str().unwrap();
    assert_eq!(
        rs["initial_path"],
        json!(cache_dir
            .join(format!("{}.srs", tag))
            .to_string_lossy()
            .to_string())
    );
}

#[test]
fn ensure_kernel_log_output_omits_output_when_kernel_work_dir_is_missing() {
    let mut config_obj = serde_json::Map::new();

    ensure_kernel_log_output(&mut config_obj, None);

    let log = config_obj
        .get("log")
        .and_then(Value::as_object)
        .expect("log 应存在");
    assert!(
        !log.contains_key("output"),
        "内核工作目录缺失时不应写 log.output，实际: {:?}",
        log
    );
    // 其余 log 字段照常补齐
    assert!(log.contains_key("disabled"));
    assert!(log.contains_key("level"));
    assert!(log.contains_key("timestamp"));
}

#[test]
fn ensure_kernel_log_output_writes_output_when_kernel_work_dir_is_present() {
    let mut config_obj = serde_json::Map::new();
    let kernel_dir = PathBuf::from("/tmp/kernel-dir");

    ensure_kernel_log_output(&mut config_obj, Some(&kernel_dir));

    let log = config_obj
        .get("log")
        .and_then(Value::as_object)
        .expect("log 应存在");
    assert_eq!(
        log.get("output").and_then(Value::as_str),
        Some(kernel_dir.join("sing-box.log").to_string_lossy().as_ref())
    );
}
