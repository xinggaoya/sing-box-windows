//! 旧安卓应用的数据迁移（仅移动端）。
//!
//! ## 背景
//!
//! 旧安卓应用与本应用**同一个 `applicationId`**（`cn.moncn.sing_box_windows`），
//! 因此 `/data/data/cn.moncn.sing_box_windows/` 下的数据在覆盖升级后**原地保留**。
//! 但两者的存储格式不同：
//!
//! | 内容 | 旧应用 | 本应用 |
//! | --- | --- | --- |
//! | sing-box 配置 | `filesDir/singbox.json` | `{work_dir}/sing-box/config.json` |
//! | 订阅列表 | `filesDir/subscriptions.json` | 数据库 `subscriptions` 表 |
//! | 应用设置 | SharedPreferences `app_settings` | 数据库 `app_config` 表 |
//! | 外观 | SharedPreferences `app_appearance` | 数据库 `theme_config` 表 |
//!
//! ## 迁移策略
//!
//! 1. **工作目录取 `filesDir` 根**（见 `mobile::android::setup`），
//!    这样旧文件就在工作目录下一层，不用跨目录搬。
//! 2. 迁移**只做一次**，用标记文件 `legacy-migrated` 记录。
//! 3. 每类数据独立迁移：**单项失败不阻断其它项**。
//! 4. 旧文件**保留不删**——迁移出错时用户还能拿回原数据，
//!    也方便用户降级回旧应用。
//!
//! SharedPreferences 是 Android 私有 XML，Rust 侧读它很脆；
//! 因此这部分由 Kotlin 侧读取后经插件回传（见 `mobile::android` 的
//! `readLegacySettings` 命令）。

use std::path::Path;

use serde::Deserialize;
use singbox_core::model::state_model::{LocaleConfig, Subscription};
use tauri::AppHandle;

use super::plugin_contract::LegacySettings;

use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, db_get_subscriptions, db_get_theme_config,
    db_save_active_subscription_index, db_save_app_config_internal, db_save_locale_config,
    db_save_subscriptions, db_save_theme_config,
};

/// 旧应用的 sing-box 配置文件名。
pub const LEGACY_CONFIG_FILE: &str = "singbox.json";
/// 旧应用的订阅列表文件名。
pub const LEGACY_SUBSCRIPTIONS_FILE: &str = "subscriptions.json";
/// 迁移完成标记文件名。
pub const MIGRATION_MARKER_FILE: &str = "legacy-migrated";

/// 旧应用的订阅条目。
///
/// 旧应用用 `org.json` 手写 JSON，键名是 **camelCase**
/// （`selectedId` / `lastUpdatedAt` / `lastError` / `isLocal`）。
/// 这里同时接受 camelCase 与 snake_case——前者是旧应用的实际格式，
/// 后者是为了让手工改过的文件也能读。
#[derive(Debug, Clone, Deserialize)]
pub struct LegacySubscription {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, alias = "lastUpdatedAt")]
    pub last_updated_at: Option<i64>,
    #[serde(default, alias = "lastError")]
    pub last_error: Option<String>,
    #[serde(default, alias = "isLocal")]
    pub is_local: bool,
    #[serde(default)]
    pub content: Option<String>,
}

/// 旧应用的订阅列表文件结构。
#[derive(Debug, Clone, Deserialize)]
pub struct LegacySubscriptionState {
    #[serde(default)]
    pub items: Vec<LegacySubscription>,
    /// 旧应用写的是空字符串而不是 null 表示「未选中」
    #[serde(default, alias = "selectedId")]
    pub selected_id: Option<String>,
}

/// 迁移结果（供日志与前端提示）。
#[derive(Debug, Clone, Default)]
pub struct MigrationOutcome {
    /// 是否执行了迁移（已迁移过则为 false）
    pub migrated: bool,
    /// sing-box 配置是否迁移成功
    pub config_migrated: bool,
    /// 订阅是否迁移成功
    pub subscriptions_migrated: bool,
    /// 每类数据的失败原因（成功则为空）
    pub errors: Vec<String>,
}

/// 检查是否已经迁移过。
pub fn already_migrated(work_dir: &Path) -> bool {
    work_dir.join(MIGRATION_MARKER_FILE).exists()
}

/// 标记迁移完成。
fn mark_migrated(work_dir: &Path) -> std::io::Result<()> {
    std::fs::write(
        work_dir.join(MIGRATION_MARKER_FILE),
        format!("migrated_at={}\n", chrono::Utc::now().to_rfc3339()),
    )
}

/// 执行迁移。
///
/// `work_dir` 是移动端的工作目录（= `context.filesDir`）。
pub async fn migrate_legacy_data(work_dir: &Path, app: &AppHandle) -> MigrationOutcome {
    let mut outcome = MigrationOutcome::default();

    if already_migrated(work_dir) {
        return outcome;
    }
    outcome.migrated = true;

    // 1) sing-box 配置
    match migrate_config(work_dir).await {
        Ok(true) => outcome.config_migrated = true,
        Ok(false) => {}
        Err(e) => outcome
            .errors
            .push(format!("迁移 sing-box 配置失败: {}", e)),
    }

    // 2) 订阅列表
    match migrate_subscriptions(work_dir, app).await {
        Ok(true) => outcome.subscriptions_migrated = true,
        Ok(false) => {}
        Err(e) => outcome.errors.push(format!("迁移订阅列表失败: {}", e)),
    }

    // 只有**全部成功**才写标记。
    //
    // 失败项下次启动还会重试——`migrate_config` / `migrate_subscriptions`
    // 都有「目标已存在就跳过」的保护，重跑是幂等的，不会产生重复数据。
    // 若在这里无条件写标记，一次瞬时失败（数据库刚初始化、文件被占用）
    // 就会让用户的订阅列表永久缺失。
    if outcome.errors.is_empty() {
        if let Err(e) = mark_migrated(work_dir) {
            tracing::warn!("写入迁移标记失败: {}", e);
        }
    } else {
        tracing::warn!(
            "旧数据迁移存在失败项，本次不写迁移标记，下次启动重试: {:?}",
            outcome.errors
        );
    }

    outcome
}

/// 把旧的 `singbox.json` 复制到新的活动配置路径。
///
/// 返回 `Ok(false)` 表示没有旧文件或目标已存在（不是错误）。
async fn migrate_config(work_dir: &Path) -> Result<bool, String> {
    let legacy = work_dir.join(LEGACY_CONFIG_FILE);
    if !legacy.exists() {
        return Ok(false);
    }

    let target_dir = crate::constants::paths::get_config_dir();
    std::fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    let target = target_dir.join("config.json");
    if target.exists() {
        // 新配置已经存在（用户在新应用里改过）→ 以新配置为准，不覆盖
        tracing::info!("迁移 sing-box 配置：目标已存在，跳过");
        return Ok(false);
    }

    let content = std::fs::read(&legacy).map_err(|e| e.to_string())?;
    std::fs::write(&target, content).map_err(|e| e.to_string())?;
    tracing::info!(
        "迁移 sing-box 配置: {} → {}",
        legacy.display(),
        target.display()
    );
    Ok(true)
}

/// 把旧的 `subscriptions.json` 导入数据库。
///
/// 返回 `Ok(false)` 表示没有旧文件，或数据库里已经有订阅（用户已在新应用配置过）。
async fn migrate_subscriptions(work_dir: &Path, app: &AppHandle) -> Result<bool, String> {
    let legacy = work_dir.join(LEGACY_SUBSCRIPTIONS_FILE);
    if !legacy.exists() {
        return Ok(false);
    }

    if let Ok(existing) = db_get_subscriptions(app.clone()).await {
        if !existing.is_empty() {
            tracing::info!("迁移订阅列表：数据库已有订阅，跳过");
            return Ok(false);
        }
    }

    let raw = std::fs::read_to_string(&legacy).map_err(|e| e.to_string())?;
    let state: LegacySubscriptionState =
        serde_json::from_str(&raw).map_err(|e| format!("解析失败: {}", e))?;
    if state.items.is_empty() {
        return Ok(false);
    }

    let subscriptions = convert_subscriptions(&state.items);

    // 旧应用的激活订阅指针：映射到本应用的 active_subscription_index
    // 旧应用用空字符串表示「未选中」，这里按未选中处理。
    let selected_id = state
        .selected_id
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    if let Some(selected) = selected_id.as_ref() {
        // 首选按旧条目的 `id` 匹配 —— 旧应用的 `selectedId` 指的就是这个 id。
        // 转换会丢弃旧 id，所以这里在建映射之后再转换。
        let index = state
            .items
            .iter()
            .position(|item| !item.id.is_empty() && item.id == *selected)
            .or_else(|| {
                // 兜底：早期版本可能把 url / name 写进了 selectedId
                subscriptions
                    .iter()
                    .position(|s| s.url == *selected || s.name == *selected)
            })
            .map(|i| i as i64);
        if index.is_some() {
            db_save_active_subscription_index(index, app.clone()).await?;
        }
    }

    db_save_subscriptions(subscriptions, app.clone()).await?;
    tracing::info!("迁移订阅列表: {} 条", state.items.len());
    Ok(true)
}

/// 旧订阅条目 → 本应用的订阅模型。
///
/// 两边字段名不同，映射关系：
/// - `is_local` → `is_manual`（旧应用的「本地订阅」即本应用的「手动订阅」）
/// - `content` → `manual_content`
/// - `last_updated_at` → `last_update`（旧的是毫秒时间戳，本应用同样是毫秒）
/// - 旧应用独有的 `id` / `last_error` 在本模型里没有对应字段，丢弃
fn convert_subscriptions(items: &[LegacySubscription]) -> Vec<Subscription> {
    items
        .iter()
        .map(|item| Subscription {
            name: if item.name.is_empty() {
                item.url.clone()
            } else {
                item.name.clone()
            },
            url: item.url.clone(),
            is_loading: false,
            last_update: item.last_updated_at.map(|v| v.max(0) as u64),
            is_manual: item.is_local,
            manual_content: item.content.clone(),
            use_original_config: false,
            preferred_kernel: None,
            config_path: None,
            backup_path: None,
            auto_update_interval_minutes: None,
            subscription_upload: None,
            subscription_download: None,
            subscription_total: None,
            subscription_expire: None,
            auto_update_fail_count: None,
            last_auto_update_attempt: None,
            last_auto_update_error: None,
            last_auto_update_error_type: None,
            last_auto_update_backoff_until: None,
        })
        .collect()
}

/// 把 Kotlin 侧读到的旧设置写入应用配置。
///
/// Kotlin 侧的 SharedPreferences 键名与本应用的模型字段并不一致，
/// 因此由 Kotlin 侧直接产出**本应用字段名**的 JSON，这里只负责落库。
///
/// 覆盖范围：
/// - `language` → 语言（`locale_config` 表）
/// - `darkMode` / `accentColor` / `compactMode` → 外观（`theme_config` 表）
/// - `isSystemProxyEnabled` → 应用配置的系统代理开关
pub async fn apply_legacy_settings(app: &AppHandle, legacy: &LegacySettings) -> Result<(), String> {
    if legacy.is_empty() {
        return Ok(());
    }

    // 语言
    if let Some(locale) = legacy.language.as_ref().filter(|s| !s.is_empty()) {
        db_save_locale_config(
            LocaleConfig {
                locale: locale.clone(),
            },
            app.clone(),
        )
        .await?;
    }

    // 外观。
    // 读失败必须直接报错——用默认值回写会把用户已有的
    // 强调色 / 紧凑模式等设置整个抹掉。
    let mut theme = db_get_theme_config(app.clone())
        .await
        .map_err(|e| format!("读取外观配置失败: {}", e))?;
    let mut touched = false;
    if let Some(value) = legacy.dark_mode {
        theme.is_dark = value;
        touched = true;
    }
    if let Some(value) = legacy.accent_color.as_ref().filter(|s| !s.is_empty()) {
        theme.accent_color = value.clone();
        touched = true;
    }
    if let Some(value) = legacy.compact_mode {
        theme.compact_mode = value;
        touched = true;
    }
    if touched {
        db_save_theme_config(theme, app.clone()).await?;
    }

    // 系统代理开关（安卓上不生效，仅为完整迁移）
    if let Some(value) = legacy.is_system_proxy_enabled {
        let mut config = db_get_app_config(app.clone())
            .await
            .map_err(|e| format!("读取应用配置失败: {}", e))?;
        config.system_proxy_enabled = value;
        db_save_app_config_internal(config, app).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_subscription_parses_minimal_fields() {
        let raw = r#"{"items":[{"id":"1","name":"节点","url":"https://example.com/sub"}],"selectedId":"1"}"#;
        let state: LegacySubscriptionState = serde_json::from_str(raw).expect("解析失败");
        assert_eq!(state.items.len(), 1);
        assert_eq!(state.selected_id.as_deref(), Some("1"));
        assert!(!state.items[0].is_local);
    }

    #[test]
    fn legacy_subscription_tolerates_missing_optional_fields() {
        let raw = r#"{"items":[{"url":"https://example.com/sub"}]}"#;
        let state: LegacySubscriptionState = serde_json::from_str(raw).expect("解析失败");
        assert_eq!(state.items.len(), 1);
        assert!(state.items[0].name.is_empty());
        assert!(state.selected_id.is_none());
    }

    #[test]
    fn conversion_maps_local_to_manual() {
        let items = vec![LegacySubscription {
            id: "1".to_string(),
            name: "本地".to_string(),
            url: "local://profile".to_string(),
            last_updated_at: Some(1_700_000_000_000),
            last_error: Some("boom".to_string()),
            is_local: true,
            content: Some("{}".to_string()),
        }];
        let converted = convert_subscriptions(&items);
        assert_eq!(converted.len(), 1);
        assert!(converted[0].is_manual, "旧的本地订阅应映射为手动订阅");
        assert_eq!(converted[0].manual_content.as_deref(), Some("{}"));
        assert_eq!(converted[0].last_update, Some(1_700_000_000_000));
    }

    #[test]
    fn conversion_falls_back_to_url_when_name_empty() {
        let items = vec![LegacySubscription {
            id: String::new(),
            name: String::new(),
            url: "https://example.com/sub".to_string(),
            last_updated_at: None,
            last_error: None,
            is_local: false,
            content: None,
        }];
        let converted = convert_subscriptions(&items);
        assert_eq!(converted[0].name, "https://example.com/sub");
        assert!(!converted[0].is_manual);
    }
}
