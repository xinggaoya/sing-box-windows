//! 订阅内容解析：把机场下发的订阅（sing-box JSON / Clash YAML / URI 列表 / base64）
//! 统一解析成 sing-box 的出站（outbound）数组。
//!
//! 解析是**纯函数**：输入订阅文本，输出 `serde_json::Value` 数组，不碰网络与文件系统。
//! 桌面端与移动端共用同一份实现，避免协议支持范围随两端分别演进。

pub mod parser;
