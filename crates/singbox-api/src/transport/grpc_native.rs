//! 原生 gRPC over Unix socket 传输（移动端：安卓 / iOS）。
//!
//! ## 为什么需要它
//!
//! 上游 sing-box 的 `daemon.StartedService` 是**同一个服务**，桌面端与移动端
//! 只是接入方式不同：
//!
//! | | 接入方式 | 实现 |
//! | --- | --- | --- |
//! | 桌面 | `127.0.0.1:<api_port>`，HTTP/1.1 + gRPC-Web | [`super::grpc_web`] |
//! | 移动 | 进程内 libbox 的 `command.sock`，**原生 gRPC / HTTP2** | 本模块 |
//!
//! 两者共用 [`crate::proto`] 的 protobuf 编解码、[`crate::client`] 的方法名与订阅循环，
//! 差别只在「怎么把字节送出去」。
//!
//! ## 为什么不用 tonic
//!
//! 本 crate 一贯**手写 protobuf**（刻意不引入 prost，零构建期依赖、零 .proto 编译）。
//! 引入 tonic 会打破这个决策并把 prost 拖进移动端构建。
//! 这里直接用 [`h2`] 做 HTTP/2 客户端，gRPC 帧复用协议层已有的
//! [`crate::client::read_frame`] / [`crate::client::encode_request_frame`]。
//!
//! ## 协议要点
//!
//! - 端点：`POST /daemon.StartedService/<Method>`（HTTP/2）
//! - 必填 header：`content-type: application/grpc`、`te: trailers`
//! - 请求 body：`[flag:u8=0][length:u32 BE][protobuf]`（与桌面端同一套线格式）
//! - 响应 body：连续多个同格式帧
//! - 状态：标准 gRPC 放在 **HTTP/2 trailing HEADERS** 的 `grpc-status` / `grpc-message`；
//!   为兼容部分实现，body 里的 `0x80` trailer 帧也会被解析
//!
//! ## 端点与平台
//!
//! [`Endpoint::Unix`] 是生产路径（安卓 / iOS 都是 Unix 平台）；[`Endpoint::Tcp`]
//! 供守护测试使用——Unix socket 在 Windows / macOS 上不存在，若测试也依赖它，
//! 这些用例在多数开发者机器上会被静默跳过，等于没有守护。
//! 同时它也是个别定制 ROM 不支持 Unix socket 时的退路。

use std::path::PathBuf;
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, Request};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::client::{ApiError, ApiResult};
use crate::transport::{BoxFuture, GrpcStream, GrpcTransport};

/// 内核命令服务的接入端点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// Unix socket 路径（libbox 的 `basePath/command.sock`）。
    Unix(PathBuf),
    /// TCP 地址（`127.0.0.1:<port>`）。
    Tcp(String),
}

impl Endpoint {
    /// 端点的可读描述（用于日志与诊断）。
    pub fn describe(&self) -> String {
        match self {
            Endpoint::Unix(path) => format!("unix:{}", path.display()),
            Endpoint::Tcp(addr) => format!("tcp:{}", addr),
        }
    }
}

/// 可承载 HTTP/2 连接的 IO 类型。
trait AsyncReadWrite: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncReadWrite for T {}

/// 原生 gRPC 传输。
///
/// 每次调用都新建一条连接：libbox 的 `CommandServer` 是短连接语义，
/// 复用连接反而容易与内核的重启 / 重载脱节。
pub struct GrpcNativeTransport {
    /// 接入端点（Unix socket 或 TCP）。
    target: Endpoint,
    /// 可选的鉴权 secret（对应 libbox 的 `x-command-secret`）。
    secret: Option<String>,
}

impl GrpcNativeTransport {
    /// 构造传输（Unix socket，生产路径）。
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self::with_endpoint(Endpoint::Unix(socket_path.into()))
    }

    /// 构造传输（指定端点）。
    pub fn with_endpoint(endpoint: Endpoint) -> Self {
        Self {
            target: endpoint,
            secret: None,
        }
    }

    /// 构造传输（TCP 端点，主要供测试与退路使用）。
    pub fn tcp(addr: impl Into<String>) -> Self {
        Self::with_endpoint(Endpoint::Tcp(addr.into()))
    }

    /// 设置鉴权 secret。
    pub fn with_secret(mut self, secret: impl Into<String>) -> Self {
        self.secret = Some(secret.into());
        self
    }

    /// 接入端点（便于日志与诊断）。
    pub fn endpoint(&self) -> &Endpoint {
        &self.target
    }

    /// 建立连接。
    async fn connect(&self) -> ApiResult<Box<dyn AsyncReadWrite>> {
        match &self.target {
            Endpoint::Unix(path) => {
                #[cfg(unix)]
                {
                    let stream = tokio::net::UnixStream::connect(path).await.map_err(|e| {
                        ApiError::Transport(format!(
                            "连接内核命令 socket 失败 ({}): {}",
                            path.display(),
                            e
                        ))
                    })?;
                    Ok(Box::new(stream))
                }
                #[cfg(not(unix))]
                {
                    Err(ApiError::Transport(format!(
                        "原生 gRPC 传输需要 Unix socket（当前平台不支持）：{}",
                        path.display()
                    )))
                }
            }
            Endpoint::Tcp(addr) => {
                let stream = TcpStream::connect(addr).await.map_err(|e| {
                    ApiError::Transport(format!("连接内核命令服务失败 ({}): {}", addr, e))
                })?;
                Ok(Box::new(stream))
            }
        }
    }

    /// 构造一次 RPC 请求。
    fn build_request(&self, method: &str) -> ApiResult<Request<()>> {
        let mut builder = Request::builder()
            .method("POST")
            .uri(format!("/{}/{}", crate::SERVICE_NAME, method))
            .header("content-type", "application/grpc")
            .header("te", "trailers")
            .header("user-agent", "singbox-api/grpc-native");
        if let Some(secret) = &self.secret {
            builder = builder.header("x-command-secret", secret);
        }
        builder
            .body(())
            .map_err(|e| ApiError::Transport(format!("构造 gRPC 请求失败: {}", e)))
    }

    /// 发送请求并返回响应体流。
    async fn send(&self, method: &str, body: Vec<u8>) -> ApiResult<h2::RecvStream> {
        let io = self.connect().await?;
        // h2 直接吃 tokio 的 AsyncRead/AsyncWrite，无需额外的 IO 适配层
        let (sender, connection) = h2::client::handshake(io)
            .await
            .map_err(|e| ApiError::Transport(format!("HTTP/2 握手失败: {}", e)))?;
        // 连接驱动：负责读写帧、窗口更新、流控
        tokio::spawn(async move {
            let _ = connection.await;
        });
        self.send_over(sender, method, body).await
    }

    /// 在**已建立的 HTTP/2 连接**上发送请求。
    ///
    /// 与传输介质（Unix socket / TCP）解耦：生产走 Unix socket，
    /// 测试走 TCP loopback——这样守护测试在 Windows 上也能跑。
    async fn send_over(
        &self,
        mut sender: h2::client::SendRequest<Bytes>,
        method: &str,
        body: Vec<u8>,
    ) -> ApiResult<h2::RecvStream> {
        let request = self.build_request(method)?;
        let (response_future, mut send_body) = sender
            .send_request(request, false)
            .map_err(|e| ApiError::Transport(format!("发送 gRPC 请求失败: {}", e)))?;
        // ⚠️ 必须先把请求体发出去再等响应头：
        // 服务端读完请求体（等 END_STREAM）才会回响应头，
        // 顺序反了就是死锁。
        // 请求体：单帧 gRPC 消息，随后关闭发送方向
        send_body
            .send_data(
                Bytes::from(crate::client::encode_request_frame(&body)),
                false,
            )
            .map_err(|e| ApiError::Transport(format!("发送 gRPC 请求体失败: {}", e)))?;
        send_body
            .send_data(Bytes::new(), true)
            .map_err(|e| ApiError::Transport(format!("结束 gRPC 请求体失败: {}", e)))?;

        // ⚠️ 必须先把请求体发出去再等响应头：
        // 服务端读完请求体（等 END_STREAM）才会回响应头，顺序反了就是死锁。
        let response = response_future
            .await
            .map_err(|e| ApiError::Transport(format!("等待 gRPC 响应失败: {}", e)))?;

        let status = response.status();
        if !status.is_success() {
            return Err(ApiError::Transport(format!(
                "内核命令服务返回 HTTP {}",
                status.as_u16()
            )));
        }
        Ok(response.into_body())
    }

    /// 从 HTTP/2 trailing HEADERS 里取 gRPC 状态。
    /// 发起一次 unary 调用并读完整个响应体。
    ///
    /// 独立成函数是为了让 `?` 运算符有明确的返回类型可推。
    async fn unary_call(&self, method: &str, body: Vec<u8>) -> ApiResult<Vec<u8>> {
        let mut stream = self.send(method, body).await?;
        Self::read_unary_body(&mut stream).await
    }

    /// 读完整个 unary 响应体，解析 gRPC 帧并校验状态码。
    ///
    /// 单独成函数是为了让返回类型明确（async block 里的 `?` 需要知道
    /// 结果类型，否则类型推断会失败）。
    async fn read_unary_body(stream: &mut h2::RecvStream) -> ApiResult<Vec<u8>> {
        let mut buffer: Vec<u8> = Vec::new();
        let mut out: Vec<u8> = Vec::new();
        while let Some(chunk) = stream.data().await {
            let chunk = chunk.map_err(|e| ApiError::Transport(format!("读取响应失败: {}", e)))?;
            buffer.extend_from_slice(&chunk);
            // 逐帧拆解：data 帧拼进 out，trailer 帧记状态
            let mut pos = 0usize;
            while let Some((frame, next)) = crate::client::read_frame(&buffer, pos) {
                match frame {
                    crate::client::GrpcFrame::Data(payload) => out.extend_from_slice(payload),
                    crate::client::GrpcFrame::Trailer(payload) => {
                        if let Some((status, message)) = Self::status_from_frame_trailer(payload) {
                            if status != 0 {
                                return Err(ApiError::Grpc { status, message });
                            }
                        }
                    }
                }
                pos = next;
            }
            buffer.drain(..pos);
        }

        // 标准 gRPC 的状态在 HTTP/2 trailing HEADERS 里
        let trailers = stream
            .trailers()
            .await
            .map_err(|e| ApiError::Transport(format!("读取 trailer 失败: {}", e)))?;
        if let Some(trailers) = trailers {
            let (status, message) = Self::status_from_trailers(&trailers);
            if status != 0 {
                return Err(ApiError::Grpc { status, message });
            }
        }

        Ok(out)
    }

    fn status_from_trailers(trailers: &HeaderMap) -> (i32, String) {
        let status = trailers
            .get("grpc-status")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(0);
        let message = trailers
            .get("grpc-message")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        (status, message)
    }

    /// 从 body 内的 `0x80` trailer 帧里取 gRPC 状态。
    ///
    /// 标准 gRPC 把状态放在 HTTP/2 trailer 里，但部分实现会把它写进 body
    /// 的 trailer 帧——两种都要认。
    fn status_from_frame_trailer(payload: &[u8]) -> Option<(i32, String)> {
        let trailers = crate::client::parse_trailer_headers(payload);
        let mut status = None;
        let mut message = None;
        for (key, value) in trailers {
            match key.as_str() {
                "grpc-status" => status = value.parse::<i32>().ok(),
                "grpc-message" => message = Some(value),
                _ => {}
            }
        }
        status.map(|status| (status, message.unwrap_or_default()))
    }
}

impl GrpcTransport for GrpcNativeTransport {
    fn unary(
        &self,
        method: &str,
        body: Vec<u8>,
        timeout: Option<Duration>,
    ) -> BoxFuture<'_, ApiResult<Vec<u8>>> {
        // method 转为 owned，避免 async block 的生命周期与入参借用纠缠
        let method = method.to_string();
        Box::pin(async move {
            // 超时必须覆盖**整个**请求（含 body 下载），不只是「拿到响应头」。
            //
            // 只给 `send` 加超时是不够的：内核发了响应头却迟迟不发 body（或 body
            // 半截停住）时，调用方会永久挂起——事件中继任务与状态轮询一起卡死。
            // 桌面端的 gRPC-Web 传输用 `reqwest` 的 `RequestBuilder::timeout`，
            // 覆盖的是整个请求；这里必须等价。
            match timeout {
                Some(t) => {
                    let call = self.unary_call(&method, body);
                    tokio::time::timeout(t, call)
                        .await
                        .map_err(|_| ApiError::Transport(format!("{} 调用超时", method)))?
                }
                None => self.unary_call(&method, body).await,
            }
        })
    }

    fn open_stream(
        &self,
        method: &str,
        body: Vec<u8>,
    ) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>> {
        let method = method.to_string();
        Box::pin(async move {
            let mut stream = self.send(&method, body).await?;
            let (tx, rx) = mpsc::channel::<ApiResult<Vec<u8>>>(64);

            let task = tokio::spawn(async move {
                let mut buffer: Vec<u8> = Vec::new();
                loop {
                    let chunk = match stream.data().await {
                        Some(Ok(chunk)) => chunk,
                        Some(Err(e)) => {
                            let _ = tx
                                .send(Err(ApiError::Transport(format!("读取流失败: {}", e))))
                                .await;
                            return;
                        }
                        None => break,
                    };
                    buffer.extend_from_slice(&chunk);
                    let mut pos = 0usize;
                    while let Some((frame, next)) = crate::client::read_frame(&buffer, pos) {
                        match frame {
                            crate::client::GrpcFrame::Data(payload) => {
                                if tx.send(Ok(payload.to_vec())).await.is_err() {
                                    return;
                                }
                            }
                            crate::client::GrpcFrame::Trailer(payload) => {
                                if let Some((status, message)) =
                                    GrpcNativeTransport::status_from_frame_trailer(payload)
                                {
                                    if status != 0 {
                                        let _ =
                                            tx.send(Err(ApiError::Grpc { status, message })).await;
                                        return;
                                    }
                                }
                            }
                        }
                        pos = next;
                    }
                    buffer.drain(..pos);
                }

                // 流结束：HTTP/2 trailer 里的非 0 状态表示「流以错误结束」
                match stream.trailers().await {
                    Ok(Some(trailers)) => {
                        let (status, message) =
                            GrpcNativeTransport::status_from_trailers(&trailers);
                        if status != 0 {
                            let _ = tx.send(Err(ApiError::Grpc { status, message })).await;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let _ = tx
                            .send(Err(ApiError::Transport(format!(
                                "读取 trailer 失败: {}",
                                e
                            ))))
                            .await;
                    }
                }
            });

            Ok(Box::new(NativeStream { rx, _task: task }) as Box<dyn GrpcStream>)
        })
    }
}

/// 原生 gRPC 的服务端流。
pub struct NativeStream {
    rx: mpsc::Receiver<ApiResult<Vec<u8>>>,
    _task: tokio::task::JoinHandle<()>,
}

impl GrpcStream for NativeStream {
    fn next(&mut self) -> BoxFuture<'_, ApiResult<Option<Vec<u8>>>> {
        // recv() 返回 Option<Result<..>>，transpose 后正好是 Result<Option<..>>
        Box::pin(async move { self.rx.recv().await.transpose() })
    }
}

#[cfg(all(test, feature = "grpc-native"))]
#[path = "grpc_native.tests.rs"]
mod grpc_native_tests;
