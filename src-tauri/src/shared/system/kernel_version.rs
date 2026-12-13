//! 内核版本号提取（桌面与安卓共用）。
//!
//! 纯函数：从 `sing-box version` 的输出（可能是 JSON、也可能是纯文本）里
//! 抠出版本号字符串。桌面端用于导入 / 校验，安卓端同样需要。

pub fn normalize_version_str(raw: &str) -> String {
    let mut cleaned = raw.trim();
    if cleaned.starts_with("sing-box") {
        cleaned = cleaned.trim_start_matches("sing-box").trim();
    }
    if cleaned.is_empty() {
        return String::new();
    }

    if let Some(token) = cleaned.split_whitespace().find(|part| {
        part.chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == 'v')
    }) {
        return token.trim_start_matches('v').to_string();
    }

    cleaned.trim_start_matches('v').to_string()
}

pub fn extract_clean_version(output: &str) -> String {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(ver) = value.get("version").and_then(|v| v.as_str()) {
            return normalize_version_str(ver);
        }
    }

    if let Some(pos) = trimmed.find("version") {
        let after_version = trimmed[pos + "version".len()..]
            .trim_start_matches(|c: char| c == ':' || c.is_whitespace());

        if let Some(token) = after_version.split_whitespace().next() {
            if !token.is_empty() {
                return normalize_version_str(token);
            }
        }
    }

    if let Some(token) = trimmed.split_whitespace().find(|part| {
        part.chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == 'v')
    }) {
        return normalize_version_str(token);
    }

    normalize_version_str(trimmed.split("Environment").next().unwrap_or(trimmed))
}
