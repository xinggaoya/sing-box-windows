//! 传输层抽象的守护测试。
//!
//! **为什么必须有这些用例**：传输抽象一旦只是「形参没人验证」，就会出现两类静默故障——
//! 1. 协议层某处绕过 `transport` 直接走 reqwest（桌面能用，移动端炸）；
//! 2. 移动端注入自己的传输后，某条链路忘了走 `transport`（永远拿不到数据）。
//!
//! 用内存假传输驱动 `ApiClientHandle`，把这两类故障变成**红灯**。

use std::sync::Arc;
use std::time::Duration;

use crate::client::{ApiClientConfig, ApiClientHandle, ApiError, ApiResult};
use crate::transport::{BoxFuture, GrpcStream, GrpcTransport};

/// 内存假传输：记录调用、返回预置结果。
struct FakeTransport {
    /// unary 预置响应
    unary_response: Vec<u8>,
    /// 流式预置响应（按顺序吐出）
    stream_frames: Vec<Vec<u8>>,
    /// 记录收到的方法名
    unary_calls: std::sync::Mutex<Vec<String>>,
    /// 记录收到的流式方法名
    stream_calls: std::sync::Mutex<Vec<String>>,
}

impl FakeTransport {
    fn new(unary_response: Vec<u8>, stream_frames: Vec<Vec<u8>>) -> Arc<Self> {
        Arc::new(Self {
            unary_response,
            stream_frames,
            unary_calls: std::sync::Mutex::new(Vec::new()),
            stream_calls: std::sync::Mutex::new(Vec::new()),
        })
    }
}

/// 内存假流：按顺序吐帧，吐完返回 `Ok(None)`。
struct FakeStream {
    frames: std::vec::IntoIter<Vec<u8>>,
}

impl GrpcStream for FakeStream {
    fn next(&mut self) -> BoxFuture<'_, ApiResult<Option<Vec<u8>>>> {
        Box::pin(async move { Ok(self.frames.next()) })
    }
}

impl GrpcTransport for FakeTransport {
    fn unary(
        &self,
        method: &str,
        _body: Vec<u8>,
        _timeout: Option<Duration>,
    ) -> BoxFuture<'_, ApiResult<Vec<u8>>> {
        // 方法名转成拥有所有权的字符串：async 块只能捕获 `&self`，
        // `&str` 的独立生命周期无法与返回的 future 生命周期统一。
        let method = method.to_string();
        Box::pin(async move {
            self.unary_calls
                .lock()
                .expect("unary_calls 锁中毒")
                .push(method);
            Ok(self.unary_response.clone())
        })
    }

    fn open_stream(
        &self,
        method: &str,
        _body: Vec<u8>,
    ) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>> {
        let method = method.to_string();
        Box::pin(async move {
            self.stream_calls
                .lock()
                .expect("stream_calls 锁中毒")
                .push(method);
            Ok(Box::new(FakeStream {
                frames: self.stream_frames.clone().into_iter(),
            }) as Box<dyn GrpcStream>)
        })
    }
}

/// 构造一条 `Status` 的 protobuf 载荷（字段 1 = memory，varint）。
fn encode_status_payload(memory: u64) -> Vec<u8> {
    let mut out = crate::client::encode_field_tag(1, 0);
    out.extend_from_slice(&crate::client::encode_varint(memory));
    out
}

/// unary 调用必须走注入的传输，不能绕过它自己发 HTTP。
#[tokio::test]
async fn handle_is_transport_agnostic_for_unary() {
    let transport = FakeTransport::new(vec![0x08, 0x2a], Vec::new());
    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        transport.clone() as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");

    let response = handle
        .unary("GetVersion", &[])
        .await
        .expect("unary 调用失败");

    assert_eq!(response, vec![0x08, 0x2a]);
    let calls = transport.unary_calls.lock().expect("锁中毒").clone();
    assert_eq!(
        calls,
        vec!["GetVersion".to_string()],
        "unary 必须委派给注入的传输"
    );
}

/// 流式调用必须走注入的传输；流结束后 `next()` 返回 `Ok(None)`。
#[tokio::test]
async fn handle_is_transport_agnostic_for_streaming() {
    let payload = encode_status_payload(42);
    let transport = FakeTransport::new(Vec::new(), vec![payload.clone()]);
    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        transport.clone() as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");

    let mut subscription = handle.subscribe_status(1).await.expect("打开流失败");

    let status = subscription
        .next()
        .await
        .expect("读帧失败")
        .expect("首帧不应为空");
    assert_eq!(status.memory, 42);

    // 流结束：订阅层应读到 None
    assert!(
        subscription.next().await.expect("读结束帧失败").is_none(),
        "流结束后必须返回 None"
    );

    let calls = transport.stream_calls.lock().expect("锁中毒").clone();
    assert_eq!(
        calls,
        vec!["SubscribeStatus".to_string()],
        "流式调用必须委派给注入的传输"
    );
}

/// 传输返回错误时，错误必须原样冒泡（不能被吞成空结果）。
#[tokio::test]
async fn transport_errors_propagate() {
    struct FailingTransport;

    impl GrpcTransport for FailingTransport {
        fn unary(
            &self,
            _method: &str,
            _body: Vec<u8>,
            _timeout: Option<Duration>,
        ) -> BoxFuture<'_, ApiResult<Vec<u8>>> {
            Box::pin(async { Err(ApiError::Transport("模拟传输故障".to_string())) })
        }

        fn open_stream(
            &self,
            _method: &str,
            _body: Vec<u8>,
        ) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>> {
            Box::pin(async { Err(ApiError::Transport("模拟传输故障".to_string())) })
        }
    }

    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        Arc::new(FailingTransport) as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");

    let error = handle
        .unary("GetVersion", &[])
        .await
        .expect_err("传输错误必须冒泡");
    assert!(
        matches!(error, ApiError::Transport(ref message) if message.contains("模拟传输故障")),
        "错误分类应为 Transport，实际：{:?}",
        error
    );
}
