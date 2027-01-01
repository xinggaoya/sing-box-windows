//! 核心服务相关常量
//!
//! 包含进程管理、文件路径等核心功能相关的常量

use kernel_contract::KernelKind;

/// 进程相关常量
pub mod process {
    /// Windows 创建进程时隐藏控制台窗口的标志
    #[cfg(target_os = "windows")]
    pub const CREATE_NO_WINDOW: u32 = 0x08000000;
}

/// 文件路径常量
pub mod paths {
    use super::KernelKind;
    use crate::shared::system::kernel_selection;
    use crate::shared::utils::app_util::get_work_dir_sync;
    use std::path::PathBuf;

    /// 各内核共享的配置根目录（兼容旧路径：`<work>/sing-box`）。
    pub fn get_config_dir() -> PathBuf {
        get_kernel_work_dir_for(KernelKind::SingBox)
    }

    /// 指定内核的工作目录：`<work>/sing-box` 或 `<work>/mihomo`。
    pub fn get_kernel_work_dir_for(kind: KernelKind) -> PathBuf {
        let work_dir = get_work_dir_sync();
        PathBuf::from(&work_dir).join(kind.work_subdir())
    }

    /// 指定内核的可执行文件路径（独立目录，互不覆盖）。
    pub fn get_kernel_path_for(kind: KernelKind) -> PathBuf {
        get_kernel_work_dir_for(kind).join(kind.executable_name(cfg!(target_os = "windows")))
    }

    /// 当前活跃内核的可执行文件路径。
    pub fn get_kernel_path() -> PathBuf {
        get_kernel_path_for(kernel_selection::cached_kind())
    }

    /// 当前活跃内核的工作目录（启动参数、日志、PID 都落在这里）。
    pub fn get_kernel_work_dir() -> PathBuf {
        get_kernel_work_dir_for(kernel_selection::cached_kind())
    }

    /// 指定内核的默认配置文件路径。
    pub fn get_kernel_config_path_for(kind: KernelKind) -> PathBuf {
        get_kernel_work_dir_for(kind).join(kind.config_file_name())
    }
}

/// 配置常量
pub mod config {
    /// 默认的 Inbound 标签
    pub const DEFAULT_INBOUND_TAG: &str = "mixed-in";

    /// 默认的 Inbound 类型
    pub const DEFAULT_INBOUND_TYPE: &str = "mixed";
}

#[cfg(test)]
#[path = "core.tests.rs"]
mod tests;
