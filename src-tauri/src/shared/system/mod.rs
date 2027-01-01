//! 系统服务（桌面与安卓共用部分）。
//!
//! - [`backup_service`]：配置备份
//! - [`config_service`]：应用配置读写门面
//! - [`gen_paths`]：注入给配置生成逻辑的运行时路径参数
//! - [`kernel_health`]：内核存活状态的唯一判定入口
//! - [`kernel_installation`]：内核安装态探测（文件层事实）
//! - [`kernel_version`]：内核版本号提取
//! - [`kernel_runtime`]：内核运行时能力抽象（平台壳注入实现）
//! - [`kernel_state`]：内核状态机（启动尝试 / 就绪状态 / 诊断归因）
//! - [`os_proxy`]：系统代理控制能力抽象（平台壳注入实现）
//! - [`platform_info`]：平台信息与前端能力开关
//! - [`proxy_runtime`]：代理运行态与入站配置写入
//! - [`rule_set_cache_service`]：rule-set 本地缓存目录
//! - [`startup_refresh_service`]：启动时的订阅升级刷新
//! - [`startup_restore_service`]：启动时的运行态恢复

pub mod backup_service;
pub mod config_service;
pub mod gen_paths;
pub mod kernel_health;
pub mod kernel_installation;
pub mod kernel_runtime;
pub mod kernel_selection;
pub mod kernel_state;
pub mod kernel_version;
pub mod mihomo_runtime_config;
pub mod os_proxy;
pub mod platform_info;
pub mod proxy_runtime;
pub mod rule_set_cache_service;
pub mod startup_refresh_service;
pub mod startup_restore_service;

// 应用内更新：桌面端安装 exe/msi/dmg，移动端安装 APK，检查逻辑共用。
pub mod update_service;
