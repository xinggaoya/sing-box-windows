//! 配置生成所需的路径参数（注入式）。
//!
//! 配置生成会写两类与运行环境相关的路径：
//!
//! - **内核日志输出**：`<kernel_work_dir>/sing-box.log`（`log.output`）。
//! - **rule-set 本地缓存副本**：`<rule_set_cache_dir>/<tag>.srs`（`route.rule_set[].initial_path`）。
//!
//! 共享核心不能自己去读桌面端的全局状态（移动端没有那些目录，
//! 桌面端的目录也随安装位置而变），因此由调用方把**当前运行时**的路径注入进来：
//! 桌面端用 `src-tauri/src/desktop/gen_paths.rs` 的 `default_gen_paths()` 构造，移动端按自己的沙盒路径构造。

use std::path::PathBuf;

/// 配置生成所需的路径参数。
///
/// 字段为 `None` 表示"该路径当前不可用"，生成时**省略**对应字段：
///
/// - `kernel_work_dir = None` → 不写 `log.output`；
/// - `rule_set_cache_dir = None` → 不写 rule-set 的 `initial_path`
///   （等价于桌面端"rule-set 缓存目录尚未初始化"的既有行为）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GenPaths {
    /// 内核工作目录：内核日志文件写在其下（`<dir>/sing-box.log`）。
    pub kernel_work_dir: Option<PathBuf>,
    /// rule-set 本地缓存目录：每个远程 rule-set 的初始副本写在其下（`<dir>/<tag>.srs`）。
    pub rule_set_cache_dir: Option<PathBuf>,
}

#[cfg(test)]
#[path = "paths.tests.rs"]
mod tests;
