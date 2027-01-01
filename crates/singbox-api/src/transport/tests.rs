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
    /// 记录收到的 unary 请求体
    unary_bodies: std::sync::Mutex<Vec<Vec<u8>>>,
    /// 记录收到的流式请求体
    stream_bodies: std::sync::Mutex<Vec<Vec<u8>>>,
}

impl FakeTransport {
    fn new(unary_response: Vec<u8>, stream_frames: Vec<Vec<u8>>) -> Arc<Self> {
        Arc::new(Self {
            unary_response,
            stream_frames,
            unary_calls: std::sync::Mutex::new(Vec::new()),
            stream_calls: std::sync::Mutex::new(Vec::new()),
            unary_bodies: std::sync::Mutex::new(Vec::new()),
            stream_bodies: std::sync::Mutex::new(Vec::new()),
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
        body: Vec<u8>,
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
            self.unary_bodies
                .lock()
                .expect("unary_bodies 锁中毒")
                .push(body);
            Ok(self.unary_response.clone())
        })
    }

    fn open_stream(
        &self,
        method: &str,
        body: Vec<u8>,
    ) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>> {
        let method = method.to_string();
        Box::pin(async move {
            self.stream_calls
                .lock()
                .expect("stream_calls 锁中毒")
                .push(method);
            self.stream_bodies
                .lock()
                .expect("stream_bodies 锁中毒")
                .push(body);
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

#[tokio::test]
async fn log_management_and_api_version_helpers() {
    use crate::types::LogLevel;

    let transport = FakeTransport::new(vec![0x08, 0x03], Vec::new());
    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        transport.clone() as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");

    // DefaultLogLevel { level = WARN(3) }
    assert_eq!(
        handle
            .get_default_log_level()
            .await
            .expect("读取日志级别失败"),
        LogLevel::Warn
    );
    handle.clear_logs().await.expect("清空日志失败");

    let calls = transport.unary_calls.lock().expect("锁中毒").clone();
    assert_eq!(calls, vec!["GetDefaultLogLevel", "ClearLogs"]);

    assert!(crate::is_supported_api_version(4));
    assert!(crate::is_supported_api_version(7));
    assert!(!crate::is_supported_api_version(3));
    assert!(crate::api_version_at_least(7, 7));
    assert!(!crate::api_version_at_least(4, 7));
}

#[tokio::test]
async fn network_quality_test_encodes_request_and_returns_final_frame() {
    use crate::client::{
        encode_bool_field, encode_field_tag, encode_string_field, encode_varint_i64,
    };
    use crate::types::NetworkQualityTestRequest;

    let mut progress = encode_field_tag(2, 0);
    progress.extend_from_slice(&encode_varint_i64(1000));
    let mut final_frame = encode_field_tag(2, 0);
    final_frame.extend_from_slice(&encode_varint_i64(12_500_000));
    final_frame.extend_from_slice(&encode_field_tag(8, 0));
    final_frame.extend_from_slice(&crate::client::encode_varint(1));
    final_frame.extend_from_slice(&encode_field_tag(10, 0));
    final_frame.extend_from_slice(&crate::client::encode_varint(95));

    let transport = FakeTransport::new(Vec::new(), vec![progress, final_frame]);
    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        transport.clone() as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");

    let request = NetworkQualityTestRequest {
        config_url: "https://example.com/config".to_string(),
        outbound_tag: "proxy".to_string(),
        serial: true,
        max_runtime_seconds: 30,
        http3: true,
    };
    let result = handle
        .network_quality_test_with_options(&request)
        .await
        .expect("测速失败");
    assert_eq!(result.download_speed_bps, 12_500_000);
    assert_eq!(result.download_capacity_accuracy, 95);

    let expected_body = [
        encode_string_field(1, "https://example.com/config"),
        encode_string_field(2, "proxy"),
        encode_bool_field(3, true),
        encode_field_tag(4, 0),
        encode_varint_i64(30),
        encode_bool_field(5, true),
    ]
    .concat();
    assert_eq!(
        transport.stream_calls.lock().expect("锁中毒").clone(),
        vec!["StartNetworkQualityTest"]
    );
    assert_eq!(
        transport.stream_bodies.lock().expect("锁中毒").clone(),
        vec![expected_body]
    );
}

#[tokio::test]
async fn stun_and_tailscale_methods_use_expected_wire_names() {
    use crate::client::{encode_field_tag, encode_string_field, encode_varint};

    // STUNTestProgress{ externalAddr=2, natMapping=4, isFinal=6, natTypeSupported=8 }
    let mut stun_frame = encode_string_field(2, "203.0.113.7:51820");
    stun_frame.extend_from_slice(&encode_field_tag(4, 0));
    stun_frame.extend_from_slice(&encode_varint(2));
    stun_frame.extend_from_slice(&encode_field_tag(6, 0));
    stun_frame.extend_from_slice(&encode_varint(1));
    stun_frame.extend_from_slice(&encode_field_tag(8, 0));
    stun_frame.extend_from_slice(&encode_varint(1));

    let transport = FakeTransport::new(Vec::new(), vec![stun_frame]);
    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        transport.clone() as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");
    let result = handle
        .stun_test("stun.example.com:3478", "proxy")
        .await
        .expect("STUN 失败");
    assert_eq!(result.nat_mapping, 2);
    assert!(result.nat_type_supported);

    handle
        .tailscale_reauthenticate("ts0")
        .await
        .expect("reauthenticate 失败");
    assert_eq!(
        transport.unary_calls.lock().expect("锁中毒").clone(),
        vec!["TailscaleReauthenticate"]
    );
    assert_eq!(
        transport.unary_bodies.lock().expect("锁中毒").clone(),
        vec![encode_string_field(1, "ts0")]
    );
    assert_eq!(
        transport.stream_calls.lock().expect("锁中毒").clone(),
        vec!["StartSTUNTest"]
    );
    let expected_body = [
        encode_string_field(1, "stun.example.com:3478"),
        encode_string_field(2, "proxy"),
    ]
    .concat();
    assert_eq!(
        transport.stream_bodies.lock().expect("锁中毒").clone(),
        vec![expected_body]
    );
}

#[tokio::test]
async fn openconnect_form_submission_encodes_map_entries() {
    use crate::client::{encode_string_field, encode_varint};
    use std::collections::BTreeMap;

    let transport = FakeTransport::new(Vec::new(), Vec::new());
    let handle = ApiClientHandle::with_transport(
        ApiClientConfig::localhost(9090),
        transport.clone() as Arc<dyn GrpcTransport>,
    )
    .expect("构造句柄失败");

    let mut values = BTreeMap::new();
    values.insert("user".to_string(), "alice".to_string());
    handle
        .submit_open_connect_auth_form("oc0", "challenge-1", &values)
        .await
        .expect("提交表单失败");

    // map entry { key=1 "user", value=2 "alice" } → repeated field 1（values）
    let mut entry = encode_string_field(1, "user");
    entry.extend_from_slice(&encode_string_field(2, "alice"));
    let mut form = crate::client::encode_field_tag(1, 2);
    form.extend_from_slice(&encode_varint(entry.len() as u64));
    form.extend_from_slice(&entry);

    let mut expected = encode_string_field(1, "oc0");
    expected.extend_from_slice(&encode_string_field(2, "challenge-1"));
    expected.extend_from_slice(&crate::client::encode_field_tag(3, 2));
    expected.extend_from_slice(&encode_varint(form.len() as u64));
    expected.extend_from_slice(&form);

    assert_eq!(
        transport.unary_calls.lock().expect("锁中毒").clone(),
        vec!["SubmitOpenConnectAuthResponse"]
    );
    assert_eq!(
        transport.unary_bodies.lock().expect("锁中毒").clone(),
        vec![expected]
    );
}
