//! Wi-Fi 状态探测抽象与跨平台解码辅助函数。
//!
//! Windows 侧走原生 `wlanapi.dll`（动态加载，见 `probe_windows.rs`）；
//! 非 Windows 平台统一返回 `WifiProbeState::Unsupported`。

use singbox_core::model::wifi_proxy::WifiProbeState;
#[cfg(target_os = "windows")]
use tokio::sync::mpsc;

/// 原始 Wi-Fi 探测快照（不含策略执行状态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiProbeSnapshot {
    pub state: WifiProbeState,
    pub current_ssid: Option<String>,
    pub saved_ssids: Vec<String>,
    pub message: Option<String>,
}

/// WLAN 事件通知信号。
#[cfg(target_os = "windows")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiChangeSignal {
    Connected,
    Disconnected,
    TopologyChanged,
}

/// 解码 IEEE 802.11 `DOT11_SSID` 原始字节。
///
/// `uSSIDLength` 上限为 32 字节；超出上限时按 32 截断，并剔除尾随 NUL 字节，
/// 保证畸形驱动返回也不会越界或污染字符串。
pub fn decode_dot11_ssid(length: u32, raw: &[u8; 32]) -> Option<String> {
    let clamped = (length as usize).min(raw.len());
    if clamped == 0 {
        return None;
    }
    let slice = &raw[..clamped];
    let trimmed_nul = slice.split(|&b| b == 0).next().unwrap_or(slice);
    if trimmed_nul.is_empty() {
        return None;
    }
    let decoded = String::from_utf8_lossy(trimmed_nul).into_owned();
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

/// 解码以 NUL 结尾的 UTF-16 缓冲区（如 `WCHAR strProfileName[256]`）。
pub fn decode_utf16_nul(buf: &[u16]) -> Option<String> {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if len == 0 {
        return None;
    }
    let decoded = String::from_utf16_lossy(&buf[..len]);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

/// 异步探测当前 Wi-Fi 状态。
///
/// 底层 Win32 WLAN API 走 RPC 调用可能短暂阻塞，统一在 `spawn_blocking` 中执行，
/// 避免占用 Tokio 异步工作线程。
pub async fn probe_wifi(include_saved: bool) -> WifiProbeSnapshot {
    #[cfg(target_os = "windows")]
    {
        match tokio::task::spawn_blocking(move || {
            super::probe_windows::probe_wifi_blocking(include_saved)
        })
        .await
        {
            Ok(snapshot) => snapshot,
            Err(err) => WifiProbeSnapshot {
                state: WifiProbeState::Unavailable,
                current_ssid: None,
                saved_ssids: Vec::new(),
                message: Some(format!("Wi-Fi 探测任务异常终止: {}", err)),
            },
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = include_saved;
        WifiProbeSnapshot {
            state: WifiProbeState::Unsupported,
            current_ssid: None,
            saved_ssids: Vec::new(),
            message: None,
        }
    }
}

/// 订阅 Windows 原生 WLAN ACM 状态变更通知。
#[cfg(target_os = "windows")]
pub async fn subscribe_wifi_notifications(
    tx: mpsc::Sender<WifiChangeSignal>,
) -> Result<super::probe_windows::WlanNotificationSubscription, String> {
    tokio::task::spawn_blocking(move || {
        super::probe_windows::WlanNotificationSubscription::open(tx)
    })
    .await
    .map_err(|e| format!("注册 WLAN 通知任务异常终止: {}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_dot11_ssid_handles_ascii_utf8_and_bounds() {
        let mut raw = [0u8; 32];
        let bytes = "家庭WiFi_5G".as_bytes();
        raw[..bytes.len()].copy_from_slice(bytes);
        assert_eq!(
            decode_dot11_ssid(bytes.len() as u32, &raw),
            Some("家庭WiFi_5G".to_string())
        );

        // 超长长度值必须安全截断到 32，不 panic
        let full = [b'a'; 32];
        assert_eq!(decode_dot11_ssid(99, &full), Some("a".repeat(32)));

        // 零长度或纯空白返回 None
        assert_eq!(decode_dot11_ssid(0, &full), None);
        let spaces = [b' '; 32];
        assert_eq!(decode_dot11_ssid(4, &spaces), None);
    }

    #[test]
    fn decode_utf16_nul_stops_at_first_terminator() {
        let mut buf = [0u16; 16];
        let encoded: Vec<u16> = "Office_5G".encode_utf16().collect();
        buf[..encoded.len()].copy_from_slice(&encoded);
        // 终止符后的脏数据不应被读出
        buf[encoded.len() + 1] = b'X' as u16;
        assert_eq!(decode_utf16_nul(&buf), Some("Office_5G".to_string()));
        assert_eq!(decode_utf16_nul(&[0u16; 4]), None);
    }
}
