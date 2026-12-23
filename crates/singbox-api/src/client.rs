//! sing-box 1.14+ `type: api` 客户端 —— **协议层**
//!
//! 这一层与「怎么建连」无关，只管：
//!
//! - **方法名**（只暴露上游 `daemon.StartedService` 真实存在的方法）
//! - **gRPC 线格式帧**：`[flag:u8][length:u32 BE][payload]`
//!   - data frame（flag `0x00`）：payload 是 protobuf message —— **两端共用**
//!   - trailer frame（flag `0x80`）：payload 是 `key: value\r\n` 文本 ——
//!     **gRPC-Web 专属约定**（原生 gRPC 的 trailer 由 h2 的 trailer HEADERS 帧提供，
//!     不在 body 里）；本层保留它是因为 gRPC-Web 传输要用
//! - **订阅循环**：把流里的帧解成 `Status` / `Groups` / `Log` / `ConnectionEvents`
//!
//! 传输（怎么把字节送出去）由 `crate::transport` 的 `GrpcTransport` trait 决定：
//! 桌面端是 `transport/grpc_web.rs`（HTTP/1.1 + gRPC-Web），
//! 移动端是进程内 libbox 的原生 gRPC over Unix socket。
//!
//! 参考：[gRPC-Web spec](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-WEB.md)

#[cfg(feature = "grpc-web")]
use crate::transport::GrpcWebTransport;
use crate::transport::{GrpcStream, GrpcTransport};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::warn;

use super::proto::{decode_error_to_string, Decoder};
use super::types::{ClashModeStatus, ConnectionEvents, Groups, Log, Status};

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// 传输层故障（建连失败、IO 错误、超时……）。
    ///
    /// **预留给非 HTTP 传输**（移动端的 Unix socket + h2）；
    /// 桌面端的 gRPC-Web 传输仍用 `Http`，以保持既有错误文案不变。
    #[error("transport error: {0}")]
    Transport(String),
    /// HTTP 层与帧级截断故障。
    ///
    /// 桌面端的 gRPC-Web 传输产生（建连失败 / IO 错误 / HTTP 非 2xx /
    /// 响应体帧被截断）——文案与搬迁前保持一致，**不要**改。
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("gRPC status {status}: {message}")]
    Grpc { status: i32, message: String },
    #[error("decode error: {0}")]
    Decode(String),
    #[error("connection closed")]
    Closed,
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Clone)]
/// 内核接入配置。
///
/// ⚠️ **仅 gRPC-Web 传输使用**——`host` / `port` / `secret` 描述的是
/// 「HTTP 端点 + Bearer 鉴权」，而移动端的进程内 libbox 走 Unix socket
/// （鉴权走 `x-command-secret`），没有 host/port 概念。
///
/// 移动端用 [`ApiClientHandle::with_transport`] 注入自己的传输时，
/// 仍需传一个实例作为占位（内容不会被移动端传输读取）。
pub struct ApiClientConfig {
    pub host: String,
    pub port: u16,
    pub secret: String,
}

impl ApiClientConfig {
    pub fn localhost(port: u16) -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port,
            secret: String::new(),
        }
    }

    /// HTTP 端点前缀（仅 gRPC-Web 传输使用）。
    #[cfg(feature = "grpc-web")]
    pub(crate) fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }
}

/// 共享配置：跨任务 / 跨线程
#[derive(Clone)]
pub struct ApiClientHandle {
    config: Arc<ApiClientConfig>,
    /// 传输层：桌面端是 gRPC-Web over HTTP/1.1；移动端（进程内 libbox）可换成
    /// 原生 gRPC / HTTP/2 over Unix socket。协议编解码与订阅逻辑在两层之上共用。
    transport: Arc<dyn GrpcTransport>,
}

impl ApiClientHandle {
    /// 用默认的 gRPC-Web 传输构造句柄（桌面端）。
    ///
    /// 移动端**不用**这个入口——它没有 gRPC-Web 传输，
    /// 应改用 [`ApiClientHandle::with_transport`] 注入自己的原生 gRPC 传输。
    #[cfg(feature = "grpc-web")]
    pub fn new(config: ApiClientConfig) -> ApiResult<Self> {
        let transport = GrpcWebTransport::new(config.clone())?;
        Self::with_transport(config, Arc::new(transport))
    }

    /// 用指定传输构造句柄。
    ///
    /// 传输的差异只在“怎么建连”——方法名、protobuf 编解码、订阅循环与响应类型
    /// 在两端完全共用，因此换传输不影响上层语义。
    pub fn with_transport(
        config: ApiClientConfig,
        transport: Arc<dyn GrpcTransport>,
    ) -> ApiResult<Self> {
        Ok(Self {
            config: Arc::new(config),
            transport,
        })
    }

    pub fn config(&self) -> &ApiClientConfig {
        &self.config
    }

    /// 发起一次 unary RPC
    pub async fn unary(&self, method: &str, body: &[u8]) -> ApiResult<Vec<u8>> {
        self.unary_with_timeout(method, body, None).await
    }

    /// 带独立超时的 unary RPC。共享 client 有 15s 总超时（`ApiClientHandle::new`）,
    /// 慢 RPC（如 NetworkQualityTest 要跑带宽压测）需要单独放宽。
    pub async fn unary_with_timeout(
        &self,
        method: &str,
        body: &[u8],
        timeout: Option<Duration>,
    ) -> ApiResult<Vec<u8>> {
        self.transport.unary(method, body.to_vec(), timeout).await
    }

    /// 一次性获取 Groups 快照
    pub async fn get_groups_snapshot(&self) -> ApiResult<Groups> {
        // SubscribeGroups 是 server-streaming,取首个 data frame 作为快照
        let mut stream = self.subscribe_groups().await?;
        stream.next().await?.ok_or(ApiError::Closed)
    }

    /// sing-box 1.14+：获取所有出站快照
    /// 官方 API 没有 unary `GetOutbounds`，只有 server-streaming `SubscribeOutbounds`，
    /// 与 `get_groups_snapshot` 同样取首个 data frame 作为快照。
    /// 用于恢复代理提供者/全量出站列表 UI。
    pub async fn get_outbounds(&self) -> ApiResult<super::types::OutboundList> {
        let mut stream = self
            .transport
            .open_stream("SubscribeOutbounds", Vec::new())
            .await?;
        let frame = GrpcStream::next(&mut stream)
            .await?
            .ok_or(ApiError::Closed)?;
        super::proto::decode_outbound_list(&frame)
            .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))
    }

    /// sing-box 1.14+：获取已弃用字段告警（GetDeprecatedWarnings）
    /// 内核启动后调用，提示用户配置中仍在使用、将在 1.16 被移除的字段。
    pub async fn get_deprecated_warnings(&self) -> ApiResult<super::types::DeprecatedWarnings> {
        let resp = self.unary("GetDeprecatedWarnings", &[]).await?;
        super::proto::decode_deprecated_warnings(&resp)
            .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))
    }

    /// GetVersion
    pub async fn get_version(&self) -> ApiResult<(String, i32)> {
        let resp = self.unary("GetVersion", &[]).await?;
        let mut dec = Decoder::new(&resp);
        let mut version = String::new();
        let mut api_version = 0i32;
        while !dec.eof() {
            let tag = dec
                .read_varint()
                .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?;
            let field = (tag >> 3) as u32;
            let wire = (tag & 0x07) as u8;
            match (field, wire) {
                (1, 2) => {
                    version = dec
                        .read_string()
                        .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?
                }
                (2, 0) => {
                    api_version = dec
                        .read_i32()
                        .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?
                }
                _ => dec
                    .skip_field(wire)
                    .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?,
            }
        }
        Ok((version, api_version))
    }

    /// GetClashModeStatus
    pub async fn get_clash_mode_status(&self) -> ApiResult<ClashModeStatus> {
        let resp = self.unary("GetClashModeStatus", &[]).await?;
        super::proto::decode_clash_mode_status(&resp)
            .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))
    }

    /// GetStartedAt
    pub async fn get_started_at(&self) -> ApiResult<i64> {
        let resp = self.unary("GetStartedAt", &[]).await?;
        let mut dec = Decoder::new(&resp);
        while !dec.eof() {
            let tag = dec
                .read_varint()
                .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?;
            let field = (tag >> 3) as u32;
            let wire = (tag & 0x07) as u8;
            if field == 1 && wire == 0 {
                return dec
                    .read_i64()
                    .map_err(|e| ApiError::Decode(decode_error_to_string(&e)));
            }
            dec.skip_field(wire)
                .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?;
        }
        Ok(0)
    }

    /// SelectOutbound
    pub async fn select_outbound(&self, group_tag: &str, outbound_tag: &str) -> ApiResult<()> {
        // SelectOutboundRequest { groupTag=1, outboundTag=2 }
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(1, 2));
        body.extend_from_slice(&encode_string(group_tag));
        body.extend_from_slice(&encode_field_tag(2, 2));
        body.extend_from_slice(&encode_string(outbound_tag));
        let _ = self.unary("SelectOutbound", &body).await?;
        Ok(())
    }

    /// URLTest
    pub async fn url_test(&self, outbound_tag: &str) -> ApiResult<()> {
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(1, 2));
        body.extend_from_slice(&encode_string(outbound_tag));
        let _ = self.unary("URLTest", &body).await?;
        Ok(())
    }

    /// CloseConnection
    pub async fn close_connection(&self, id: &str) -> ApiResult<()> {
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(1, 2));
        body.extend_from_slice(&encode_string(id));
        let _ = self.unary("CloseConnection", &body).await?;
        Ok(())
    }

    /// CloseAllConnections
    pub async fn close_all_connections(&self) -> ApiResult<()> {
        let _ = self.unary("CloseAllConnections", &[]).await?;
        Ok(())
    }

    /// SetClashMode（ClashMode message, mode field number = 3）
    pub async fn set_clash_mode(&self, mode: &str) -> ApiResult<()> {
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(3, 2));
        body.extend_from_slice(&encode_string(mode));
        let _ = self.unary("SetClashMode", &body).await?;
        Ok(())
    }

    /// SetGroupExpand
    pub async fn set_group_expand(&self, group_tag: &str, is_expand: bool) -> ApiResult<()> {
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(1, 2));
        body.extend_from_slice(&encode_string(group_tag));
        body.extend_from_slice(&encode_field_tag(2, 0));
        body.extend_from_slice(&encode_varint_i64(if is_expand { 1 } else { 0 }));
        let _ = self.unary("SetGroupExpand", &body).await?;
        Ok(())
    }

    /// SubscribeGroups（server-streaming）
    /// 返回的每帧是 proto Groups(含每个 group 当前 selected / 每个 item 的 url_test_delay)
    pub async fn subscribe_groups(&self) -> ApiResult<GroupsSubscription> {
        let stream = self
            .transport
            .open_stream("SubscribeGroups", Vec::new())
            .await?;
        let (tx, rx) = mpsc::channel::<Groups>(16);
        let task = tokio::spawn(spawn_groups_loop(stream, tx));
        Ok(GroupsSubscription { rx, _task: task })
    }

    /// SubscribeStatus（server-streaming）
    pub async fn subscribe_status(&self, interval_nanos: i64) -> ApiResult<StatusSubscription> {
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(1, 0));
        body.extend_from_slice(&encode_varint_i64(interval_nanos));
        let stream = self.transport.open_stream("SubscribeStatus", body).await?;
        let (tx, rx) = mpsc::channel::<Status>(32);
        let task = tokio::spawn(spawn_status_loop(stream, tx));
        Ok(StatusSubscription { rx, _task: task })
    }

    /// SubscribeServiceStatus（server-streaming）
    /// 返回 ServiceStatus{status: IDLE/STARTING/STARTED/STOPPING/FATAL, errorMessage}
    /// 用于探测内核运行状态(替代 1.13 的 experimental.clash_api HTTP /version)。
    pub async fn subscribe_service_status(&self) -> ApiResult<ServiceStatusSubscription> {
        let stream = self
            .transport
            .open_stream("SubscribeServiceStatus", Vec::new())
            .await?;
        let (tx, rx) = mpsc::channel::<super::types::ServiceStatusSnapshot>(8);
        let task = tokio::spawn(spawn_service_status_loop(stream, tx));
        Ok(ServiceStatusSubscription { rx, _task: task })
    }

    /// SubscribeLog（server-streaming）
    pub async fn subscribe_log(&self) -> ApiResult<LogSubscription> {
        let stream = self
            .transport
            .open_stream("SubscribeLog", Vec::new())
            .await?;
        let (tx, rx) = mpsc::channel::<Log>(64);
        let task = tokio::spawn(spawn_log_loop(stream, tx));
        Ok(LogSubscription { rx, _task: task })
    }

    /// 订阅服务状态（Tailscale / USBIP / OpenConnect / OpenVPN）
    ///
    /// ⚠️ 上游 `daemon.StartedService` **没有** `GetServices` unary 方法，
    /// 服务状态只能从这四条 server-streaming 里读；后端把四条流聚合成
    /// `ServiceList` 后通过 Tauri event 推给前端。
    pub async fn subscribe_services(
        &self,
        kind: ServiceStreamKind,
    ) -> ApiResult<ServiceSubscription> {
        let stream = self
            .transport
            .open_stream(kind.method(), Vec::new())
            .await?;
        let (tx, rx) = mpsc::channel::<Vec<super::types::Service>>(16);
        let task = tokio::spawn(spawn_service_loop(stream, tx, kind));
        Ok(ServiceSubscription { rx, _task: task })
    }

    /// 网络质量测试：订阅 `StartNetworkQualityTest` 并取**最终帧**。
    ///
    /// ⚠️ 上游没有 `NetworkQualityTest` unary 方法，只有 server-streaming 版本。
    pub async fn network_quality_test(&self) -> ApiResult<super::types::NetworkQualityResult> {
        const TIMEOUT: Duration = Duration::from_secs(90);
        let mut stream = self
            .transport
            .open_stream("StartNetworkQualityTest", Vec::new())
            .await?;
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(ApiError::Http(
                    "network quality test timed out (90s)".to_string(),
                ));
            }
            let next = tokio::time::timeout(remaining, GrpcStream::next(&mut stream)).await;
            let frame = match next {
                Ok(Ok(Some(buf))) => buf,
                Ok(Ok(None)) => {
                    return Err(ApiError::Http(
                        "network quality test stream ended prematurely".to_string(),
                    ));
                }
                Ok(Err(e)) => return Err(e),
                Err(_) => {
                    return Err(ApiError::Http(
                        "network quality test timed out (90s)".to_string(),
                    ));
                }
            };
            let frame = super::proto::decode_network_quality_frame(&frame)
                .map_err(|e| ApiError::Decode(decode_error_to_string(&e)))?;
            if !frame.error.is_empty() {
                return Err(ApiError::Http(frame.error));
            }
            if frame.is_final {
                return Ok(frame.result);
            }
        }
    }

    /// SubscribeConnections（server-streaming）
    pub async fn subscribe_connections(
        &self,
        interval_nanos: i64,
    ) -> ApiResult<ConnectionsSubscription> {
        let mut body = Vec::new();
        body.extend_from_slice(&encode_field_tag(1, 0));
        body.extend_from_slice(&encode_varint_i64(interval_nanos));
        let stream = self
            .transport
            .open_stream("SubscribeConnections", body)
            .await?;
        let (tx, rx) = mpsc::channel::<ConnectionEvents>(128);
        let task = tokio::spawn(spawn_connections_loop(stream, tx));
        Ok(ConnectionsSubscription { rx, _task: task })
    }

    /// 探测服务状态：通过 SubscribeServiceStatus 拿 sing-box 1.14 真实状态。
    /// 这是 sing-box 1.14 替代 experimental.clash_api HTTP /version 的官方方式。
    /// 拿到任一帧即返回 ServiceStatus{status, errorMessage}。
    ///
    /// ⚠️ `SubscribeServiceStatus` **不保证立即推首帧**（只在状态变化时推），
    /// 无限等待会让调用方卡到客户端 15s 总超时。这里给首帧单独设上限，
    /// 超时按 `Idle` 返回并附说明，避免探测接口把整个 UI 拖死。
    pub async fn probe_service_status(&self) -> ApiResult<super::types::ServiceStatusSnapshot> {
        const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(3);
        let mut sub = self.subscribe_service_status().await?;
        let result = tokio::time::timeout(FIRST_FRAME_TIMEOUT, sub.next()).await;
        sub.close().await;
        match result {
            Ok(Ok(Some(snap))) => Ok(snap),
            Ok(Ok(None)) => Ok(super::types::ServiceStatusSnapshot {
                status: super::types::ServiceStatus::Idle,
                error_message: "service status stream returned no frames".to_string(),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Ok(super::types::ServiceStatusSnapshot {
                status: super::types::ServiceStatus::Idle,
                error_message:
                    "内核未在 3 秒内推送服务状态（SubscribeServiceStatus 不保证立即推帧）"
                        .to_string(),
            }),
        }
    }
}

// ============ gRPC 线格式（协议层，两端共用） ============

/// 线上传输的一帧。
///
/// gRPC 线格式为 `[flag:u8][length:u32 BE][payload]`：
/// - `flag = 0x00`：数据帧，payload 是 protobuf message —— **两端共用**
/// - `flag = 0x80`：trailer 帧，payload 是 `key: value\r\n` 文本 ——
///   **gRPC-Web 专属约定**（原生 gRPC 的 trailer 由 h2 的 trailer HEADERS 帧提供，
///   不在 body 里）；保留它是因为 gRPC-Web 传输要用
///
/// **帧格式知识属于协议层而非传输层**——传输层只负责「怎么把字节送出去」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrpcFrame<'a> {
    /// 数据帧：protobuf 载荷（两端共用）
    Data(&'a [u8]),
    /// trailer 帧：`key: value\r\n` 文本（gRPC-Web 专属）
    Trailer(&'a [u8]),
}

/// 从 `buffer[pos..]` 读一帧。
///
/// 返回 `None` 表示**帧不完整**（等更多字节再读），
/// 这样传输层的增量解析只需关心「怎么喂字节」，帧格式知识留在协议层。
pub fn read_frame(buffer: &[u8], pos: usize) -> Option<(GrpcFrame<'_>, usize)> {
    if buffer.len() - pos < 5 {
        return None;
    }
    let len = u32::from_be_bytes([
        buffer[pos + 1],
        buffer[pos + 2],
        buffer[pos + 3],
        buffer[pos + 4],
    ]) as usize;
    // 用 checked_add 防 32 位目标（armeabi-v7a）上的溢出
    let frame_end = pos.checked_add(5)?.checked_add(len)?;
    if buffer.len() < frame_end {
        // 帧不完整，等下一个 chunk
        return None;
    }
    let flag = buffer[pos];
    let payload = &buffer[pos + 5..frame_end];
    let frame = if (flag & 0x80) != 0 {
        GrpcFrame::Trailer(payload)
    } else {
        GrpcFrame::Data(payload)
    };
    Some((frame, frame_end))
}

/// trailer 帧解析出的 header 列表。
pub type GrpcTrailers = Vec<(String, String)>;

/// 解析 trailer 帧的 `key: value\r\n` 文本。
///
/// 只取 `grpc-status` / `grpc-message`——其余 header 对本项目无意义。
pub fn parse_trailer_headers(frame_body: &[u8]) -> GrpcTrailers {
    let Ok(text) = std::str::from_utf8(frame_body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.split("\r\n") {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            if key == "grpc-status" || key == "grpc-message" {
                out.push((key, v.trim().to_string()));
            }
        }
    }
    out
}

/// 一次性拆解完整的字节流（严格模式：遇到截断即报错）。
///
/// 用于「整块拿到 body 再解析」的场景。
pub fn parse_grpc_frames(buffer: &[u8]) -> ApiResult<GrpcFrames> {
    let mut frames = GrpcFrames::default();
    let mut pos = 0;
    while pos < buffer.len() {
        let Some((frame, next)) = read_frame(buffer, pos) else {
            // 错误变体与文案沿用搬迁前的 `parse_grpc_web_body`：
            // 剩余不足 5 字节是「帧头被截断」，否则是「帧体被截断」（len = 帧声明长度）。
            let remaining = buffer.len() - pos;
            let message = if remaining < 5 {
                format!("truncated frame at pos {}", pos)
            } else {
                let declared = u32::from_be_bytes([
                    buffer[pos + 1],
                    buffer[pos + 2],
                    buffer[pos + 3],
                    buffer[pos + 4],
                ]) as usize;
                format!("frame body truncated: pos={} len={}", pos, declared)
            };
            return Err(ApiError::Http(message));
        };
        match frame {
            GrpcFrame::Data(payload) => frames.messages.push(payload.to_vec()),
            GrpcFrame::Trailer(payload) => frames.trailers.extend(parse_trailer_headers(payload)),
        }
        pos = next;
    }
    Ok(frames)
}

/// 一次性拆解的帧集合。
#[derive(Debug, Default, Clone)]
pub struct GrpcFrames {
    /// 数据帧里的 protobuf 载荷（每个数据帧一条）
    pub messages: Vec<Vec<u8>>,
    /// trailer 帧解析出的 `grpc-status` / `grpc-message`
    pub trailers: GrpcTrailers,
}

impl GrpcFrames {
    /// trailer 里的 gRPC 状态码（没有则 `None`——**不等于 0**）。
    ///
    /// 「没有提供」与「状态为 0」必须区分：trailers-only 错误响应里
    /// body 是空的，状态只存在于 HTTP 响应头；若把「没读到」当成 0，
    /// 错误会被静默抹成成功。
    ///
    /// 同一 trailer 里出现多个 `grpc-status` 时取**最后一个**
    /// （与搬迁前的解析行为一致）。
    pub fn status(&self) -> Option<i32> {
        self.trailers
            .iter()
            .rfind(|(k, _)| k == "grpc-status")
            .and_then(|(_, v)| v.parse::<i32>().ok())
    }

    /// trailer 里的 gRPC 错误描述（没有则 `None`）。
    ///
    /// 同一 trailer 里出现多个 `grpc-message` 时取**最后一个**
    /// （与搬迁前的解析行为一致）。
    pub fn message(&self) -> Option<String> {
        self.trailers
            .iter()
            .rfind(|(k, _)| k == "grpc-message")
            .map(|(_, v)| v.clone())
    }
}

fn spawn_status_loop<S: GrpcStream + Send + 'static>(
    mut stream: S,
    tx: mpsc::Sender<Status>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok(Some(buf)) = GrpcStream::next(&mut stream).await {
            match super::proto::decode_status(&buf) {
                Ok(v) => {
                    if tx.send(v).await.is_err() {
                        break;
                    }
                }
                Err(e) => warn!("Status decode error: {}", e),
            }
        }
    })
}

fn spawn_groups_loop<S: GrpcStream + Send + 'static>(
    mut stream: S,
    tx: mpsc::Sender<Groups>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok(Some(buf)) = GrpcStream::next(&mut stream).await {
            match super::proto::decode_groups(&buf) {
                Ok(v) => {
                    if tx.send(v).await.is_err() {
                        break;
                    }
                }
                Err(e) => warn!("Groups decode error: {}", e),
            }
        }
    })
}

fn spawn_service_status_loop<S: GrpcStream + Send + 'static>(
    mut stream: S,
    tx: mpsc::Sender<super::types::ServiceStatusSnapshot>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok(Some(buf)) = GrpcStream::next(&mut stream).await {
            match super::proto::decode_service_status(&buf) {
                Ok(v) => {
                    if tx.send(v).await.is_err() {
                        break;
                    }
                }
                Err(e) => warn!("ServiceStatus decode error: {}", e),
            }
        }
    })
}

fn spawn_service_loop<S: GrpcStream + Send + 'static>(
    mut stream: S,
    tx: mpsc::Sender<Vec<super::types::Service>>,
    kind: ServiceStreamKind,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok(Some(buf)) = GrpcStream::next(&mut stream).await {
            match kind.decode(&buf) {
                Ok(services) => {
                    if tx.send(services).await.is_err() {
                        break;
                    }
                }
                Err(e) => warn!("Service({}) decode error: {}", kind.method(), e),
            }
        }
    })
}

fn spawn_log_loop<S: GrpcStream + Send + 'static>(
    mut stream: S,
    tx: mpsc::Sender<Log>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok(Some(buf)) = GrpcStream::next(&mut stream).await {
            match super::proto::decode_log(&buf) {
                Ok(v) => {
                    if tx.send(v).await.is_err() {
                        break;
                    }
                }
                Err(e) => warn!("Log decode error: {}", e),
            }
        }
    })
}

fn spawn_connections_loop<S: GrpcStream + Send + 'static>(
    mut stream: S,
    tx: mpsc::Sender<ConnectionEvents>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok(Some(buf)) = GrpcStream::next(&mut stream).await {
            match super::proto::decode_connection_events(&buf) {
                Ok(v) => {
                    if tx.send(v).await.is_err() {
                        break;
                    }
                }
                Err(e) => warn!("ConnectionEvents decode error: {}", e),
            }
        }
    })
}

// ============ Subscription ============

pub struct StatusSubscription {
    rx: mpsc::Receiver<Status>,
    _task: tokio::task::JoinHandle<std::result::Result<(), tokio::task::JoinError>>,
}

impl StatusSubscription {
    pub async fn next(&mut self) -> ApiResult<Option<Status>> {
        Ok(self.rx.recv().await)
    }
    pub async fn close(mut self) {
        self.rx.close();
        // abort 而非等待：后台 task 阻塞在 HTTP 流读取上，流不结束就会一直卡住。
        self._task.abort();
        let _ = (&mut self._task).await;
    }
}

pub struct ServiceStatusSubscription {
    rx: mpsc::Receiver<super::types::ServiceStatusSnapshot>,
    _task: tokio::task::JoinHandle<std::result::Result<(), tokio::task::JoinError>>,
}

/// 服务状态订阅流类型。
///
/// 上游没有 `GetServices` unary 方法，服务状态分散在四条 server-streaming 里，
/// 这里用枚举统一描述「方法名 + 解码器 + 服务类型」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStreamKind {
    Tailscale,
    Usbip,
    OpenConnect,
    OpenVpn,
}

impl ServiceStreamKind {
    /// 上游 gRPC 方法名（必须与 `daemon/started_service.proto` 完全一致）
    pub fn method(&self) -> &'static str {
        match self {
            ServiceStreamKind::Tailscale => "SubscribeTailscaleStatus",
            ServiceStreamKind::Usbip => "SubscribeUSBIPServerStatus",
            ServiceStreamKind::OpenConnect => "SubscribeOpenConnectStatus",
            ServiceStreamKind::OpenVpn => "SubscribeOpenVPNStatus",
        }
    }

    /// 前端展示用的服务类型
    pub fn service_type(&self) -> &'static str {
        match self {
            ServiceStreamKind::Tailscale => "tailscale",
            ServiceStreamKind::Usbip => "usbip",
            ServiceStreamKind::OpenConnect => "openconnect",
            ServiceStreamKind::OpenVpn => "openvpn",
        }
    }

    /// 解码一帧
    pub fn decode(
        &self,
        buf: &[u8],
    ) -> Result<Vec<super::types::Service>, super::proto::DecodeError> {
        match self {
            ServiceStreamKind::Usbip => super::proto::decode_usbip_servers(buf),
            other => super::proto::decode_service_endpoints(buf, other.service_type()),
        }
    }
}

/// 服务状态订阅句柄
pub struct ServiceSubscription {
    rx: mpsc::Receiver<Vec<super::types::Service>>,
    _task: tokio::task::JoinHandle<std::result::Result<(), tokio::task::JoinError>>,
}

impl ServiceSubscription {
    pub async fn next(&mut self) -> ApiResult<Option<Vec<super::types::Service>>> {
        Ok(self.rx.recv().await)
    }
    pub async fn close(mut self) {
        self.rx.close();
        // 同 ServiceStatusSubscription：abort 掉阻塞在流读取上的 task，
        // 否则停止信号到来时 close 会一直等下去。
        self._task.abort();
        let _ = (&mut self._task).await;
    }
}

impl ServiceStatusSubscription {
    pub async fn next(&mut self) -> ApiResult<Option<super::types::ServiceStatusSnapshot>> {
        Ok(self.rx.recv().await)
    }
    pub async fn close(mut self) {
        self.rx.close();
        // 直接 abort 而不是等 task 自然结束：后台 task 阻塞在 HTTP 流读取上，
        // 而 `SubscribeServiceStatus` 不保证推帧（可能永远不结束），
        // 等下去会把调用方一起卡死（实测表现为命令超时）。
        self._task.abort();
        let _ = (&mut self._task).await;
    }
}

pub struct GroupsSubscription {
    rx: mpsc::Receiver<Groups>,
    _task: tokio::task::JoinHandle<std::result::Result<(), tokio::task::JoinError>>,
}

impl GroupsSubscription {
    pub async fn next(&mut self) -> ApiResult<Option<Groups>> {
        Ok(self.rx.recv().await)
    }
    pub async fn close(mut self) {
        self.rx.close();
        // abort 而非等待：后台 task 阻塞在 HTTP 流读取上，流不结束就会一直卡住。
        self._task.abort();
        let _ = (&mut self._task).await;
    }
}

pub struct LogSubscription {
    rx: mpsc::Receiver<Log>,
    _task: tokio::task::JoinHandle<std::result::Result<(), tokio::task::JoinError>>,
}

impl LogSubscription {
    pub async fn next(&mut self) -> ApiResult<Option<Log>> {
        Ok(self.rx.recv().await)
    }
    pub async fn close(mut self) {
        self.rx.close();
        // abort 而非等待：后台 task 阻塞在 HTTP 流读取上，流不结束就会一直卡住。
        self._task.abort();
        let _ = (&mut self._task).await;
    }
}

pub struct ConnectionsSubscription {
    rx: mpsc::Receiver<ConnectionEvents>,
    _task: tokio::task::JoinHandle<std::result::Result<(), tokio::task::JoinError>>,
}

impl ConnectionsSubscription {
    pub async fn next(&mut self) -> ApiResult<Option<ConnectionEvents>> {
        Ok(self.rx.recv().await)
    }
    pub async fn close(mut self) {
        self.rx.close();
        // abort 而非等待：后台 task 阻塞在 HTTP 流读取上，流不结束就会一直卡住。
        self._task.abort();
        let _ = (&mut self._task).await;
    }
}

impl Drop for StatusSubscription {
    fn drop(&mut self) {
        self._task.abort();
    }
}
impl Drop for ServiceStatusSubscription {
    fn drop(&mut self) {
        self._task.abort();
    }
}
impl Drop for ServiceSubscription {
    fn drop(&mut self) {
        self._task.abort();
    }
}
impl Drop for GroupsSubscription {
    fn drop(&mut self) {
        self._task.abort();
    }
}
impl Drop for LogSubscription {
    fn drop(&mut self) {
        self._task.abort();
    }
}
impl Drop for ConnectionsSubscription {
    fn drop(&mut self) {
        self._task.abort();
    }
}

// ============ Request body 编码 ============

/// protobuf 字段 tag = (field_number << 3) | wire_type
/// wire_type 0=varint(int32/int64/uint32/uint64/sint32/sint64/bool/enum)
/// wire_type 1=64-bit(fixed64/sfixed64/double)
/// wire_type 2=length-delimited(string/bytes/embedded message/packed repeated)
/// wire_type 5=32-bit(fixed32/sfixed32/float)
///
/// ⚠️ 2026-09-01 重大 bug:之前此函数硬编码 wire_type=2,导致 int64 字段(interval/is_expand)
/// 发出去 tag = 0x0A(被解读为 length-delimited),sing-box 1.14 protobuf 解码失败,
/// 返回 grpc-status=13 "cannot parse invalid wire-format data"。修复后必须显式传 wire_type。
pub fn encode_field_tag(field_number: u32, wire_type: u8) -> Vec<u8> {
    encode_varint(((field_number << 3) | (wire_type as u32 & 0x07)) as u64)
}

pub fn encode_string(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 8);
    out.extend_from_slice(&encode_varint(s.len() as u64));
    out.extend_from_slice(s.as_bytes());
    out
}

pub fn encode_varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
    out
}

pub fn encode_varint_i64(v: i64) -> Vec<u8> {
    encode_varint(v as u64)
}

/// 构造 gRPC-Web 请求 body：`[flag:1=0][len:4 BE][protobuf]`
/// 把 protobuf message 编码成 **gRPC 线格式**的一帧：`[flag:u8=0][length:u32 BE][payload]`。
///
/// **协议层，两端共用**——gRPC-Web 把它放进 HTTP body，原生 gRPC（移动端）
/// 用的是同一套帧格式。任何传输实现都需要它，因此必须是 `pub`。
pub fn encode_request_frame(protobuf_body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + protobuf_body.len());
    out.push(0x00); // 1 = compressed flag; 0 means uncompressed
    let len = protobuf_body.len() as u32;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(protobuf_body);
    out
}

// 重新导出 DecodeError 别名
pub use super::proto::DecodeError as DecoderError;
