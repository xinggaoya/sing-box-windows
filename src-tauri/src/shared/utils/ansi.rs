//! ANSI 转义序列剥离
//!
//! ## 为什么需要它
//!
//! sing-box 内核的日志**带 ANSI 颜色转义码**，而这些码会原样进入 GUI 日志页
//! （issue #78：日志里出现 `[37mDEBU[0m[0452]` 这类乱码）。
//!
//! 根因在上游：内核的 `log/format.go` 在渲染带 ID 前缀的日志行时写入
//! `\x1b[38;5;<n>m`（彩色 ID），而写入"平台日志"（本项目走 gRPC `SubscribeLog`
//! 这条路）的那个 formatter **没有**禁用颜色 —— 上游把设置 `DisableColors`
//! 的那段代码整块注释掉了：
//!
//! ```go
//! /*if platformWriter != nil {
//!     factory.platformFormatter.DisableColors = platformWriter.DisableColors()
//! }*/
//! ```
//!
//! 且内核的 `log.disable_color` 配置项在 option 定义里是 `json:"-"`
//! （**不参与配置解析**），因此**无法**通过生成配置关闭颜色。
//!
//! 结论：只能在**接收侧**剥离。
//!
//! ## 为什么放在后端
//!
//! 前端有多条路径消费同一条日志：列表展示、复制、导出、搜索过滤。
//! 若在前端 store 剥离，导出/复制仍可能拿到脏文本；在后端 emit 处剥离，
//! 所有消费者天然拿到干净文本，且只需一处实现。

/// 剥离 ANSI 转义序列，返回不含控制码的纯文本。
///
/// 覆盖范围（够用即可，不追求完整实现 ANSI 标准）：
/// - **CSI 序列**：`ESC [ <参数> <中间字节> <最终字节>`，例如
///   `ESC[37m`（前景色）、`ESC[0m`（重置）、`ESC[38;5;123m`（256 色）。
///   参数与中间字节为 `0x30..=0x3F`，最终字节为 `0x40..=0x7E`。
/// - **OSC 序列**：`ESC ] ... BEL` 或 `ESC ] ... ESC \`，用于设置终端标题等。
/// - **其余两字节转义序列**：`ESC` + 单个字节（如 `ESC c`）。
///
/// 未闭合的序列（字符串被截断）也会被一并丢弃，不留半截控制码。
///
/// # Examples
///
/// ```
/// use app_lib::shared::utils::ansi::strip_ansi;
///
/// assert_eq!(strip_ansi("\u{1b}[37mDEBU\u{1b}[0m"), "DEBU");
/// assert_eq!(strip_ansi("plain text"), "plain text");
/// ```
pub fn strip_ansi(input: &str) -> String {
    if !input.contains('\u{1b}') {
        // 绝大多数日志行不含转义码，走快速路径直接返回原串（避免无谓分配）。
        return input.to_string();
    }

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut index = 0usize;

    while index < bytes.len() {
        if bytes[index] != 0x1B {
            // 按 UTF-8 字符边界推进，避免切断多字节字符。
            let char_len = utf8_char_len(bytes[index]);
            let end = (index + char_len).min(bytes.len());
            out.push_str(&input[index..end]);
            index = end;
            continue;
        }

        // 遇到 ESC，转义序列长度写进 `index`（跳过整段）。
        index = match escape_sequence_len(bytes, index) {
            Some(len) => index + len,
            // 孤立的 ESC（后面什么都没跟）：丢弃它本身。
            None => index + 1,
        };
    }

    out
}

/// 判断字节是否为 UTF-8 序列的首字节，并返回该字符的字节长度。
///
/// 首字节的高位模式决定长度：`0x0xxxxxxx` → 1，`110xxxxx` → 2，
/// `1110xxxx` → 3，`11110xxx` → 4。续字节（`10xxxxxx`）不应作为首字节出现，
/// 此处按 1 处理以保证不 panic。
fn utf8_char_len(first_byte: u8) -> usize {
    match first_byte {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

/// 从 `start`（指向 ESC）处计算整条转义序列的字节长度。
///
/// 返回 `None` 表示 `start` 后面没有可识别的序列内容（只有孤立的 ESC）。
fn escape_sequence_len(bytes: &[u8], start: usize) -> Option<usize> {
    match bytes.get(start + 1)? {
        // CSI：`ESC [` + 参数/中间字节 + 最终字节
        b'[' => {
            let mut index = start + 2;
            // 参数字节 0x30..=0x3F，中间字节 0x20..=0x2F
            while let Some(&byte) = bytes.get(index) {
                if (0x30..=0x3F).contains(&byte) || (0x20..=0x2F).contains(&byte) {
                    index += 1;
                    continue;
                }
                // 最终字节 0x40..=0x7E：序列结束（含它）。
                if (0x40..=0x7E).contains(&byte) {
                    return Some(index + 1 - start);
                }
                // 非法字节：视为序列已结束，不消费它。
                return Some(index - start);
            }
            // 序列被截断：丢弃剩余全部。
            Some(bytes.len() - start)
        }
        // OSC：`ESC ]` ... 以 BEL 或 `ESC \` 结束
        b']' => {
            let mut index = start + 2;
            while index < bytes.len() {
                if bytes[index] == 0x07 {
                    // BEL 结束符
                    return Some(index + 1 - start);
                }
                if bytes[index] == 0x1B && bytes.get(index + 1) == Some(&b'\\') {
                    // ST 结束符 `ESC \`
                    return Some(index + 2 - start);
                }
                index += 1;
            }
            Some(bytes.len() - start)
        }
        // 两字节转义序列：`ESC` + 单字节
        _ => Some(2),
    }
}

#[cfg(test)]
#[path = "ansi.tests.rs"]
mod tests;
