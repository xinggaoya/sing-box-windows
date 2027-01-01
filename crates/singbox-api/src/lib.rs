//! `singbox-api`：sing-box 1.14+ 官方 gRPC API 客户端（协议层 + 可替换传输层）
//!
//! 完全替代 `experimental.clash_api` 的 HTTP RESTful 调用。
//!
//! ## 分层
//!
//! | 层 | 位置 | 内容 |
//! | --- | --- | --- |
//! | 协议层 | `client.rs` / `proto.rs` / `types.rs` | protobuf 编解码、gRPC 线格式帧、方法名、订阅循环 |
//! | 传输层 | `transport/` | **怎么建连**——桌面端 gRPC-Web over HTTP/1.1；移动端原生 gRPC over Unix socket |
//!
//! 上游 `daemon.StartedService` 是**同一个服务**，两端只是接入方式不同，
//! 所以协议层完全共用，差异被隔离在 `GrpcTransport` trait 的实现里。
//!
//! ## gRPC 线格式（两端共用）
//!
//! - 帧：`[flag:u8][length:u32 BE][payload]`
//!   - flag `0x00` = 数据帧（payload 是 protobuf message）
//!   - flag `0x80` = trailer 帧（payload 是 `key: value\r\n` 文本）
//! - 服务全名：`daemon.StartedService`
//!
//! gRPC-Web 只是把这些帧放进 HTTP body；原生 gRPC（移动端）用的是同一套帧格式。
//!
//! ## 传输
//!
//! - 桌面端：`transport/grpc_web.rs` —— HTTP/1.1 + gRPC-Web。
//!   端点 `POST http://127.0.0.1:<api_port>/daemon.StartedService/<Method>`，
//!   必填 header `Content-Type: application/grpc-web+proto` / `X-Grpc-Web: 1` / `TE: trailers`。
//!   ⚠️ 该传输的 reqwest 客户端必须 `.no_proxy()`（Windows 上 TUN 客户端可能残留
//!   `127.0.0.1:12080` 代理配置，会让请求走代理而不是直连内核）。
//! - 移动端：进程内 libbox 的原生 gRPC over Unix socket（子项目②「安卓打通」实现）。

pub mod client;
pub mod proto;
pub mod transport;
pub mod types;

pub use client::{
    api_version_at_least, encode_bool_field, encode_field_tag, encode_request_frame, encode_string,
    encode_string_field, encode_varint, encode_varint_i64, is_supported_api_version,
    parse_grpc_frames, parse_trailer_headers, read_frame, ApiClientConfig, ApiClientHandle,
    ApiError, ApiResult, ClashModeSubscription, GroupsSubscription, GrpcFrame, GrpcFrames,
    GrpcTrailers, NotificationSubscription, ServiceStreamKind, ServiceSubscription,
    TailscalePingSubscription, API_VERSION_1_14, API_VERSION_1_15, LATEST_VERIFIED_API_VERSION,
    MIN_API_VERSION,
};
#[cfg(feature = "grpc-web")]
pub use transport::{grpc_web::HttpStream, GrpcWebTransport};
pub use transport::{GrpcStream, GrpcTransport};
pub use types::{
    ClashMode, ClashModeStatus, Connection, ConnectionEvent, ConnectionEventType, ConnectionEvents,
    DeprecatedWarning, DeprecatedWarnings, Group, GroupItem, Groups, Log, LogEntry, LogLevel,
    NetworkQualityResult, NetworkQualityTestRequest, Notification, NotificationCancel,
    NotificationEvent, OutboundList, ProcessInfo, Service, ServiceList, ServiceStatus,
    ServiceStatusSnapshot, Status, StunTestResult, TailscaleCertificate, TailscalePingResponse,
};

/// 上游 gRPC 服务全名。
///
/// **协议知识，两端共用**——移动端的原生 gRPC 传输也用同一个服务名。
pub const SERVICE_NAME: &str = "daemon.StartedService";
