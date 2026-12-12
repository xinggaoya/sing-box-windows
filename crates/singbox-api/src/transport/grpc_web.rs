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

use std::time::Duration;

use reqwest::Client;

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
            "{}/daemon.StartedService/{}",
            self.config.base_url(),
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
            let resp = crate::client::parse_response_headers(resp).await?;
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
            let stream = crate::client::HttpStream::new(req).await?;
            Ok(Box::new(stream) as Box<dyn GrpcStream>)
        })
    }
}
