use super::*;

#[test]
fn plain_text_is_unchanged() {
    assert_eq!(strip_ansi("plain log line"), "plain log line");
}

#[test]
fn strips_sgr_color_codes() {
    // 上游内核的彩色 ID 前缀形态（issue #78 截图里的实际内容）
    assert_eq!(strip_ansi("\u{1b}[37mDEBU\u{1b}[0m"), "DEBU");
    assert_eq!(strip_ansi("\u{1b}[38;5;123mID\u{1b}[0m rest"), "ID rest");
}

#[test]
fn strips_full_upstream_log_line_shape() {
    // 上游 log/format.go::writeIdPrefix 的输出形态：
    // ESC[38;5;<n>m <id> ESC[0m [ <duration> ]
    let raw = "\u{1b}[38;5;208m37\u{1b}[0m [0m 1m22s] connection: download finished";
    assert_eq!(
        strip_ansi(raw),
        "37 [0m 1m22s] connection: download finished"
    );
}

#[test]
fn strips_cursor_and_screen_control_sequences() {
    assert_eq!(strip_ansi("\u{1b}[2J\u{1b}[Hcleared"), "cleared");
    assert_eq!(strip_ansi("a\u{1b}[2Kb"), "ab");
}

#[test]
fn strips_osc_sequence() {
    // OSC + BEL 结束
    assert_eq!(strip_ansi("\u{1b}]0;title\u{07}after"), "after");
    // OSC + ST 结束
    assert_eq!(strip_ansi("\u{1b}]0;title\u{1b}\\after"), "after");
}

#[test]
fn strips_two_byte_escape_sequence() {
    assert_eq!(strip_ansi("a\u{1b}cb"), "ab");
}

#[test]
fn keeps_multibyte_utf8_intact() {
    assert_eq!(strip_ansi("中文日志\u{1b}[0m结束"), "中文日志结束");
    assert_eq!(
        strip_ansi("emoji 🚀 \u{1b}[31mred\u{1b}[0m"),
        "emoji 🚀 red"
    );
}

#[test]
fn drops_truncated_sequence_without_leaving_partial_codes() {
    // 序列被截断（没有最终字节）：整段丢弃，不留半截
    assert_eq!(strip_ansi("text\u{1b}[38;5"), "text");
    assert_eq!(strip_ansi("text\u{1b}"), "text");
}

#[test]
fn drops_lone_escape_byte() {
    assert_eq!(strip_ansi("\u{1b}"), "");
}

#[test]
fn handles_multiple_sequences_in_one_line() {
    let raw = "\u{1b}[37mDEBU\u{1b}[0m[0452] \u{1b}[38;5;5mID\u{1b}[0m message";
    assert_eq!(strip_ansi(raw), "DEBU[0452] ID message");
}

#[test]
fn fast_path_returns_identical_content() {
    let input = "no escape here at all";
    let result = strip_ansi(input);
    assert_eq!(result, input);
}
