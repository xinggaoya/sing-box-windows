//! Rust ↔ Kotlin 插件调用的**数据契约**。
//!
//! # 为什么单独成文件
//!
//! Tauri 的安卓插件调用是「Rust 序列化 JSON → Jackson 反序列化 → Kotlin 字段」。
//! Jackson 在 Tauri 的 `PluginManager` 里**没有配置任何命名策略**
//! （只关掉了 `FAIL_ON_UNKNOWN_PROPERTIES`），因此 JSON key 与 Kotlin 字段名
//! 必须**逐字一致**。
//!
//! 这里出问题时非常隐蔽：
//!
//! - Rust 写 `config_path`，Kotlin 声明 `configPath` → Jackson 把 `config_path`
//!   当未知字段丢掉 → Kotlin 的 `lateinit var configPath` 未初始化 →
//!   插件调用抛 `UninitializedPropertyAccessException`；
//! - 反向（Kotlin → Rust）若 Rust 侧带 `#[serde(default)]`，字段名对不上会
//!   **静默取默认值**——`command_socket` 变成空串、`kernel_running` 变成 false，
//!   表现为「内核永远连不上」，而不是报错。
//!
//! 所以本模块做两件事：
//!
//! 1. 定义契约结构体，**不带 `#[serde(default)]`**——字段名对不上就立刻失败；
//! 2. 用守护测试把 Rust 结构体字段与 Kotlin 源文件里的字段名**逐字比对**。
//!
//! 该模块在**所有平台编译**（不只是 Android），因此桌面 CI 也能跑到这些测试。

use serde::{Deserialize, Serialize};

/// Kotlin → Rust：插件汇报的运行信息。
///
/// 字段名必须与 `VpnPlugin.kt` 的 `info` 命令产出的 JSON key 逐字一致。
///
/// 派生 `Serialize` 是为了让守护测试能**从结构体本身**导出字段名，
/// 而不是把字段列表抄在测试里——抄写的那份一旦与结构体漂移，
/// 测试会「两边都写错 → 依然相等」而失守。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VpnInfo {
    /// VPN 状态：`idle` / `connecting` / `connected` / `error`
    pub state: String,
    /// 上一次错误信息
    pub last_error: Option<String>,
    /// 应用私有文件目录（libbox 的 `basePath`）
    pub files_dir: String,
    /// 内核命令 socket 路径
    pub command_socket: String,
    /// 内核实例是否已启动（**不是**「命令服务是否在」）
    pub kernel_running: bool,
}

/// Rust → Kotlin：启动内核的入参。
///
/// 字段名必须与 `VpnPlugin.kt` 的 `StartArgs` 逐字一致。
#[derive(Debug, Clone, Serialize)]
pub struct StartArgs {
    /// Rust 侧生成的配置文件绝对路径
    pub config_path: String,
}

/// Rust → Kotlin：重载内核的入参。
///
/// 字段名必须与 `VpnPlugin.kt` 的 `ReloadArgs` 逐字一致。
#[derive(Debug, Clone, Serialize)]
pub struct ReloadArgs {
    /// 新的 sing-box 配置内容
    pub config_json: String,
}

/// Rust → Kotlin：用系统安装器打开已下载的 APK。
///
/// 字段名必须与 `VpnPlugin.kt` 的 `InstallApkArgs` 逐字一致。
#[derive(Debug, Clone, serde::Serialize)]
pub struct InstallApkArgs {
    /// APK 的绝对路径（应用私有目录内）
    pub apk_path: String,
}

/// Kotlin → Rust：旧安卓应用的 SharedPreferences 设置。
///
/// 字段名必须与 `VpnPlugin.kt` 的 `readLegacySettings` 产出的 JSON key 逐字一致。
/// 全部 `Option`——旧应用可能一个键都没写。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LegacySettings {
    /// 语言（zh-CN / en-US ...）
    pub language: Option<String>,
    /// 旧版「系统代理」开关（安卓上不生效，仅用于完整迁移）
    pub is_system_proxy_enabled: Option<bool>,
    /// 深色模式
    pub dark_mode: Option<bool>,
    /// 强调色
    pub accent_color: Option<String>,
    /// 紧凑模式
    pub compact_mode: Option<bool>,
}

impl LegacySettings {
    /// 是否一个字段都没读到（旧应用没有这些设置，或读取失败）。
    pub fn is_empty(&self) -> bool {
        self.language.is_none()
            && self.is_system_proxy_enabled.is_none()
            && self.dark_mode.is_none()
            && self.accent_color.is_none()
            && self.compact_mode.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Kotlin 插件源码（事实来源）。
    const KOTLIN_PLUGIN: &str =
        include_str!("../../mobile/kotlin/cn/moncn/singbox/vpn/VpnPlugin.kt");

    /// 抽出 Kotlin `class XxxArgs { lateinit var yyy: String }` 里的字段名。
    fn kotlin_invoke_arg_fields(class_name: &str) -> BTreeSet<String> {
        let start = KOTLIN_PLUGIN
            .find(&format!("class {class_name} {{"))
            .unwrap_or_else(|| panic!("Kotlin 源码里找不到 class {class_name}"));
        let body = &KOTLIN_PLUGIN[start..];
        let end = body.find("\n    }").unwrap_or(body.len());
        let body = &body[..end];

        body.lines()
            .filter_map(|line| line.trim().strip_prefix("lateinit var "))
            .filter_map(|line| line.split(':').next())
            .map(|name| name.trim().to_string())
            .collect()
    }

    /// 抽出 Kotlin `invoke.resolve(payload)` 链式调用里的所有 `.put("key", ...)`。
    fn kotlin_put_keys(method_name: &str) -> BTreeSet<String> {
        let start = KOTLIN_PLUGIN
            .find(&format!("fun {method_name}(invoke: Invoke)"))
            .unwrap_or_else(|| panic!("Kotlin 源码里找不到 fun {method_name}"));
        let body = &KOTLIN_PLUGIN[start..];
        // 命令体到下一个 `@Command` 或函数结束为止
        let end = body
            .find("\n    @")
            .or_else(|| body.find("\n    private fun"))
            .unwrap_or(body.len());
        let body = &body[..end];

        // `.put("key", ...)` 有两种写法：链式调用（行首）与嵌套在 let 里
        // （`?.let { payload.put("key", it) }`），所以不能按行首匹配。
        let mut keys = BTreeSet::new();
        let mut rest = body;
        while let Some(index) = rest.find(".put(\"") {
            let after = &rest[index + ".put(\"".len()..];
            if let Some(end) = after.find('"') {
                keys.insert(after[..end].to_string());
            }
            rest = &rest[index + ".put(\"".len()..];
        }
        keys
    }

    #[test]
    fn start_args_field_names_match_kotlin() {
        let rust = serde_json::to_value(StartArgs {
            config_path: "/tmp/config.json".into(),
        })
        .unwrap();
        let rust_keys: BTreeSet<String> = rust.as_object().unwrap().keys().cloned().collect();

        assert_eq!(rust_keys, kotlin_invoke_arg_fields("StartArgs"));
    }

    #[test]
    fn install_apk_args_field_names_match_kotlin() {
        let rust = serde_json::to_value(InstallApkArgs {
            apk_path: "/data/update.apk".into(),
        })
        .unwrap();
        let rust_keys: BTreeSet<String> = rust.as_object().unwrap().keys().cloned().collect();

        assert_eq!(rust_keys, kotlin_invoke_arg_fields("InstallApkArgs"));
    }

    #[test]
    fn reload_args_field_names_match_kotlin() {
        let rust = serde_json::to_value(ReloadArgs {
            config_json: "{}".into(),
        })
        .unwrap();
        let rust_keys: BTreeSet<String> = rust.as_object().unwrap().keys().cloned().collect();

        assert_eq!(rust_keys, kotlin_invoke_arg_fields("ReloadArgs"));
    }

    /// 取一个结构体序列化后的字段名集合。
    fn serde_field_names<T: serde::Serialize>(value: &T) -> BTreeSet<String> {
        serde_json::to_value(value)
            .expect("序列化失败")
            .as_object()
            .expect("应是对象")
            .keys()
            .cloned()
            .collect()
    }

    #[test]
    fn vpn_info_field_names_match_kotlin() {
        // 字段名从结构体本身导出，不在测试里抄一份——抄的那份会与结构体一起漂移。
        let info = VpnInfo {
            state: "connected".into(),
            last_error: None,
            files_dir: "/data".into(),
            command_socket: "/data/command.sock".into(),
            kernel_running: true,
        };

        assert_eq!(serde_field_names(&info), kotlin_put_keys("info"));
    }

    #[test]
    fn legacy_settings_field_names_match_kotlin() {
        let settings = LegacySettings {
            language: Some("zh-CN".into()),
            is_system_proxy_enabled: Some(false),
            dark_mode: Some(true),
            accent_color: Some("#000".into()),
            compact_mode: Some(false),
        };

        assert_eq!(
            serde_field_names(&settings),
            kotlin_put_keys("readLegacySettings")
        );
    }

    #[test]
    fn legacy_settings_missing_keys_are_optional() {
        // 旧应用可能一个键都没写 → 缺失字段必须取 None 而不是报错。
        let settings: LegacySettings =
            serde_json::from_value(serde_json::json!({})).expect("缺失的键应取默认值");
        assert!(settings.is_empty());
    }

    #[test]
    fn vpn_info_rejects_unknown_field_names() {
        // 反向契约必须有「快速失败」能力：字段名对不上时报错，
        // 而不是被 serde(default) 静默吞掉变成「内核永远连不上」。
        let err = serde_json::from_value::<VpnInfo>(serde_json::json!({
            "state": "connected",
            "lastError": null,
            "filesDir": "/data/x",
            "commandSocket": "/data/x/command.sock",
            "kernelRunning": true,
        }))
        .unwrap_err();

        assert!(
            err.to_string().contains("missing field"),
            "字段名对不上时必须报错，实际错误：{}",
            err
        );
    }
}
