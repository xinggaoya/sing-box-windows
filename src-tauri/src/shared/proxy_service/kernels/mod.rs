//! 各内核的适配器实现。
//!
//! 新增内核：在本目录新建 `<id>/` 并实现 [`super::adapter::KernelAdapter`]，
//! 再在 [`super::adapter::adapter_for`] 补全 `match` 分支。

pub mod singbox;

#[cfg(desktop)]
pub mod mihomo;
