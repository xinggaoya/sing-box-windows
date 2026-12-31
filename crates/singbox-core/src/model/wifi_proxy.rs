//! Windows Wi-Fi 自动切换代理策略模型与纯判定逻辑。
//!
//! 设计取舍：
//! - 复用 `generic_config` 表的通用 KV 接口（key = [`WIFI_PROXY_STORAGE_KEY`]）持久化，
//!   不改 `app_config` 表结构，避免跨平台（Linux/macOS/Android）配置 schema 膨胀。
//! - 策略模型与规则求值（[`evaluate_wifi_policy`]）放在共享核心 `singbox-core`，
//!   与 Windows WLAN 原生探测解耦，便于在所有平台上跑完整单元测试，并通过 `ts-rs`
//!   导出前后端唯一事实来源类型。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use ts_rs::TS;

/// `generic_config` 中存储 Wi-Fi 自动切换策略所用的 key。
pub const WIFI_PROXY_STORAGE_KEY: &str = "wifi_proxy_policy";

/// Wi-Fi 列表匹配模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(
    export,
    export_to = "../../../src/types/generated/WifiRuleMode.ts",
    rename_all = "snake_case"
)]
pub enum WifiRuleMode {
    /// 信任列表（默认）：连入列表中的 Wi-Fi 自动关闭代理 / 切直连，其他 Wi-Fi 自动开启代理。
    #[default]
    DisableOnMatch,
    /// 代理列表：仅连入列表中的 Wi-Fi 自动开启代理，其他 Wi-Fi 自动关闭代理 / 切直连。
    EnableOnMatch,
}

/// Wi-Fi 命中规则后执行的代理切换动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(
    export,
    export_to = "../../../src/types/generated/WifiProxyAction.ts",
    rename_all = "snake_case"
)]
pub enum WifiProxyAction {
    /// 切换直连 / 代理模式（sing-box `clash_mode`：`direct` ↔ `rule`/`global`）。
    /// 保持内核运行，瞬时生效且同时覆盖系统代理与 TUN 模式。
    #[default]
    ClashMode,
    /// 启停内核：关闭代理时停止内核（并自动清除系统代理 / 释放 TUN），开启代理时重新启动内核。
    KernelPower,
    /// 仅开关 Windows 系统代理（保持内核运行，不修改 TUN 开关）。
    SystemProxy,
}

/// 未连接任何 Wi-Fi（如使用有线网、Wi-Fi 已关闭或短暂断开）时的行为。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(
    export,
    export_to = "../../../src/types/generated/WifiDisconnectedAction.ts",
    rename_all = "snake_case"
)]
pub enum WifiDisconnectedAction {
    /// 保持当前代理状态不变（默认：避免有线网或短暂漫游断连时误切）。
    #[default]
    Keep,
    /// 自动开启代理。
    EnableProxy,
    /// 自动关闭代理 / 切换直连。
    DisableProxy,
}

/// Windows Wi-Fi 原生探测状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(
    export,
    export_to = "../../../src/types/generated/WifiProbeState.ts",
    rename_all = "snake_case"
)]
pub enum WifiProbeState {
    /// 已连接到 Wi-Fi。
    Connected,
    /// 存在无线网卡但当前未连接 Wi-Fi。
    Disconnected,
    /// 缺少系统位置权限（Windows 11 24H2+ 需允许桌面应用访问位置才能读取 SSID）。
    AccessDenied,
    /// 无无线网卡、WLAN AutoConfig 服务未运行或系统缺少 `wlanapi.dll`。
    Unavailable,
    /// 当前操作系统不支持此能力（非 Windows）。
    #[default]
    Unsupported,
}

/// Windows Wi-Fi 自动切换代理配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export, export_to = "../../../src/types/generated/WifiProxyConfig.ts")]
pub struct WifiProxyConfig {
    /// 是否启用按 Wi-Fi 自动切换代理。
    pub enabled: bool,
    /// 列表匹配模式。
    pub rule_mode: WifiRuleMode,
    /// 代理切换动作。
    pub action: WifiProxyAction,
    /// 未连接 Wi-Fi 时的行为。
    pub when_disconnected: WifiDisconnectedAction,
    /// Wi-Fi SSID 列表（精确匹配，保存时自动去空与去重）。
    pub ssids: Vec<String>,
    /// 当 `action = clash_mode` 且开启代理时切回的模式（`rule` 或 `global`，默认 `rule`）。
    pub proxy_clash_mode: String,
}

impl Default for WifiProxyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            rule_mode: WifiRuleMode::DisableOnMatch,
            action: WifiProxyAction::ClashMode,
            when_disconnected: WifiDisconnectedAction::Keep,
            ssids: Vec::new(),
            proxy_clash_mode: "rule".to_string(),
        }
    }
}

impl WifiProxyConfig {
    /// 归一化配置：清理空白 SSID、按原顺序去重、将 `proxy_clash_mode` 收敛到 `rule`/`global`。
    pub fn normalized(&self) -> Self {
        let mut seen = HashSet::new();
        let mut ssids = Vec::with_capacity(self.ssids.len());
        for raw in &self.ssids {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(trimmed.to_string()) {
                ssids.push(trimmed.to_string());
            }
        }

        Self {
            enabled: self.enabled,
            rule_mode: self.rule_mode,
            action: self.action,
            when_disconnected: self.when_disconnected,
            ssids,
            proxy_clash_mode: self.effective_proxy_clash_mode().to_string(),
        }
    }

    /// 恢复代理时使用的 `clash_mode`：仅允许 `rule` 或 `global`，其他值回落为 `rule`。
    pub fn effective_proxy_clash_mode(&self) -> &'static str {
        if self.proxy_clash_mode.trim().eq_ignore_ascii_case("global") {
            "global"
        } else {
            "rule"
        }
    }

    /// 判断给定 SSID 是否命中配置列表（IEEE 802.11 SSID 区分大小写）。
    pub fn matches_ssid(&self, ssid: &str) -> bool {
        let candidate = ssid.trim();
        if candidate.is_empty() {
            return false;
        }
        self.ssids.iter().any(|entry| entry.trim() == candidate)
    }
}

/// 当前 Wi-Fi 状态与最近一次自动切换结果快照（返回给前端展示与事件推送）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, TS)]
#[ts(export, export_to = "../../../src/types/generated/WifiStatus.ts")]
pub struct WifiStatus {
    /// 探测状态。
    pub state: WifiProbeState,
    /// 当前连接的 Wi-Fi SSID（仅 `state == Connected` 时有值）。
    pub current_ssid: Option<String>,
    /// 本机已保存的 Wi-Fi 配置文件名称列表（去重排序，便于一键添加）。
    pub saved_ssids: Vec<String>,
    /// 最近一次自动切换的目标结果（`enable` / `disable` / `None`）。
    pub last_applied_target: Option<String>,
    /// 最近一次自动切换触发时的 SSID（未连接触发时为 `None`）。
    pub last_applied_ssid: Option<String>,
    /// 探测异常或切换失败时的诊断消息。
    pub message: Option<String>,
}

/// 规则求值结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiDecision {
    /// 不做任何切换。
    NoChange,
    /// 开启代理（恢复代理模式 / 启动内核 / 开启系统代理）。
    EnableProxy,
    /// 关闭代理（切换直连模式 / 停止内核 / 关闭系统代理）。
    DisableProxy,
}

impl WifiDecision {
    /// 序列化给前端状态展示的稳定标识。
    pub fn as_target_label(self) -> Option<&'static str> {
        match self {
            WifiDecision::NoChange => None,
            WifiDecision::EnableProxy => Some("enable"),
            WifiDecision::DisableProxy => Some("disable"),
        }
    }
}

/// 根据 Wi-Fi 策略与当前探测结果，计算应执行的代理开关决策。
///
/// 安全约束：
/// 1. 策略未开启，或探测处于 `AccessDenied` / `Unavailable` / `Unsupported` 时恒返回 `NoChange`，
///    绝不在拿不到真实 Wi-Fi 状态时误关或误开代理。
/// 2. 已连接 Wi-Fi 但规则列表为空时返回 `NoChange`，防止用户在刚打开开关、尚未添加任何 SSID
///    时被 `EnableOnMatch` 意外断开代理。
pub fn evaluate_wifi_policy(
    config: &WifiProxyConfig,
    probe_state: WifiProbeState,
    current_ssid: Option<&str>,
) -> WifiDecision {
    if !config.enabled {
        return WifiDecision::NoChange;
    }

    match probe_state {
        WifiProbeState::AccessDenied
        | WifiProbeState::Unavailable
        | WifiProbeState::Unsupported => WifiDecision::NoChange,
        WifiProbeState::Disconnected => match config.when_disconnected {
            WifiDisconnectedAction::Keep => WifiDecision::NoChange,
            WifiDisconnectedAction::EnableProxy => WifiDecision::EnableProxy,
            WifiDisconnectedAction::DisableProxy => WifiDecision::DisableProxy,
        },
        WifiProbeState::Connected => {
            let Some(ssid) = current_ssid.map(str::trim).filter(|s| !s.is_empty()) else {
                return WifiDecision::NoChange;
            };
            let has_rules = config.ssids.iter().any(|s| !s.trim().is_empty());
            if !has_rules {
                return WifiDecision::NoChange;
            }
            let matched = config.matches_ssid(ssid);
            match config.rule_mode {
                WifiRuleMode::DisableOnMatch => {
                    if matched {
                        WifiDecision::DisableProxy
                    } else {
                        WifiDecision::EnableProxy
                    }
                }
                WifiRuleMode::EnableOnMatch => {
                    if matched {
                        WifiDecision::EnableProxy
                    } else {
                        WifiDecision::DisableProxy
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_config(rule_mode: WifiRuleMode, ssids: &[&str]) -> WifiProxyConfig {
        WifiProxyConfig {
            enabled: true,
            rule_mode,
            action: WifiProxyAction::ClashMode,
            when_disconnected: WifiDisconnectedAction::Keep,
            ssids: ssids.iter().map(|s| s.to_string()).collect(),
            proxy_clash_mode: "rule".to_string(),
        }
    }

    #[test]
    fn disabled_config_always_returns_no_change() {
        let mut cfg = enabled_config(WifiRuleMode::DisableOnMatch, &["Home_5G"]);
        cfg.enabled = false;

        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("Home_5G")),
            WifiDecision::NoChange
        );
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("Cafe")),
            WifiDecision::NoChange
        );
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Disconnected, None),
            WifiDecision::NoChange
        );
    }

    #[test]
    fn probe_errors_never_trigger_switch() {
        let mut cfg = enabled_config(WifiRuleMode::DisableOnMatch, &["Home_5G"]);
        cfg.when_disconnected = WifiDisconnectedAction::DisableProxy;

        for state in [
            WifiProbeState::AccessDenied,
            WifiProbeState::Unavailable,
            WifiProbeState::Unsupported,
        ] {
            assert_eq!(
                evaluate_wifi_policy(&cfg, state, None),
                WifiDecision::NoChange,
                "探测不可用状态 {:?} 不应误触发代理切换",
                state
            );
        }
    }

    #[test]
    fn disable_on_match_toggles_proxy_based_on_ssid_list() {
        let cfg = enabled_config(WifiRuleMode::DisableOnMatch, &["Home_5G", "办公室WiFi"]);

        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("Home_5G")),
            WifiDecision::DisableProxy
        );
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("办公室WiFi")),
            WifiDecision::DisableProxy
        );
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("Starbucks")),
            WifiDecision::EnableProxy
        );
        // IEEE 802.11 SSID 区分大小写
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("home_5g")),
            WifiDecision::EnableProxy
        );
    }

    #[test]
    fn enable_on_match_only_enables_for_listed_ssids() {
        let cfg = enabled_config(WifiRuleMode::EnableOnMatch, &["Campus_WiFi"]);

        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("Campus_WiFi")),
            WifiDecision::EnableProxy
        );
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("Home_5G")),
            WifiDecision::DisableProxy
        );
    }

    #[test]
    fn empty_ssid_list_is_safe_no_op_when_connected() {
        for mode in [WifiRuleMode::DisableOnMatch, WifiRuleMode::EnableOnMatch] {
            let cfg = enabled_config(mode, &["", "   "]);
            assert_eq!(
                evaluate_wifi_policy(&cfg, WifiProbeState::Connected, Some("AnyWiFi")),
                WifiDecision::NoChange
            );
        }
    }

    #[test]
    fn disconnected_behavior_respects_configuration() {
        let mut cfg = enabled_config(WifiRuleMode::DisableOnMatch, &["Home_5G"]);

        cfg.when_disconnected = WifiDisconnectedAction::Keep;
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Disconnected, None),
            WifiDecision::NoChange
        );

        cfg.when_disconnected = WifiDisconnectedAction::EnableProxy;
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Disconnected, None),
            WifiDecision::EnableProxy
        );

        cfg.when_disconnected = WifiDisconnectedAction::DisableProxy;
        assert_eq!(
            evaluate_wifi_policy(&cfg, WifiProbeState::Disconnected, None),
            WifiDecision::DisableProxy
        );
    }

    #[test]
    fn normalize_trims_deduplicates_and_clamps_clash_mode() {
        let raw = WifiProxyConfig {
            enabled: true,
            rule_mode: WifiRuleMode::DisableOnMatch,
            action: WifiProxyAction::KernelPower,
            when_disconnected: WifiDisconnectedAction::Keep,
            ssids: vec![
                "  Home_5G ".to_string(),
                "".to_string(),
                "Office".to_string(),
                "Home_5G".to_string(),
                "   ".to_string(),
            ],
            proxy_clash_mode: "direct".to_string(),
        };

        let normalized = raw.normalized();
        assert_eq!(normalized.ssids, vec!["Home_5G", "Office"]);
        assert_eq!(normalized.proxy_clash_mode, "rule");

        let global_cfg = WifiProxyConfig {
            proxy_clash_mode: "GLOBAL".to_string(),
            ..raw
        };
        assert_eq!(global_cfg.normalized().proxy_clash_mode, "global");
    }

    #[test]
    fn serde_defaults_and_roundtrip_work_for_partial_json() {
        let partial: WifiProxyConfig = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(partial.enabled);
        assert_eq!(partial.rule_mode, WifiRuleMode::DisableOnMatch);
        assert_eq!(partial.action, WifiProxyAction::ClashMode);
        assert_eq!(partial.when_disconnected, WifiDisconnectedAction::Keep);
        assert_eq!(partial.proxy_clash_mode, "rule");

        let serialized = serde_json::to_string(&partial).unwrap();
        let back: WifiProxyConfig = serde_json::from_str(&serialized).unwrap();
        assert_eq!(back, partial);
    }
}
