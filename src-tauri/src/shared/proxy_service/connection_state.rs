//! `SubscribeConnections` 事件聚合与前端载荷映射。
//!
//! ## 为什么需要状态机
//!
//! sing-box 的 `SubscribeConnections` 是**增量事件流**：
//! - 建流后的第一帧 `reset=true`，携带当前全部活跃连接（可能还带历史关闭连接）；
//! - 之后的帧只包含发生变化的连接：NEW 带完整 Connection、UPDATE 通常只带
//!   `uplinkDelta/downlinkDelta`（没有 Connection）、CLOSED 只带 id（可能带关闭快照）；
//! - 只有 UPDATE 的流量增量，没有每帧全量列表。
//!
//! 旧中继把每一帧直接当成「当前活跃连接全集」发给前端，导致每来一条事件
//! 其余连接全部从界面消失；UPDATE 帧又因为 `connection=None` 被丢掉，速度永远不更新。
//! 这里用 [`ConnectionTracker`] 维护真实活跃集合，每帧都向前端输出完整快照。
//!
//! 同时补齐旧实现遗漏的协议字段：`chainList`、`processInfo`、以及
//! `source/destination`（`ip:port`）到 IP / 端口的结构化拆分。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::singbox_api::{
    Connection, ConnectionEvent, ConnectionEventType, ConnectionEvents, ProcessInfo,
};

/// 前端 `src/types/events.ts::ConnectionMetadata` 的后端映射。
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionMetadata {
    pub network: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(rename = "sourceIP")]
    pub source_ip: String,
    #[serde(rename = "destinationIP")]
    pub destination_ip: String,
    pub source_port: String,
    pub destination_port: String,
    pub host: String,
    pub dns_mode: String,
    pub process: String,
    pub process_path: String,
    pub inbound_name: String,
    pub inbound_user: String,
    pub uid: Option<i32>,
}

/// 前端 `ConnectionItem` 的后端映射。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionItem {
    pub id: String,
    pub chains: Vec<String>,
    pub rule: String,
    pub rule_payload: String,
    pub start: String,
    pub upload: i64,
    pub download: i64,
    pub metadata: ConnectionMetadata,
}

/// 前端 `ConnectionsDataPayload` 的后端映射。
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsPayload {
    pub connections: Vec<ConnectionItem>,
    pub upload_total: i64,
    pub download_total: i64,
    pub memory: u64,
}

#[derive(Debug, Clone)]
struct TrackedConnection {
    connection: Connection,
    upload: i64,
    download: i64,
}

/// 有状态的连接事件聚合器。每次调用 [`Self::apply`] 返回一份完整活跃快照。
#[derive(Debug, Default)]
pub struct ConnectionTracker {
    active: BTreeMap<String, TrackedConnection>,
}

impl ConnectionTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 应用一帧事件并返回当前活跃连接快照。
    ///
    /// `reset=true` 表示内核重建了事件基线（首次订阅或内核重启）：先清空旧状态，
    /// 再按顺序应用本帧中的连接。
    pub fn apply(&mut self, frame: &ConnectionEvents) -> ConnectionsPayload {
        if frame.reset {
            self.active.clear();
        }
        for event in &frame.events {
            self.apply_event(event);
        }
        self.payload()
    }

    fn apply_event(&mut self, event: &ConnectionEvent) {
        if event.event_type == ConnectionEventType::Closed {
            self.active.remove(&event.id);
            return;
        }

        if let Some(connection) = &event.connection {
            // 初始 reset 帧会把最近关闭的连接也作为 NEW 事件带上（closedAt 非 0）。
            // 活跃列表必须排除它们；前端的"已关闭"列表由活跃→消失的差集得到。
            if connection.closed_at > 0 {
                self.active.remove(&event.id);
                return;
            }
            let id = event.id.clone();
            let previous = self.active.get(&id);
            let upload = if connection.uplink_total != 0 {
                connection.uplink_total
            } else if connection.uplink != 0 {
                connection.uplink
            } else {
                previous
                    .map(|tracked| tracked.upload)
                    .unwrap_or(0)
                    .saturating_add(event.uplink_delta)
            };
            let download = if connection.downlink_total != 0 {
                connection.downlink_total
            } else if connection.downlink != 0 {
                connection.downlink
            } else {
                previous
                    .map(|tracked| tracked.download)
                    .unwrap_or(0)
                    .saturating_add(event.downlink_delta)
            };
            self.active.insert(
                id,
                TrackedConnection {
                    connection: connection.clone(),
                    upload,
                    download,
                },
            );
            return;
        }

        // UPDATE 帧通常只带 id 与 uplinkDelta/downlinkDelta，没有 Connection。
        if let Some(tracked) = self.active.get_mut(&event.id) {
            tracked.upload = tracked.upload.saturating_add(event.uplink_delta);
            tracked.download = tracked.download.saturating_add(event.downlink_delta);
        }
    }

    fn payload(&self) -> ConnectionsPayload {
        let mut connections = Vec::with_capacity(self.active.len());
        let mut upload_total: i64 = 0;
        let mut download_total: i64 = 0;
        for (id, tracked) in &self.active {
            upload_total = upload_total.saturating_add(tracked.upload);
            download_total = download_total.saturating_add(tracked.download);
            connections.push(map_connection(
                id,
                &tracked.connection,
                tracked.upload,
                tracked.download,
            ));
        }
        ConnectionsPayload {
            connections,
            upload_total,
            download_total,
            memory: 0,
        }
    }
}

fn map_connection(id: &str, connection: &Connection, upload: i64, download: i64) -> ConnectionItem {
    let (source_ip, source_port) = split_host_port(&connection.source);
    let (destination_ip, destination_port) = split_host_port(&connection.destination);
    let (process, process_path, uid) = process_details(connection.process_info.as_ref());
    let metadata = ConnectionMetadata {
        network: connection.network.clone(),
        ty: connection.inbound_type.clone(),
        source_ip,
        destination_ip,
        source_port,
        destination_port,
        host: connection.domain.clone(),
        dns_mode: String::new(),
        process,
        process_path,
        inbound_name: connection.inbound.clone(),
        inbound_user: connection.user.clone(),
        uid,
    };
    ConnectionItem {
        id: id.to_string(),
        chains: connection_chains(connection),
        rule: connection.rule.clone(),
        rule_payload: connection.rule.clone(),
        start: chrono::DateTime::from_timestamp_millis(connection.created_at)
            .map(|t| t.to_rfc3339())
            .unwrap_or_default(),
        upload,
        download,
        metadata,
    }
}

/// 优先使用内核提供的 `chainList`；旧内核没有该字段时再回退到
/// `outbound` + `fromOutbound` 的兼容推导。
fn connection_chains(connection: &Connection) -> Vec<String> {
    if !connection.chain_list.is_empty() {
        return connection.chain_list.clone();
    }
    let mut chains = Vec::new();
    if !connection.outbound.is_empty() {
        chains.push(connection.outbound.clone());
    }
    if !connection.from_outbound.is_empty() {
        for hop in connection.from_outbound.split(',') {
            let hop = hop.trim();
            if !hop.is_empty() {
                chains.push(hop.to_string());
            }
        }
    }
    chains
}

/// 把 `ip:port` / `[ipv6]:port` / `domain:port` 拆成 host 与端口。
///
/// 没有端口或纯 IPv6（未加方括号）时端口为空，host 原样保留，避免把 IPv6 地址拆坏。
fn split_host_port(value: &str) -> (String, String) {
    let value = value.trim();
    if value.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(rest) = value.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = &rest[..end];
            let port = rest[end + 1..].strip_prefix(':').unwrap_or("");
            if is_port(port) {
                return (host.to_string(), port.to_string());
            }
        }
    }
    if let Some((host, port)) = value.rsplit_once(':') {
        if !host.contains(':') && is_port(port) {
            return (host.to_string(), port.to_string());
        }
    }
    (value.to_string(), String::new())
}

fn is_port(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit())
}

/// 进程展示名优先级：可执行文件名 → Android 包名 → 空。
fn process_details(info: Option<&ProcessInfo>) -> (String, String, Option<i32>) {
    let Some(info) = info else {
        return (String::new(), String::new(), None);
    };
    let path = info.process_path.clone();
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| info.package_names.first().cloned())
        .unwrap_or_default();
    (name, path, Some(info.user_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(id: &str, source: &str, destination: &str) -> Connection {
        Connection {
            id: id.to_string(),
            inbound: "mixed-in".to_string(),
            inbound_type: "mixed".to_string(),
            network: "tcp".to_string(),
            source: source.to_string(),
            destination: destination.to_string(),
            domain: "example.com".to_string(),
            user: "alice".to_string(),
            outbound: "proxy".to_string(),
            from_outbound: "direct".to_string(),
            created_at: 1_700_000_000_000,
            uplink_total: 100,
            downlink_total: 200,
            chain_list: vec!["proxy".to_string(), "auto".to_string()],
            process_info: Some(ProcessInfo {
                process_id: 42,
                user_id: 1000,
                user_name: "alice".to_string(),
                process_path: "C:\\Program Files\\Browser\\chrome.exe".to_string(),
                package_names: vec![],
            }),
            ..Default::default()
        }
    }

    fn event(
        event_type: ConnectionEventType,
        id: &str,
        connection: Option<Connection>,
        up: i64,
        down: i64,
    ) -> ConnectionEvent {
        ConnectionEvent {
            event_type,
            id: id.to_string(),
            connection,
            uplink_delta: up,
            downlink_delta: down,
            closed_at: 0,
        }
    }

    #[test]
    fn reset_frame_maps_real_metadata_fields() {
        let mut tracker = ConnectionTracker::new();
        let payload = tracker.apply(&ConnectionEvents {
            events: vec![event(
                ConnectionEventType::New,
                "c1",
                Some(connection("c1", "[2001:db8::1]:51234", "93.184.216.34:443")),
                0,
                0,
            )],
            reset: true,
        });
        assert_eq!(payload.connections.len(), 1);
        let item = &payload.connections[0];
        assert_eq!(item.chains, vec!["proxy", "auto"]);
        assert_eq!(item.upload, 100);
        assert_eq!(item.download, 200);
        assert_eq!(item.metadata.source_ip, "2001:db8::1");
        assert_eq!(item.metadata.source_port, "51234");
        assert_eq!(item.metadata.destination_ip, "93.184.216.34");
        assert_eq!(item.metadata.destination_port, "443");
        assert_eq!(item.metadata.process, "chrome.exe");
        assert_eq!(
            item.metadata.process_path,
            "C:\\Program Files\\Browser\\chrome.exe"
        );
        assert_eq!(item.metadata.uid, Some(1000));
        assert_eq!(item.metadata.inbound_name, "mixed-in");
        assert_eq!(payload.upload_total, 100);
        assert_eq!(payload.download_total, 200);
    }

    #[test]
    fn update_delta_preserves_other_connections_and_accumulates() {
        let mut tracker = ConnectionTracker::new();
        tracker.apply(&ConnectionEvents {
            events: vec![
                event(
                    ConnectionEventType::New,
                    "c1",
                    Some(connection("c1", "10.0.0.1:1000", "1.1.1.1:443")),
                    0,
                    0,
                ),
                event(
                    ConnectionEventType::New,
                    "c2",
                    Some(connection("c2", "10.0.0.2:2000", "8.8.8.8:53")),
                    0,
                    0,
                ),
            ],
            reset: true,
        });

        let payload = tracker.apply(&ConnectionEvents {
            events: vec![event(ConnectionEventType::Update, "c1", None, 25, 75)],
            reset: false,
        });

        assert_eq!(payload.connections.len(), 2);
        let c1 = payload.connections.iter().find(|c| c.id == "c1").unwrap();
        assert_eq!(c1.upload, 125);
        assert_eq!(c1.download, 275);
        assert_eq!(payload.upload_total, 225);
        assert_eq!(payload.download_total, 475);
    }

    #[test]
    fn closed_event_removes_only_target_and_reset_clears_stale() {
        let mut tracker = ConnectionTracker::new();
        tracker.apply(&ConnectionEvents {
            events: vec![
                event(
                    ConnectionEventType::New,
                    "c1",
                    Some(connection("c1", "10.0.0.1:1000", "1.1.1.1:443")),
                    0,
                    0,
                ),
                event(
                    ConnectionEventType::New,
                    "c2",
                    Some(connection("c2", "10.0.0.2:2000", "8.8.8.8:53")),
                    0,
                    0,
                ),
            ],
            reset: true,
        });
        let payload = tracker.apply(&ConnectionEvents {
            events: vec![event(ConnectionEventType::Closed, "c1", None, 0, 0)],
            reset: false,
        });
        assert_eq!(payload.connections.len(), 1);
        assert_eq!(payload.connections[0].id, "c2");

        let payload = tracker.apply(&ConnectionEvents {
            events: vec![],
            reset: true,
        });
        assert!(payload.connections.is_empty());
        assert_eq!(payload.upload_total, 0);
    }

    #[test]
    fn reset_frame_skips_already_closed_connections() {
        let mut closed = connection("closed", "10.0.0.3:3000", "1.1.1.1:80");
        closed.closed_at = 1_700_000_001_000;
        let mut tracker = ConnectionTracker::new();
        let payload = tracker.apply(&ConnectionEvents {
            events: vec![
                event(ConnectionEventType::New, "closed", Some(closed), 0, 0),
                event(
                    ConnectionEventType::New,
                    "live",
                    Some(connection("live", "10.0.0.1:1000", "1.1.1.1:443")),
                    0,
                    0,
                ),
            ],
            reset: true,
        });
        assert_eq!(payload.connections.len(), 1);
        assert_eq!(payload.connections[0].id, "live");
    }

    #[test]
    fn legacy_chain_fallback_and_host_port_edge_cases() {
        assert_eq!(
            split_host_port("[2001:db8::1]:443"),
            ("2001:db8::1".to_string(), "443".to_string())
        );
        assert_eq!(
            split_host_port("2001:db8::1"),
            ("2001:db8::1".to_string(), String::new())
        );
        assert_eq!(
            split_host_port("example.com"),
            ("example.com".to_string(), String::new())
        );
        let mut conn = connection("c1", "1.1.1.1:1", "2.2.2.2:2");
        conn.chain_list.clear();
        assert_eq!(connection_chains(&conn), vec!["proxy", "direct"]);
    }
}
