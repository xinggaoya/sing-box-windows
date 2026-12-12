//! 系统服务（桌面与安卓共用部分）。
//!
//! - [`background_tasks`]：后台维护任务
//! - [`backup_service`]：配置备份
//! - [`config_service`]：应用配置读写门面
//! - [`rule_set_cache_service`]：rule-set 本地缓存目录
//! - [`startup_refresh_service`]：启动时的订阅升级刷新
//! - [`startup_restore_service`]：启动时的运行态恢复

pub mod background_tasks;
pub mod backup_service;
pub mod config_service;
pub mod rule_set_cache_service;
pub mod startup_refresh_service;
pub mod startup_restore_service;
