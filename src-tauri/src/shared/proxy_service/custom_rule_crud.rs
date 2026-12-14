//! 自定义规则 CRUD（issue #62）
//!
//! 走「写配置文件 + 重启内核」路径，不依赖 gRPC：
//! 自定义规则的生命周期与内核默认规则完全不同 —— 自定义规则持久化到本地并写入
//! 本程序生成的配置；内核默认规则的启停走 gRPC（运行时、不持久化）。
//! 两者在 UI 与代码里必须明确区分。

use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, get_enhanced_storage, EnhancedStorageService,
};
use chrono::Utc;
use serde_json::Value;
use singbox_core::config::common::normalize_default_outbound;
use singbox_core::config::config_generator::inject_custom_rules;
use singbox_core::model::custom_rule::{
    CustomRule, CustomRuleAction, CustomRuleMatchType, STORAGE_KEY,
};
use singbox_core::model::state_model::AppConfig;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tauri::AppHandle;
use tracing::{info, warn};

#[tauri::command]
pub async fn list_custom_rules(app_handle: AppHandle) -> Result<Vec<CustomRule>, String> {
    let storage = get_enhanced_storage(&app_handle)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let rules: Option<Vec<CustomRule>> = storage
        .load_generic_config(STORAGE_KEY)
        .await
        .map_err(|e| format!("读取自定义规则失败: {}", e))?;
    let mut rules = rules.unwrap_or_default();
    rules.sort_by_key(|r| r.created_at);
    Ok(rules)
}

#[tauri::command]
pub async fn add_custom_rule(
    app_handle: AppHandle,
    match_type: CustomRuleMatchType,
    payload: String,
    action: CustomRuleAction,
    note: Option<String>,
) -> Result<CustomRule, String> {
    if payload.trim().is_empty() {
        return Err("匹配内容不能为空".to_string());
    }
    let storage = get_enhanced_storage(&app_handle)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let mut rules: Vec<CustomRule> = storage
        .load_generic_config(STORAGE_KEY)
        .await
        .map_err(|e| format!("读取自定义规则失败: {}", e))?
        .unwrap_or_default();

    let now = Utc::now();
    let rule = CustomRule {
        id: uuid_v4(),
        enabled: true,
        match_type,
        payload,
        action,
        outbound: None,
        note,
        created_at: now,
        updated_at: now,
    };
    rules.push(rule.clone());
    storage
        .save_generic_config(STORAGE_KEY, &rules)
        .await
        .map_err(|e| format!("保存自定义规则失败: {}", e))?;
    inject_into_active_config(&app_handle).await;
    Ok(rule)
}

#[tauri::command]
pub async fn update_custom_rule(
    app_handle: AppHandle,
    id: String,
    match_type: CustomRuleMatchType,
    payload: String,
    action: CustomRuleAction,
    note: Option<String>,
) -> Result<(), String> {
    if payload.trim().is_empty() {
        return Err("匹配内容不能为空".to_string());
    }
    let storage = get_enhanced_storage(&app_handle)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let mut rules: Vec<CustomRule> = storage
        .load_generic_config(STORAGE_KEY)
        .await
        .map_err(|e| format!("读取自定义规则失败: {}", e))?
        .unwrap_or_default();

    let target = rules
        .iter_mut()
        .find(|r| r.id == id)
        .ok_or_else(|| "未找到对应的规则".to_string())?;
    target.match_type = match_type;
    target.payload = payload;
    target.action = action;
    target.note = note;
    target.updated_at = Utc::now();

    storage
        .save_generic_config(STORAGE_KEY, &rules)
        .await
        .map_err(|e| format!("保存自定义规则失败: {}", e))?;
    inject_into_active_config(&app_handle).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_custom_rule(app_handle: AppHandle, id: String) -> Result<(), String> {
    let storage = get_enhanced_storage(&app_handle)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let mut rules: Vec<CustomRule> = storage
        .load_generic_config(STORAGE_KEY)
        .await
        .map_err(|e| format!("读取自定义规则失败: {}", e))?
        .unwrap_or_default();
    let before = rules.len();
    rules.retain(|r| r.id != id);
    if rules.len() == before {
        return Err("未找到对应的规则".to_string());
    }
    storage
        .save_generic_config(STORAGE_KEY, &rules)
        .await
        .map_err(|e| format!("保存自定义规则失败: {}", e))?;
    inject_into_active_config(&app_handle).await;
    Ok(())
}

#[tauri::command]
pub async fn toggle_custom_rule(app_handle: AppHandle, id: String) -> Result<(), String> {
    let storage = get_enhanced_storage(&app_handle)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let mut rules: Vec<CustomRule> = storage
        .load_generic_config(STORAGE_KEY)
        .await
        .map_err(|e| format!("读取自定义规则失败: {}", e))?
        .unwrap_or_default();
    let target = rules
        .iter_mut()
        .find(|r| r.id == id)
        .ok_or_else(|| "未找到对应的规则".to_string())?;
    target.enabled = !target.enabled;
    target.updated_at = Utc::now();
    storage
        .save_generic_config(STORAGE_KEY, &rules)
        .await
        .map_err(|e| format!("保存自定义规则失败: {}", e))?;
    inject_into_active_config(&app_handle).await;
    Ok(())
}

async fn inject_into_active_config(app_handle: &AppHandle) {
    if let Err(e) = inject_into_active_config_inner(app_handle).await {
        warn!("自定义规则注入活动配置失败（不影响持久化）: {}", e);
    }
}

/// 规则增删改后的注入入口。
///
/// 复用 [`reapply_custom_rules`]，避免"编辑规则"与"写盘后重注入"两套逻辑漂移。
async fn inject_into_active_config_inner(app_handle: &AppHandle) -> Result<(), String> {
    let injected = reapply_custom_rules(app_handle).await?;
    info!("已把 {} 条自定义规则注入活动配置", injected);
    Ok(())
}

/// 重新把自定义规则应用到**指定**的配置文件（幂等）。
///
/// 为什么要单独抽一个"按路径"的入口：
/// 订阅下载是"先写文件、后把该路径登记为活动配置"，写盘那一刻
/// `active_config_path` 还指向旧文件；只按活动路径注入会漏掉刚写好的新文件。
///
/// 语义约定：
/// - 配置文件不存在 → 返回 0（内核刚装好、还没生成配置属于正常情况，不该报错）；
/// - 该配置处于「使用原始配置」模式 → 跳过，返回 0（不改写用户导入的原始配置）；
/// - 注入失败 → 返回 `Err`，由调用方决定是否降级（调用方一律只 warn，不阻断主流程）。
pub async fn reapply_custom_rules_to(
    app_handle: &AppHandle,
    config_path: &Path,
) -> Result<usize, String> {
    let storage = get_enhanced_storage(app_handle)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("读取应用配置失败: {}", e))?;

    if is_config_use_original(&storage, &app_config, config_path).await {
        info!(
            "配置 {:?} 处于原始配置模式，跳过自定义规则注入",
            config_path
        );
        return Ok(0);
    }

    if !config_path.exists() {
        return Ok(0);
    }

    let rules = load_custom_rules(&storage).await?;
    let default_outbound = normalize_default_outbound(&app_config);
    inject_custom_rules_into_file(config_path, &rules, default_outbound)?;
    Ok(count_effective_rules(&rules, default_outbound))
}

/// 重新把自定义规则应用到**当前活动配置文件**（幂等）。
///
/// 这是所有"写活动配置文件"出口的公共收尾动作：
/// 自定义规则只存在于数据库 + 活动配置的 `route.rules` 里，
/// 任何整份重写活动配置的路径（订阅下载/切换、备份恢复……）都会把规则悄悄抹掉，
/// 而数据库里规则仍是启用状态 —— 用户以为规则还在，实际早已失效。
/// 写完配置后调用一次，规则就一定在文件里。
///
/// 返回值：真正被写进配置的规则条数（0 表示无需注入或没有可用规则）。
pub async fn reapply_custom_rules(app_handle: &AppHandle) -> Result<usize, String> {
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("读取应用配置失败: {}", e))?;

    let active_path = match app_config.active_config_path.as_deref() {
        Some(path) if !path.trim().is_empty() => path.trim(),
        // 还没有活动配置：没有可注入的目标，直接返回。
        _ => return Ok(0),
    };

    reapply_custom_rules_to(app_handle, Path::new(active_path)).await
}

/// 读取数据库里保存的全部自定义规则（不做启用过滤）。
async fn load_custom_rules(
    storage: &Arc<EnhancedStorageService>,
) -> Result<Vec<CustomRule>, String> {
    let rules: Option<Vec<CustomRule>> = storage
        .load_generic_config(STORAGE_KEY)
        .await
        .map_err(|e| format!("读取自定义规则失败: {}", e))?;
    Ok(rules.unwrap_or_default())
}

/// 统计真正会被写进配置的规则条数（启用且内容非空），与注入结果保持一致。
fn count_effective_rules(rules: &[CustomRule], default_outbound: &str) -> usize {
    rules
        .iter()
        .filter(|rule| rule.to_route_rule(default_outbound).is_some())
        .count()
}

fn inject_custom_rules_into_file(
    config_path: &std::path::Path,
    rules: &[CustomRule],
    default_outbound: &str,
) -> Result<(), String> {
    let live_content =
        fs::read_to_string(config_path).map_err(|e| format!("读取配置失败: {}", e))?;
    let injected_path = config_path.with_extension("injected");
    let base_path = config_path.with_extension("base");

    // 计算干净基线（不含已注入的自定义规则）：
    // 1) 有 .injected 注入台账 → 基线 = 当前 live 内容剔除台账记录的注入规则。
    //    旧方案用一次性 .base 快照,订阅更新 / 端口修改 / 设置 patch 对 live 配置的
    //    修改会在下一次规则编辑时被旧快照静默回退;按台账"先剔除再注入"则永远以
    //    live 配置的最新内容为基线,其他写入方的修改得以保留。
    // 2) 无台账但有历史 .base → 沿用 .base（迁移路径,写完台账后删除）。
    // 3) 都没有 → live 本身就是干净基线（首次注入）。
    let baseline_content = if injected_path.exists() {
        let injected_values: Vec<Value> = fs::read_to_string(&injected_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        strip_injected_rules(&live_content, &injected_values)?
    } else if base_path.exists() {
        fs::read_to_string(&base_path).map_err(|e| format!("读取 .base 备份失败: {}", e))?
    } else {
        live_content.clone()
    };

    let mut config: Value =
        serde_json::from_str(&baseline_content).map_err(|e| format!("解析配置基线失败: {}", e))?;
    inject_custom_rules(&mut config, rules, default_outbound);
    let serialized =
        serde_json::to_string_pretty(&config).map_err(|e| format!("序列化配置失败: {}", e))?;

    // 先写台账再写配置：若中途崩溃,台账"超前"（记录了未实际写入的规则）是良性的——
    // 下次剔除时这些规则不在 live 里,剔除是空操作;反过来则可能漏剔导致重复注入。
    let injected_now: Vec<Value> = rules
        .iter()
        .filter_map(|r| r.to_route_rule(default_outbound))
        .collect();
    fs::write(
        &injected_path,
        serde_json::to_string(&injected_now).map_err(|e| format!("序列化注入台账失败: {}", e))?,
    )
    .map_err(|e| format!("写入注入台账失败: {}", e))?;
    fs::write(config_path, serialized).map_err(|e| format!("写入配置文件失败: {}", e))?;

    // 台账已接管幂等性,历史 .base 快照不再需要
    if base_path.exists() {
        let _ = fs::remove_file(&base_path);
    }
    Ok(())
}

/// 从配置内容中剔除与 `injected` 完全相同的路由规则（serde_json::Value 的对象比较
/// 与键序无关）,得到干净基线。
fn strip_injected_rules(content: &str, injected: &[Value]) -> Result<String, String> {
    if injected.is_empty() {
        return Ok(content.to_string());
    }
    let mut config: Value =
        serde_json::from_str(content).map_err(|e| format!("解析配置失败: {}", e))?;
    if let Some(rules_arr) = config
        .get_mut("route")
        .and_then(|r| r.get_mut("rules"))
        .and_then(|r| r.as_array_mut())
    {
        rules_arr.retain(|rule| !injected.iter().any(|inj| inj == rule));
    }
    serde_json::to_string_pretty(&config).map_err(|e| format!("序列化配置失败: {}", e))
}

async fn is_active_config_use_original(
    storage: &Arc<crate::shared::storage::enhanced_storage_service::EnhancedStorageService>,
    app_config: &singbox_core::model::state_model::AppConfig,
) -> bool {
    let active_path = match &app_config.active_config_path {
        Some(p) => p,
        None => return false,
    };
    let use_original: Option<bool> = storage
        .load_generic_config("use_original_config")
        .await
        .ok()
        .flatten();
    use_original.unwrap_or(false)
        && storage
            .load_generic_config::<String>(&format!("original_config_path:{}", active_path))
            .await
            .ok()
            .flatten()
            .is_some()
}

/// 判断某份配置是否处于「使用原始配置」模式（这类配置不该被注入自定义规则）。
///
/// 判定来源（两处都要看）：
/// - `subscriptions` 表里该路径对应订阅的 `use_original_config`：这是订阅记录里
///   **真正落库**的字段，`enhanced_storage_service` 决定补丁模式（Full/PortsOnly）时也用它。
/// - `generic_config` 里的历史键（`use_original_config` + `original_config_path:<路径>`）：
///   即既有的 [`is_active_config_use_original`] 判断。
///
/// 为什么两处都要看：历史上第 2 项是唯一判据，但后端从来没有写入过这两个 key，
/// 它实际恒为 `false` —— 只看它会让「原始配置模式」形同虚设，
/// 自定义规则会被写进用户自己导入的原始配置里。
async fn is_config_use_original(
    storage: &Arc<EnhancedStorageService>,
    app_config: &AppConfig,
    config_path: &Path,
) -> bool {
    let is_active = app_config
        .active_config_path
        .as_deref()
        .map(|active| Path::new(active.trim()) == config_path)
        .unwrap_or(false);
    if is_active && is_active_config_use_original(storage, app_config).await {
        return true;
    }

    match storage.get_subscriptions().await {
        Ok(subscriptions) => subscriptions.iter().any(|sub| {
            sub.use_original_config
                && sub
                    .config_path
                    .as_deref()
                    .map(|path| Path::new(path.trim()) == config_path)
                    .unwrap_or(false)
        }),
        Err(error) => {
            // 读不到订阅列表时按"不是原始配置"处理：宁可多注入一次（台账保证幂等），
            // 也不要让规则静默消失。
            warn!("读取订阅列表失败，无法判断配置是否为原始配置: {}", error);
            false
        }
    }
}

/// 生成自定义规则的唯一标识。
///
/// 用真正的 UUID v4（122 位随机数）而不是纳秒时间戳：
/// 时间戳在同一毫秒内的并发新增会撞 id，而 id 是前端编辑/删除规则的定位键。
fn uuid_v4() -> String {
    uuid_v4_impl()
}

fn uuid_v4_impl() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// 造一个唯一的临时目录，避免并行测试互相踩。
    fn temp_test_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "singbox-custom-rule-{}-{}-{}-{}",
            tag,
            std::process::id(),
            nanos,
            seq
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录失败");
        dir
    }

    fn sample_rule(payload: &str) -> CustomRule {
        let now = Utc::now();
        CustomRule {
            id: uuid_v4(),
            enabled: true,
            match_type: CustomRuleMatchType::DomainSuffix,
            payload: payload.to_string(),
            action: CustomRuleAction::Direct,
            outbound: None,
            note: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// 一份"订阅整份重写"之后的基础配置：只有内置规则，没有自定义规则。
    const BASE_CONFIG: &str = r#"{
  "route": {
    "rules": [
      { "rule_set": "geosite-cn", "outbound": "direct" }
    ]
  }
}"#;

    fn read_config(path: &Path) -> Value {
        let content = fs::read_to_string(path).expect("读取配置失败");
        serde_json::from_str(&content).expect("解析配置失败")
    }

    fn route_rules_of(path: &Path) -> Vec<Value> {
        read_config(path)["route"]["rules"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn inject_writes_rule_and_ledger() {
        let dir = temp_test_dir("inject");
        let config_path = dir.join("config.json");
        fs::write(&config_path, BASE_CONFIG).expect("写入基础配置失败");

        let rules = vec![sample_rule("example.com")];
        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("注入失败");

        let route_rules = route_rules_of(&config_path);
        assert_eq!(route_rules.len(), 2, "应当只新增一条自定义规则");
        assert_eq!(route_rules[0]["domain_suffix"][0], "example.com");
        assert_eq!(route_rules[0]["outbound"], "direct");

        // 台账必须存在，否则下次注入无法剔除旧规则（幂等性失效）。
        assert!(config_path.with_extension("injected").exists());
    }

    #[test]
    fn inject_is_idempotent() {
        // 场景：写盘后再注入 → 规则仍在且不重复。
        let dir = temp_test_dir("idempotent");
        let config_path = dir.join("config.json");
        fs::write(&config_path, BASE_CONFIG).expect("写入基础配置失败");

        let rules = vec![sample_rule("example.com")];
        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("首次注入失败");
        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("二次注入失败");
        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("三次注入失败");

        let route_rules = route_rules_of(&config_path);
        let custom_count = route_rules
            .iter()
            .filter(|rule| rule.get("domain_suffix").is_some())
            .count();
        assert_eq!(custom_count, 1, "重复注入不得产生重复规则");
        assert_eq!(route_rules.len(), 2, "内置规则不应丢失");
    }

    #[test]
    fn reinject_after_full_rewrite_restores_rules() {
        // 场景：订阅下载把活动配置整份重写（自定义规则被静默抹掉）→ 再注入一次，规则必须回来。
        let dir = temp_test_dir("rewrite");
        let config_path = dir.join("config.json");
        fs::write(&config_path, BASE_CONFIG).expect("写入基础配置失败");

        let rules = vec![sample_rule("example.com")];
        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("首次注入失败");

        // 模拟订阅整份重写：自定义规则消失，内置规则保留。
        fs::write(&config_path, BASE_CONFIG).expect("重写配置失败");
        assert_eq!(route_rules_of(&config_path).len(), 1);

        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("重写后注入失败");
        let route_rules = route_rules_of(&config_path);
        assert_eq!(route_rules.len(), 2);
        assert_eq!(route_rules[0]["domain_suffix"][0], "example.com");
    }

    #[test]
    fn inject_keeps_other_writers_changes() {
        // 其他写入方（设置补丁 / 端口修改）对配置的修改必须在重新注入后保留。
        let dir = temp_test_dir("other-writer");
        let config_path = dir.join("config.json");
        fs::write(&config_path, BASE_CONFIG).expect("写入基础配置失败");

        let rules = vec![sample_rule("example.com")];
        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("首次注入失败");

        let mut config = read_config(&config_path);
        config["inbounds"] = serde_json::json!([
            { "type": "mixed", "tag": "mixed-in", "listen_port": 7890 }
        ]);
        fs::write(
            &config_path,
            serde_json::to_string_pretty(&config).expect("序列化失败"),
        )
        .expect("改写配置失败");

        inject_custom_rules_into_file(&config_path, &rules, "手动切换").expect("二次注入失败");

        let config = read_config(&config_path);
        assert_eq!(
            config["inbounds"][0]["listen_port"].as_u64(),
            Some(7890),
            "其他写入方的修改必须保留"
        );
        assert_eq!(config["route"]["rules"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn disabled_rule_is_not_injected() {
        let dir = temp_test_dir("disabled");
        let config_path = dir.join("config.json");
        fs::write(&config_path, BASE_CONFIG).expect("写入基础配置失败");

        let mut rule = sample_rule("example.com");
        rule.enabled = false;
        inject_custom_rules_into_file(&config_path, &[rule], "手动切换").expect("注入失败");

        assert_eq!(
            route_rules_of(&config_path).len(),
            1,
            "禁用的规则不应写入配置"
        );
    }

    #[test]
    fn uuid_v4_is_unique_and_well_formed() {
        let first = uuid_v4();
        let second = uuid_v4();
        assert_ne!(first, second, "两次生成的 id 不能相同");
        assert_eq!(first.len(), 36, "应当是标准 UUID 字符串");
        assert_eq!(first.chars().filter(|c| *c == '-').count(), 4);
        // 版本位必须是 4（RFC 4122 v4），不能是时间戳伪装的十六进制串。
        assert_eq!(
            first.split('-').nth(2).unwrap().chars().next().unwrap(),
            '4'
        );
    }
}
