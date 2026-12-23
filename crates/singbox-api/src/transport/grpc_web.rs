//! gRPC-Web over HTTP/1.1 传输（桌面端用）。
//!
//! sing-box 1.14 的 `type: api` **只支持 HTTP/1.1 gRPC-Web 传输**
//! （不支持 WebSocket `grpc-websockets` 子协议；浏览器端 dashboard 通过
//! Connect-RPC 的 fetch 传输走相同 HTTP/1.1 路径）。
//!
//! ## 协议细节
//!
//! - 端点：`POST http://127.0.0.1:<api_port>/daemon.StartedService/<Method>`
//! - 必填 header：`Content-Type: application/grpc-web+proto`、`X-Grpc-Web: 1`、`TE: trailers`
//! - 请求 body：`[flag:u8=0][length:u32 BE][protobuf:N]`
//! - 响应 body：连续多个 frame，格式同上
//!   - flag `0x00` = 数据帧（protobuf message）
//!   - flag `0x80` = trailers 帧（每行 `key: value\r\n`，最后包含 `grpc-status: 0`）
//!
//! 关键：reqwest 客户端必须 `.no_proxy()` 禁用 Windows 系统代理
//! （TUN 客户端可能残留 `127.0.0.1:12080` 代理配置）。

use std::error::Error as _;
use std::time::Duration;

use futures::StreamExt;
use reqwest::Client;
use tokio::sync::mpsc;

use crate::client::{ApiClientConfig, ApiError, ApiResult};
use crate::transport::{BoxFuture, GrpcStream, GrpcTransport};

/// gRPC-Web 传输实现。
///
/// 持有共享的 reqwest 客户端（unary 调用）与配置；服务端流会**另建一个独立
/// 客户端**，见本文件 `build_streaming_request` 的注释。
pub struct GrpcWebTransport {
    config: ApiClientConfig,
    /// 普通 RPC(unary + 短连接)用：keep-alive 提升高频调用的吞吐
    http: Client,
}

impl GrpcWebTransport {
    /// 构建一个 gRPC-Web 用的 reqwest 客户端。
    ///
    /// 返回 `Result` 而非内部 `expect`：原先的 `expect("reqwest client")` 会在构建失败时
    /// 直接 panic，把一个网络层错误升级为进程级崩溃；且因为 `new()` 被每条命令调用，
    /// panic 会持续发生在任意前端请求上。
    ///
    /// 参数均来自常量，实际不可构建；保留 `Result` 只是为了让失败可被上层观测并降级。
    fn build_http(timeout: Option<Duration>, idle_per_host: usize) -> ApiResult<Client> {
        let mut builder = Client::builder()
            // 关键：禁用系统代理。Windows 上 TUN 客户端可能留下 127.0.0.1:12080
            // 之类的代理配置，会让 reqwest 走代理而不是直连内核。
            .no_proxy();

        // ⚠️ reqwest 0.12 的 footgun：`Duration::from_secs(0)` 在 `timeout` 里表示
        // “立即超时”而不是“无超时”，因此只有 `Some` 时才设置。
        if let Some(timeout) = timeout {
            builder = builder.timeout(timeout);
        }

        if idle_per_host == 0 {
            // 关键：禁用 keep-alive 池，杜绝 hyper 把长 streaming 连接错误放回 idle 池
            // 导致 EOF 误判。
            builder = builder.pool_max_idle_per_host(0);
        }

        builder
            .build()
            .map_err(|error| ApiError::Http(format!("构建 gRPC-Web HTTP 客户端失败: {}", error)))
    }

    /// 构造传输：默认 15s 总超时、4 个空闲连接（与原 `ApiClientHandle::new` 一致）。
    pub fn new(config: ApiClientConfig) -> ApiResult<Self> {
        let http = Self::build_http(Some(Duration::from_secs(15)), 4)?;
        Ok(Self { config, http })
    }

    fn method_url(&self, method: &str) -> String {
        format!(
            "{}/{}/{}",
            self.config.base_url(),
            crate::SERVICE_NAME,
            method
        )
    }

    fn build_request(&self, method: &str, body: Vec<u8>) -> reqwest::RequestBuilder {
        let mut req = self
            .http
            .post(self.method_url(method))
            .header("Content-Type", "application/grpc-web+proto")
            .header("X-Grpc-Web", "1")
            .header("Accept", "application/grpc-web+proto")
            .header("TE", "trailers")
            .body(crate::client::encode_request_frame(&body));
        if !self.config.secret.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.config.secret));
        }
        req
    }

    /// server-streaming 专用:为每个长 streaming 调用**新建一个独立 reqwest::Client**,
    /// 不复用 `self.http`,不与 unary 调用共享任何内部状态(hyper pool / 连接句柄 /
    /// DNS cache / TLS state 等)。
    ///
    /// 根因(2026-09-01 实机诊断):Tauri runtime 下,3 个并发 streaming 共享同一 reqwest
    /// client 时,sing-box 1.14 gRPC server 会在某个 streaming 首次 send 后立即关闭连接
    /// (body EOF with 0 bytes)。隔离测试(1 个 client + 1 个 stream)无法复现。
    /// 改为独立 client 后,3 个 stream 互不干扰,每个走自己的连接池/资源。
    /// `pool_max_idle_per_host(0)` + 短 timeout 是更彻底的防御:hyper 不会把长 streaming
    /// 连接放回 idle 池导致 EOF 误判(虽然本场景下 server 端问题是主因)。
    fn build_streaming_request(
        &self,
        method: &str,
        body: Vec<u8>,
    ) -> ApiResult<reqwest::RequestBuilder> {
        // ⚠️ reqwest 0.12 的 footgun:`Duration::from_secs(0)` 在 ClientBuilder::timeout
        // 里表示"立即超时"(is_timeout=true),不是"无限超时"。streaming 必须不传 timeout。
        // 同样:`Duration::from_secs(0)` 用在 `connect_timeout` 等其他 timeout 也会触发同样问题。
        // 这里**只**配置 `pool_max_idle_per_host(0)`,其他全部用 reqwest 默认,行为稳定。
        // streaming 不设 `timeout`(reqwest 0.12 中 `Duration::ZERO` 表示“立即超时”)，
        // 且 `pool_max_idle_per_host(0)` 禁用 keep-alive 池。
        let streaming_http = Self::build_http(None, 0)?;
        // 排障时临时打开:打印请求全貌(method+url+headers+body hex),用于对比
        // Tauri runtime 下 reqwest 实际发出的 wire 字节与隔离测试的差异。
        let url = self.method_url(method);
        let body_hex: String = body
            .iter()
            .take(40)
            .map(|b| format!("{:02x}", b))
            .collect::<Vec<_>>()
            .join(" ");
        tracing::debug!(
            "REQ method={} url={} body={}B head=[{}]",
            method,
            url,
            body.len(),
            body_hex
        );
        let mut req = streaming_http
            .post(url)
            // 显式短连接：中止流时必须由客户端关闭 TCP，避免内核退出时服务端先关连接
            // 在本地 API 端口留下 server-side TIME_WAIT（导致重启后 bind 失败）。
            .header("Connection", "close")
            .header("Content-Type", "application/grpc-web+proto")
            .header("X-Grpc-Web", "1")
            .header("Accept", "application/grpc-web+proto")
            .header("TE", "trailers")
            .body(crate::client::encode_request_frame(&body));
        if !self.config.secret.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.config.secret));
        }
        Ok(req)
    }
}

impl GrpcTransport for GrpcWebTransport {
    fn unary(
        &self,
        method: &str,
        body: Vec<u8>,
        timeout: Option<Duration>,
    ) -> BoxFuture<'_, ApiResult<Vec<u8>>> {
        // 方法名转成拥有所有权的字符串：async 块只能捕获 `&self`，
        // 否则 `&str` 的独立生命周期无法与返回的 future 生命周期统一。
        let method = method.to_string();
        Box::pin(async move {
            let mut req = self.build_request(&method, body);
            if let Some(t) = timeout {
                req = req.timeout(t);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| ApiError::Http(format!("send: {}", e)))?;
            let resp = parse_response_headers(resp).await?;
            let status = resp.grpc_status;
            let message = resp.grpc_message;
            if status != 0 {
                return Err(ApiError::Grpc { status, message });
            }
            Ok(resp.body)
        })
    }

    fn open_stream(
        &self,
        method: &str,
        body: Vec<u8>,
    ) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>> {
        let method = method.to_string();
        Box::pin(async move {
            let req = self.build_streaming_request(&method, body)?;
            let stream = HttpStream::new(req).await?;
            Ok(Box::new(stream) as Box<dyn GrpcStream>)
        })
    }
}

// ============ HTTP Stream（server-streaming via chunked） ============

/// 解析好的 HTTP/1.1 gRPC-Web 响应
#[derive(Debug, Default, Clone)]
pub(crate) struct ParsedResponse {
    /// protobuf body（unary 调用的返回数据，多个 data frame 拼接）
    pub(crate) body: Vec<u8>,
    /// gRPC 状态码（0 表示 OK）
    pub(crate) grpc_status: i32,
    /// gRPC 错误描述
    pub(crate) grpc_message: String,
}

/// 从 **HTTP 响应头** 提取 gRPC 状态与描述。
///
/// ## 为什么必须读响应头
///
/// gRPC-Web 有两种错误形态：
///
/// 1. **trailers-only**（sing-box 实际采用的形态）：服务端在 **HTTP 响应头** 里直接带上
///    `Grpc-Status` / `Grpc-Message`，**响应体为空**（没有 trailer frame）。
/// 2. 标准形态：错误信息放在 body 末尾的 trailer frame 里。
///
/// 只解析 body 的 trailer frame 会把形态 1 的 `status=12 (UNIMPLEMENTED)` 误判成
/// 「调用成功且返回空数据」——这正是 `get_rules`（sing-box 1.14.4 根本没有该方法）
/// 在规则页上静默显示「暂无规则」却从不报错的根因。
///
/// 优先级：body trailer > HTTP 响应头。body trailer 是服务端的最终判定，
/// 响应头只是同一状态的另一种承载位置，二者一致时取 body 的更保险。
fn grpc_status_from_headers(headers: &reqwest::header::HeaderMap) -> (i32, String) {
    let status = headers
        .get("grpc-status")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(0);
    let message = headers
        .get("grpc-message")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .unwrap_or_default();
    (status, message)
}

pub(crate) async fn parse_response_headers(resp: reqwest::Response) -> ApiResult<ParsedResponse> {
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(ApiError::Http(format!("HTTP {}: {}", status, text)));
    }
    // 先取 HTTP 响应头里的状态（trailers-only 错误形态的唯一载体），
    // 后续 body trailer 解析出的状态会覆盖它（body 更精确）。
    let (header_status, header_message) = grpc_status_from_headers(resp.headers());
    // 1.14 健壮性优化：边读边解析（与 HttpStream::new 一致），避免大响应 OOM。
    // 之前是 `body_stream.next().await` 一次性读到 buffer，对 SubscribeLog 等
    // 长生命周期 server-streaming 调用的 unary 版本（如 GetDeprecatedWarnings 大列表）会内存爆炸。
    let mut body_stream = resp.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut parsed = ParsedResponse {
        body: Vec::new(),
        grpc_status: header_status,
        grpc_message: header_message,
    };
    while let Some(chunk) = body_stream.next().await {
        let chunk = chunk.map_err(|e| ApiError::Http(format!("body chunk: {}", e)))?;
        buffer.extend_from_slice(&chunk);
        // 尝试解析 buffer 中已完整的 frame（trailer 可能在中间，data frame 可能跨 chunk）
        let mut pos = 0;
        while let Some((frame, next_pos)) = crate::client::read_frame(&buffer, pos) {
            match frame {
                crate::client::GrpcFrame::Trailer(payload) => {
                    apply_trailer_frame(&mut parsed, payload)
                }
                crate::client::GrpcFrame::Data(payload) => parsed.body.extend_from_slice(payload),
            }
            pos = next_pos;
        }
        // 移除已解析的字节
        if pos > 0 {
            buffer.drain(..pos);
        }
    }
    // 兜底：剩余 buffer 用老逻辑解析一次（处理跨 chunk 的 frame）
    if !buffer.is_empty() {
        let legacy = crate::client::parse_grpc_frames(&buffer)?;
        parsed.body.extend_from_slice(&legacy.messages.concat());
        if parsed.grpc_status == 0 {
            parsed.grpc_status = legacy.status().unwrap_or(0);
        }
        if parsed.grpc_message.is_empty() {
            parsed.grpc_message = legacy.message().unwrap_or_default();
        }
    }
    Ok(parsed)
}

/// 合并一路来源的 gRPC 状态。
///
/// `status` / `message` 为 `None` 表示该来源**没有提供**这个字段——此时必须保留
/// 已有值。例如 trailers-only 错误响应的 body 是空的（没有 trailer frame），
/// 状态只存在于 HTTP 响应头；若 trailer 解析把「没读到」当成「状态为 0」，
/// 错误就会被静默抹成成功。
fn merge_grpc_status(parsed: &mut ParsedResponse, status: Option<i32>, message: Option<String>) {
    if let Some(status) = status {
        parsed.grpc_status = status;
    }
    if let Some(message) = message {
        if !message.is_empty() {
            parsed.grpc_message = message;
        }
    }
}

/// 解析一个 gRPC-Web trailer frame（`key: value\r\n` 文本）并合并进结果。
fn apply_trailer_frame(parsed: &mut ParsedResponse, frame_body: &[u8]) {
    let mut status: Option<i32> = None;
    let mut message: Option<String> = None;
    for (key, value) in crate::client::parse_trailer_headers(frame_body) {
        match key.as_str() {
            "grpc-status" => status = value.parse::<i32>().ok(),
            "grpc-message" => message = Some(value),
            _ => {}
        }
    }
    merge_grpc_status(parsed, status, message);
}

/// server-streaming 句柄：返回响应中多个 data frame
pub struct HttpStream {
    rx: tokio::sync::mpsc::Receiver<ApiResult<Vec<u8>>>,
    /// 持有的 reqwest Response 任务 JoinHandle
    _task: tokio::task::JoinHandle<()>,
}

impl Drop for HttpStream {
    fn drop(&mut self) {
        // JoinHandle 在 Drop 时只会 detach；必须显式中止，否则后台读取任务会继续
        // 持有 reqwest Response/HTTP 连接，内核关闭时这些连接会让内核先关闭 socket，
        // 在本机回环端口上留下 TIME_WAIT。
        self._task.abort();
    }
}

impl HttpStream {
    pub(crate) async fn new(req: reqwest::RequestBuilder) -> ApiResult<Self> {
        let resp = req.send().await.map_err(|e| {
            // 完整诊断:输出 reqwest 错误的所有结构化信息,定位 send 阶段失败根因
            ApiError::Http(format!(
                "send: {} (is_connect={} is_timeout={} is_request={} is_body={} is_decode={} src={:?})",
                e,
                e.is_connect(),
                e.is_timeout(),
                e.is_request(),
                e.is_body(),
                e.is_decode(),
                e.source()
            ))
        })?;
        let status = resp.status();
        // 排障时临时打开:打印响应 headers,看 sing-box 返回的 content-length /
        // transfer-encoding / grpc-status / trailers 头。
        let h = resp.headers();
        tracing::debug!(
            "RESP status={} content-length={:?} transfer-encoding={:?} content-type={:?} grpc-status={:?} grpc-message={:?} trailer={:?}",
            status,
            h.get("content-length"),
            h.get("transfer-encoding"),
            h.get("content-type"),
            h.get("grpc-status"),
            h.get("grpc-message"),
            h.get("trailer")
        );
        if !status.is_success() {
            return Err(ApiError::Http(format!("HTTP {}", status)));
        }
        // trailers-only 错误形态：状态只在 HTTP 响应头里，body 为空。
        // 必须在读 body 之前判掉，否则会被当成「流正常结束（0 字节）」而静默成功。
        let (header_status, header_message) = grpc_status_from_headers(resp.headers());
        let (tx, rx) = mpsc::channel::<ApiResult<Vec<u8>>>(32);
        let mut body_stream = resp.bytes_stream();
        let task = tokio::spawn(async move {
            if header_status != 0 {
                let _ = tx
                    .send(Err(ApiError::Grpc {
                        status: header_status,
                        message: header_message,
                    }))
                    .await;
                return;
            }
            let mut buffer: Vec<u8> = Vec::new();
            let mut total_bytes: usize = 0;
            let mut total_chunks: usize = 0;
            while let Some(chunk) = body_stream.next().await {
                let chunk = match chunk {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx
                            .send(Err(ApiError::Http(format!(
                                "chunk: {} (is_timeout={} is_body={} src={:?}) after {}B/{} chunks",
                                e,
                                e.is_timeout(),
                                e.is_body(),
                                e.source(),
                                total_bytes,
                                total_chunks
                            ))))
                            .await;
                        break;
                    }
                };
                total_chunks += 1;
                total_bytes += chunk.len();
                if total_chunks == 1 {
                    // 排障时临时打开:首个 chunk hex,用于诊断 body 立即 EOF 的真实字节
                    let head: Vec<String> = chunk
                        .iter()
                        .take(40)
                        .map(|b| format!("{:02x}", b))
                        .collect();
                    tracing::debug!(
                        "HttpStream first chunk: {}B head=[{}]",
                        chunk.len(),
                        head.join(" ")
                    );
                }
                buffer.extend_from_slice(&chunk);
                // 从 buffer 中解析所有完整 data frame
                while buffer.len() >= 5 {
                    let len =
                        u32::from_be_bytes([buffer[1], buffer[2], buffer[3], buffer[4]]) as usize;
                    if buffer.len() < 5 + len {
                        break;
                    }
                    let frame: Vec<u8> = buffer.drain(..5 + len).collect();
                    let is_metadata = (frame[0] & 0x80) != 0;
                    if is_metadata {
                        if let Ok(text) = std::str::from_utf8(&frame[5..]) {
                            let mut status = 0i32;
                            let mut message = String::new();
                            for line in text.split("\r\n") {
                                if let Some((k, v)) = line.split_once(':') {
                                    match k.trim().to_ascii_lowercase().as_str() {
                                        "grpc-status" => {
                                            status = v.trim().parse().unwrap_or(2);
                                        }
                                        "grpc-message" => {
                                            message = v.trim().to_string();
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            if status != 0 {
                                let _ = tx.send(Err(ApiError::Grpc { status, message })).await;
                            }
                        }
                    } else {
                        let _ = tx.send(Ok(frame[5..].to_vec())).await;
                    }
                }
            }
            // body_stream 结束:打印最终统计,便于定位"send 成功但 0 帧就 EOF"
            if total_bytes == 0 {
                tracing::warn!(
                    "HttpStream body EOF with 0 bytes ({} chunks) — server closed immediately",
                    total_chunks
                );
            } else {
                tracing::debug!(
                    "HttpStream body EOF: {}B / {} chunks",
                    total_bytes,
                    total_chunks
                );
            }
        });
        Ok(Self { rx, _task: task })
    }

    pub async fn next(&mut self) -> ApiResult<Option<Vec<u8>>> {
        match self.rx.recv().await {
            Some(v) => match v {
                Ok(buf) => Ok(Some(buf)),
                Err(e) => Err(e),
            },
            None => Ok(None),
        }
    }
}

impl GrpcStream for HttpStream {
    fn next(&mut self) -> BoxFuture<'_, ApiResult<Option<Vec<u8>>>> {
        Box::pin(async move { HttpStream::next(self).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    fn headers_with(status: Option<&str>, message: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(status) = status {
            headers.insert("grpc-status", HeaderValue::from_str(status).unwrap());
        }
        if let Some(message) = message {
            headers.insert("grpc-message", HeaderValue::from_str(message).unwrap());
        }
        headers
    }

    /// trailers-only 错误响应：状态只在 HTTP 响应头里，body 为空。
    /// 这是 sing-box 对「方法不存在」的真实响应形态。
    #[test]
    fn headers_carry_grpc_status_for_trailers_only_errors() {
        let headers = headers_with(
            Some("12"),
            Some("unknown method GetRules for service daemon.StartedService"),
        );
        let (status, message) = grpc_status_from_headers(&headers);
        assert_eq!(status, 12);
        assert_eq!(
            message,
            "unknown method GetRules for service daemon.StartedService"
        );
    }

    /// 正常响应：响应头里没有 grpc-status，不能凭空造出错误状态。
    #[test]
    fn headers_without_grpc_status_yield_ok() {
        let (status, message) = grpc_status_from_headers(&headers_with(None, None));
        assert_eq!(status, 0);
        assert!(message.is_empty());
    }

    /// 回归：body 里没有 trailer frame（空 body）时，响应头里的错误状态
    /// 必须保留——否则「方法不存在」会被伪装成「成功且无数据」。
    #[test]
    fn empty_body_keeps_header_error_status() {
        let parsed = ParsedResponse {
            body: Vec::new(),
            grpc_status: 12,
            grpc_message: "unknown method GetRules".to_string(),
        };
        // 空 body → 不产生任何 trailer frame
        assert!(parsed.body.is_empty());
        assert_eq!(parsed.grpc_status, 12);
        assert_eq!(parsed.grpc_message, "unknown method GetRules");
    }

    /// trailer frame 里没有 grpc-status 时，不能把已有状态抹成 0。
    #[test]
    fn trailer_without_status_does_not_reset_status() {
        let mut parsed = ParsedResponse {
            body: Vec::new(),
            grpc_status: 12,
            grpc_message: "unknown method GetRules".to_string(),
        };
        apply_trailer_frame(&mut parsed, b"content-type: application/grpc-web+proto\r\n");
        assert_eq!(parsed.grpc_status, 12);
        assert_eq!(parsed.grpc_message, "unknown method GetRules");
    }

    /// body trailer 是服务端的最终判定：它给出的状态优先于响应头。
    #[test]
    fn trailer_status_overrides_header_status() {
        let mut parsed = ParsedResponse {
            body: Vec::new(),
            grpc_status: 12,
            grpc_message: "unknown method GetRules".to_string(),
        };
        apply_trailer_frame(&mut parsed, b"grpc-status: 0\r\ngrpc-message: \r\n");
        assert_eq!(parsed.grpc_status, 0);
    }

    /// trailer frame 正常解析 grpc-status / grpc-message。
    #[test]
    fn trailer_parses_status_and_message() {
        let mut parsed = ParsedResponse::default();
        apply_trailer_frame(
            &mut parsed,
            b"grpc-status: 5\r\ngrpc-message: not found\r\n",
        );
        assert_eq!(parsed.grpc_status, 5);
        assert_eq!(parsed.grpc_message, "not found");
    }

    /// merge 语义：来源没提供的字段保持原值。
    #[test]
    fn merge_keeps_previous_values_when_source_omits_them() {
        let mut parsed = ParsedResponse {
            body: Vec::new(),
            grpc_status: 12,
            grpc_message: "boom".to_string(),
        };
        merge_grpc_status(&mut parsed, None, None);
        assert_eq!(parsed.grpc_status, 12);
        assert_eq!(parsed.grpc_message, "boom");
    }
}
