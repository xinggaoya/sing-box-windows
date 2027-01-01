//! sing-box gRPC API 数据类型（手写，对应 `daemon.StartedService` proto 中我们关心的子集）
//!
//! ## ts-rs 导出
//!
//! 本文件的所有跨端类型都经 ts-rs 导出到 `src/types/generated/`，是前后端的**唯一事实来源**。
//! 前端不得再手写这些结构的 TypeScript 声明（详见 `docs/implementation-plan-2026-10.md` 阶段 0）。
//!
//! ### ⚠️ serde 与 ts-rs 的 rename：默认会传导，但仍要显式写 `#[ts(...)]`
//!
//! ts-rs 11 默认开启 `serde-compat` 特性，**会继承** serde 的 `rename` / `rename_all`，
//! 所以只写 `#[serde(rename_all = "camelCase")]` 也能生成出 camelCase 的 TS 字段。
//!
//! 但两者的**优先级**是 `#[ts(...)]` 覆盖 serde，且继承行为依赖 feature 开关——
//! 一旦两边写得不一样（历史代码里很容易发生），最终以 `#[ts(...)]` 为准。
//! 因此约定：**凡是带 serde rename 的结构体都显式写 `#[ts(rename_all = ...)]`**，
//! 让生成的 TS 字段名不依赖任何隐式行为。
//!
//! `src/types/generated/grpc-types.test.ts` 会对本文件做正则扫描来守护这条约定。

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/Groups.ts")]
pub struct Groups {
    pub group: Vec<Group>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/Group.ts")]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct Group {
    pub tag: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub group_type: String,
    pub selectable: bool,
    pub selected: String,
    pub is_expand: bool,
    pub items: Vec<GroupItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/GroupItem.ts")]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct GroupItem {
    pub tag: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub item_type: String,
    /// ts-rs 默认把 i64 映射成 `bigint`，但 JSON 里就是普通数字；
    /// 显式覆写成 `number` 才能和实际载荷、以及前端既有写法一致。
    #[ts(type = "number")]
    pub url_test_time: i64,
    pub url_test_delay: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/OutboundList.ts")]
pub struct OutboundList {
    pub outbounds: Vec<GroupItem>,
}

// === sing-box 1.14 gRPC API 新增类型 ===

/// sing-box 1.14 新增：服务（由多条 server-streaming 聚合而成）
///
/// ⚠️ 上游 `daemon.StartedService` **没有** `GetServices` 这个 unary 方法，
/// 服务状态只能从 `SubscribeTailscaleStatus` / `SubscribeUSBIPServerStatus` /
/// `SubscribeOpenConnectStatus` / `SubscribeOpenVPNStatus` 四条流里读，
/// 由后端聚合后通过 Tauri event 推给前端（见 `kernel_service/event.rs`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/Service.ts")]
pub struct Service {
    /// 端点 / 服务器 tag
    pub name: String,
    /// 服务类型：tailscale / usbip / openconnect / openvpn
    pub r#type: String,
    /// 是否处于可用状态
    pub running: bool,
    /// 状态详情（stateText / 错误信息等）
    ///
    /// ⚠️ 不要在这里拼带语言的句子（如「3 个设备」）：
    /// 后端拼出来的中文会原样显示在界面上，非中文用户看到的就是混杂文案。
    /// 需要计数的场景用 [`Service::device_count`] 传结构化数据，由前端用语言包组装。
    pub detail: String,
    /// 设备数（仅 USB/IP 服务有；其余为 None）
    pub device_count: Option<u32>,
    /// USB/IP 服务是否以只读模式共享（1.15+ 新增字段，旧内核恒为 false）
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/ServiceList.ts")]
pub struct ServiceList {
    pub services: Vec<Service>,
}

/// sing-box 1.14 新增：网络质量测试结果
///
/// ⚠️ 上游没有 `NetworkQualityTest` unary 方法，只有
/// `StartNetworkQualityTest(NetworkQualityTestRequest) returns (stream NetworkQualityTestProgress)`，
/// 因此结果由 streaming 的**最终帧**（`isFinal=true`）解码得到。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/NetworkQualityResult.ts"
)]
pub struct NetworkQualityResult {
    pub tcp_rtt_ms: i32,
    /// 带宽单位 bps；见 `GroupItem::url_test_time` 的 `#[ts(type = "number")]` 说明。
    #[ts(type = "number")]
    pub download_speed_bps: i64,
    pub download_latency_ms: i32,
    #[ts(type = "number")]
    pub upload_speed_bps: i64,
    pub upload_latency_ms: i32,
    /// 以下精度字段为 1.14 起上游 `NetworkQualityTestProgress` 的 10~13 号字段，
    /// 表示对应测量值的置信度（0~100）。旧版本缺失时按 0 处理。
    pub download_capacity_accuracy: i32,
    pub upload_capacity_accuracy: i32,
    pub download_latency_accuracy: i32,
    pub upload_latency_accuracy: i32,
}

/// `StartNetworkQualityTest` 的请求参数。
///
/// 上游 1.14 的请求并非空消息：字段 1 configURL / 2 outboundTag / 3 serial /
/// 4 maxRuntimeSeconds / 5 http3。旧实现固定发送空请求，等于永远使用内核默认
/// 出站与默认配置，无法指定节点、串行测量、限制时长或启用 HTTP/3。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/NetworkQualityTestRequest.ts"
)]
#[serde(default, rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct NetworkQualityTestRequest {
    /// 测速配置 URL；留空使用上游默认配置
    pub config_url: String,
    /// 指定出站 tag；留空使用默认出站
    pub outbound_tag: String,
    /// 是否串行测量（默认并行）
    pub serial: bool,
    /// 最长运行时间（秒）；0 表示上游默认
    pub max_runtime_seconds: i32,
    /// 是否允许 HTTP/3 测量
    pub http3: bool,
}

/// `StartSTUNTest` 的最终结果（NAT 类型探测）。
///
/// 上游流式返回 `STUNTestProgress`，这里只保留 `isFinal=true` 帧中的结果字段。
/// `nat_mapping` / `nat_filtering` 是上游 `common/stun` 的枚举值：
/// 0 未知、2 endpoint-independent、3 address-dependent、4 address-and-port-dependent
/// （具体取值由内核定义，前端按数字展示或做本地化映射，不在协议层翻译）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/StunTestResult.ts")]
pub struct StunTestResult {
    pub external_addr: String,
    pub latency_ms: i32,
    pub nat_mapping: i32,
    pub nat_filtering: i32,
    pub nat_type_supported: bool,
}

/// 网络质量测试的**一帧**进度（`NetworkQualityTestProgress`）。
///
/// 内部中间类型：streaming 会推很多帧，只有 `is_final=true` 的那帧才是结果。
#[derive(Debug, Clone, Default)]
pub struct NetworkQualityFrame {
    /// 已换算好的结果字段
    pub result: NetworkQualityResult,
    /// 是否为最后一帧
    pub is_final: bool,
    /// 内核报告的错误信息
    pub error: String,
}

/// `StartSTUNTest` 的一帧进度（`STUNTestProgress`）。
#[derive(Debug, Clone, Default)]
pub struct StunTestFrame {
    pub result: StunTestResult,
    pub is_final: bool,
    pub error: String,
}

/// sing-box 1.14 新增：已弃用字段告警（GetDeprecatedWarnings）
/// 用于启动后提示用户哪些配置字段将在后续版本（1.16）被移除。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/DeprecatedWarning.ts"
)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct DeprecatedWarning {
    pub message: String,
    pub impending: bool,
    pub migration_link: String,
    pub description: String,
    pub deprecated_version: String,
    pub scheduled_version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/DeprecatedWarnings.ts"
)]
pub struct DeprecatedWarnings {
    pub warnings: Vec<DeprecatedWarning>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export, export_to = "../../../src/types/generated/ServiceStatus.ts")]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum ServiceStatus {
    #[default]
    Idle,
    Starting,
    Started,
    Stopping,
    Fatal,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/Status.ts")]
pub struct Status {
    /// i64/u64 在 JSON 里是普通数字，统一覆写成 `number`（见 GroupItem::url_test_time）。
    #[ts(type = "number")]
    pub memory: u64,
    pub goroutines: i32,
    pub connections_in: i32,
    pub connections_out: i32,
    pub traffic_available: bool,
    #[ts(type = "number")]
    pub uplink: i64,
    #[ts(type = "number")]
    pub downlink: i64,
    #[ts(type = "number")]
    pub uplink_total: i64,
    #[ts(type = "number")]
    pub downlink_total: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export, export_to = "../../../src/types/generated/LogLevel.ts")]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum LogLevel {
    #[default]
    Info,
    Panic,
    Fatal,
    Error,
    Warn,
    Debug,
    Trace,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/LogEntry.ts")]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/Log.ts")]
pub struct Log {
    pub messages: Vec<LogEntry>,
    pub reset: bool,
    /// 1.15+ 新增：当前默认日志级别（上游用 `optional` 表示是否携带）。
    /// 1.14 的 `Log` 消息没有该字段，解码结果为 `None`。
    #[serde(default)]
    pub default_level: Option<LogLevel>,
}

/// `SubscribeClashMode` 推送的当前模式（`ClashMode.mode = 3`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClashMode {
    pub mode: String,
}

/// 内核通知（`SubscribeNotifications` 的 send 分支）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notification {
    pub identifier: String,
    pub type_name: String,
    pub type_id: i32,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub open_url: String,
}

/// 内核通知撤回（`SubscribeNotifications` 的 cancel 分支）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationCancel {
    pub identifier: String,
    pub type_id: i32,
}

/// `SubscribeNotifications` 的事件（oneof send / cancel）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationEvent {
    Send(Notification),
    Cancel(NotificationCancel),
}

/// Tailscale Ping 的单次响应（`StartTailscalePing` 流）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TailscalePingResponse {
    pub latency_ms: f64,
    pub is_direct: bool,
    pub endpoint: String,
    pub derp_region_id: i32,
    pub derp_region_code: String,
    pub error: String,
    pub peer_relay: String,
}

/// Tailscale 证书签发结果（`GetTailscaleCertificate`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TailscaleCertificate {
    pub certificate_pem: Vec<u8>,
    pub private_key_pem: Vec<u8>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/ConnectionEventType.ts"
)]
pub enum ConnectionEventType {
    #[default]
    New = 0,
    Update = 1,
    Closed = 2,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/ConnectionEvent.ts")]
pub struct ConnectionEvent {
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub event_type: ConnectionEventType,
    pub id: String,
    pub connection: Option<Connection>,
    #[ts(type = "number")]
    pub uplink_delta: i64,
    #[ts(type = "number")]
    pub downlink_delta: i64,
    #[ts(type = "number")]
    pub closed_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/ConnectionEvents.ts")]
pub struct ConnectionEvents {
    pub events: Vec<ConnectionEvent>,
    pub reset: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/Connection.ts")]
pub struct Connection {
    pub id: String,
    pub inbound: String,
    pub inbound_type: String,
    pub ip_version: i32,
    pub network: String,
    pub source: String,
    pub destination: String,
    pub domain: String,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub from_outbound: String,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub closed_at: i64,
    #[ts(type = "number")]
    pub uplink: i64,
    #[ts(type = "number")]
    pub downlink: i64,
    #[ts(type = "number")]
    pub uplink_total: i64,
    #[ts(type = "number")]
    pub downlink_total: i64,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub outbound: String,
    #[serde(default)]
    pub outbound_type: String,
    /// 实际出站链路（上游 1.14 起提供；旧实现只从 outbound/from_outbound 猜测）
    #[serde(default)]
    pub chain_list: Vec<String>,
    /// 进程信息（上游 1.14 起在 Connection 22 号字段提供）
    #[serde(default)]
    pub process_info: Option<ProcessInfo>,
}

/// 连接关联的进程信息（`Connection.processInfo`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/ProcessInfo.ts")]
pub struct ProcessInfo {
    pub process_id: u32,
    pub user_id: i32,
    pub user_name: String,
    pub process_path: String,
    pub package_names: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/ClashModeStatus.ts")]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct ClashModeStatus {
    pub mode_list: Vec<String>,
    pub current_mode: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/ServiceStatusSnapshot.ts"
)]
pub struct ServiceStatusSnapshot {
    pub status: ServiceStatus,
    pub error_message: String,
}

impl From<i32> for ServiceStatus {
    fn from(value: i32) -> Self {
        match value {
            1 => Self::Starting,
            2 => Self::Started,
            3 => Self::Stopping,
            4 => Self::Fatal,
            _ => Self::Idle,
        }
    }
}

impl From<i32> for LogLevel {
    fn from(value: i32) -> Self {
        match value {
            0 => Self::Panic,
            1 => Self::Fatal,
            2 => Self::Error,
            3 => Self::Warn,
            4 => Self::Info,
            5 => Self::Debug,
            6 => Self::Trace,
            _ => Self::Info,
        }
    }
}

impl From<i32> for ConnectionEventType {
    fn from(value: i32) -> Self {
        match value {
            1 => Self::Update,
            2 => Self::Closed,
            _ => Self::New,
        }
    }
}
