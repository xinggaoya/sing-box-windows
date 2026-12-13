//! 原生 gRPC 传输的守护测试。
//!
//! **必须真的跑一个服务端**——只验证「能编译」没有意义：
//! 帧格式、trailer 位置、HTTP/2 交互都可能写错而编译照过。
//!
//! 测试用 `h2` 起一个本地 gRPC 服务端，回放预置的帧与 trailer，
//! 验证传输层能正确取到载荷与状态。
//!
//! ## 为什么用 TCP loopback 而不是 Unix socket
//!
//! Unix socket 只在 Unix 平台存在。若测试也依赖它，Windows / macOS 上
//! 这些用例会被静默跳过——守护测试在多数开发者机器上等于不存在。
//! 因此传输逻辑与**传输介质**解耦（`send_over`）：生产走 Unix socket，
//! 测试走 TCP loopback，两条路径共用同一段收发逻辑。
//! Unix socket 的**连通性**另有一个只在 Unix 平台跑的用例覆盖。

#![cfg(all(test, feature = "grpc-native"))]

use bytes::Bytes;
use http::Response;
use tokio::net::TcpListener;

use crate::client::{encode_request_frame, ApiError};
use crate::transport::{grpc_native::GrpcNativeTransport, GrpcStream, GrpcTransport};

/// 服务端的响应：body 字节 + HTTP/2 trailer。
type ServerResponse = (Vec<u8>, Vec<(&'static str, String)>);

/// 起一个本地 gRPC 服务端（TCP loopback），返回监听地址。
async fn spawn_server(
    respond: impl Fn(Vec<u8>) -> ServerResponse + Send + Sync + 'static,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定测试端口失败");
    let addr = listener.local_addr().expect("读取监听地址失败").to_string();
    let respond = std::sync::Arc::new(respond);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                return;
            };
            let respond = respond.clone();
            tokio::spawn(async move {
                let mut connection = match h2::server::handshake(socket).await {
                    Ok(connection) => connection,
                    Err(_) => return,
                };
                while let Some(Ok((request, mut send_response))) = connection.accept().await {
                    // 收完请求体
                    let mut request_body = Vec::new();
                    let mut body = request.into_body();
                    while let Some(Ok(chunk)) = body.data().await {
                        request_body.extend_from_slice(&chunk);
                    }

                    // 解析请求帧，取出 protobuf 载荷
                    let payload = decode_single_frame(&request_body);
                    let (response_bytes, trailers) = respond(payload);

                    let response = Response::builder()
                        .status(200)
                        .header("content-type", "application/grpc")
                        .body(())
                        .expect("构造响应失败");
                    let mut send_body = match send_response.send_response(response, false) {
                        Ok(body) => body,
                        Err(_) => return,
                    };
                    let _ = send_body.send_data(Bytes::from(response_bytes), false);

                    // trailer（标准 gRPC 把状态放在 HTTP/2 trailing HEADERS）
                    // 发送 trailer 即结束该流，不能再发 end_of_stream 的空 DATA 帧
                    let trailer_map: http::HeaderMap = trailers
                        .into_iter()
                        .map(|(k, v)| {
                            (
                                http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                                v.parse().unwrap(),
                            )
                        })
                        .collect();
                    let _ = send_body.send_trailers(trailer_map);
                }
            });
        }
    });
    (addr, handle)
}

/// 从请求体里解出第一帧的 protobuf 载荷。
fn decode_single_frame(body: &[u8]) -> Vec<u8> {
    match crate::client::read_frame(body, 0) {
        Some((crate::client::GrpcFrame::Data(payload), _)) => payload.to_vec(),
        _ => Vec::new(),
    }
}

/// 构造一个 data 帧。
fn data_frame(payload: &[u8]) -> Vec<u8> {
    encode_request_frame(payload)
}

/// unary 调用必须拿到响应载荷。
#[tokio::test]
async fn unary_returns_response_payload() {
    let (addr, _server) =
        spawn_server(|_request| (data_frame(b"pong"), vec![("grpc-status", "0".to_string())]))
            .await;

    let transport = GrpcNativeTransport::tcp(addr);
    let response = transport
        .unary("GetVersion", b"ping".to_vec(), None)
        .await
        .expect("unary 调用失败");

    assert_eq!(response, b"pong".to_vec(), "应拿到服务端的响应载荷");
}

/// unary 调用遇到非 0 的 grpc-status 必须报错，且错误里带状态码与描述。
#[tokio::test]
async fn unary_propagates_grpc_status() {
    let (addr, _server) = spawn_server(|_request| {
        (
            Vec::new(),
            vec![
                ("grpc-status", "12".to_string()),
                ("grpc-message", "unknown method".to_string()),
            ],
        )
    })
    .await;

    let transport = GrpcNativeTransport::tcp(addr);
    let error = transport
        .unary("GetRules", b"ping".to_vec(), None)
        .await
        .expect_err("非 0 状态必须报错");

    match error {
        ApiError::Grpc { status, message } => {
            assert_eq!(status, 12);
            assert_eq!(message, "unknown method");
        }
        other => panic!("错误分类应为 Grpc，实际：{:?}", other),
    }
}

/// 请求体必须按 gRPC 线格式编码（服务端能解出原始载荷）。
#[tokio::test]
async fn request_body_is_grpc_framed() {
    let (addr, _server) = spawn_server(|request| {
        // 把收到的原始载荷回显回去，测试据此确认编码正确
        (data_frame(&request), vec![("grpc-status", "0".to_string())])
    })
    .await;

    let transport = GrpcNativeTransport::tcp(addr);
    let response = transport
        .unary("GetVersion", b"hello".to_vec(), None)
        .await
        .expect("unary 调用失败");

    assert_eq!(
        response,
        b"hello".to_vec(),
        "服务端应能解出原始 protobuf 载荷"
    );
}

/// 流式调用必须按顺序吐出每一帧。
#[tokio::test]
async fn open_stream_yields_frames_in_order() {
    let (addr, _server) = spawn_server(|_request| {
        let mut body = Vec::new();
        body.extend_from_slice(&data_frame(b"first"));
        body.extend_from_slice(&data_frame(b"second"));
        (body, vec![("grpc-status", "0".to_string())])
    })
    .await;

    let transport = GrpcNativeTransport::tcp(addr);
    let mut stream = transport
        .open_stream("SubscribeStatus", Vec::new())
        .await
        .expect("打开流失败");

    let first = stream
        .next()
        .await
        .expect("读帧失败")
        .expect("首帧不应为空");
    let second = stream
        .next()
        .await
        .expect("读帧失败")
        .expect("第二帧不应为空");

    assert_eq!(first, b"first".to_vec());
    assert_eq!(second, b"second".to_vec());
}

/// 流结束后 `next()` 返回 `Ok(None)`。
#[tokio::test]
async fn open_stream_ends_with_none() {
    let (addr, _server) =
        spawn_server(|_request| (data_frame(b"only"), vec![("grpc-status", "0".to_string())]))
            .await;

    let transport = GrpcNativeTransport::tcp(addr);
    let mut stream = transport
        .open_stream("SubscribeStatus", Vec::new())
        .await
        .expect("打开流失败");

    assert!(stream.next().await.expect("读帧失败").is_some());
    assert!(
        stream.next().await.expect("读结束帧失败").is_none(),
        "流结束后必须返回 None"
    );
}

/// 连不上服务端时必须报错（而不是 panic 或静默返回空）。
#[tokio::test]
async fn connect_failure_is_reported() {
    // 监听一个端口拿到号，随即关闭 → 端口大概率不可连
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("绑定失败");
    let addr = listener.local_addr().expect("读取地址失败").to_string();
    drop(listener);

    let transport = GrpcNativeTransport::tcp(addr);
    let error = transport
        .unary("GetVersion", Vec::new(), None)
        .await
        .expect_err("连不上必须报错");
    assert!(
        matches!(error, ApiError::Transport(_)),
        "错误分类应为 Transport，实际：{:?}",
        error
    );
}

/// Unix socket 连通性（仅 Unix 平台；生产走的正是这条路径）。
#[cfg(unix)]
#[tokio::test]
async fn unix_socket_connect_works() {
    use tokio::net::UnixListener;

    let mut path = std::env::temp_dir();
    path.push(format!(
        "singbox-api-grpc-native-unix-{}-{}.sock",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));

    let listener = UnixListener::bind(&path).expect("绑定 Unix socket 失败");
    tokio::spawn(async move {
        let Ok((socket, _)) = listener.accept().await else {
            return;
        };
        let mut connection = match h2::server::handshake(socket).await {
            Ok(connection) => connection,
            Err(_) => return,
        };
        while let Some(Ok((_request, mut send_response))) = connection.accept().await {
            let response = Response::builder()
                .status(200)
                .header("content-type", "application/grpc")
                .body(())
                .expect("构造响应失败");
            let Ok(mut send_body) = send_response.send_response(response, false) else {
                return;
            };
            let _ = send_body.send_data(Bytes::from(data_frame(b"unix-ok")), false);
            let trailer_map: http::HeaderMap = http::HeaderMap::new();
            let _ = send_body.send_trailers(trailer_map);
        }
    });

    let transport = GrpcNativeTransport::new(&path);
    let response = transport
        .unary("GetVersion", Vec::new(), None)
        .await
        .expect("Unix socket 调用失败");
    assert_eq!(response, b"unix-ok".to_vec());

    let _ = std::fs::remove_file(&path);
}

/// 构造一个 trailer 帧（`flag = 0x80`，payload 是 `key: value` 文本）。
///
/// 这是 gRPC-Web 的约定：状态码放在 body 里的 trailer 帧。
/// 部分服务端（含某些代理层改写的实现）会用这种形式，
/// 传输层必须同时认得 HTTP/2 trailing HEADERS 与 body 内 trailer 帧。
fn trailer_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(0x80);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// 服务端把 `grpc-status` 放在 body 内的 trailer 帧里（而不是 HTTP/2 trailer）。
///
/// 传输层必须能从 body 帧里解析出状态码。
#[tokio::test]
async fn unary_reads_status_from_body_trailer_frame() {
    let (addr, _handle) = spawn_server(|_payload| {
        let mut body = data_frame(b"hello".to_vec().as_slice());
        body.extend(trailer_frame(b"grpc-status: 0\r\n"));
        (body, Vec::new())
    })
    .await;

    let transport = GrpcNativeTransport::tcp(&addr);
    let result = transport
        .unary("/test.Service/Method", b"ping".to_vec(), None)
        .await;

    assert!(result.is_ok(), "应能从 body 内的 trailer 帧解析状态码");
    assert_eq!(result.unwrap(), b"hello".to_vec());
}

/// 服务端把 `grpc-status: 7` 放在 body 内的 trailer 帧里 → 必须报错。
#[tokio::test]
async fn unary_propagates_status_from_body_trailer_frame() {
    let (addr, _handle) = spawn_server(|_payload| {
        let mut body = data_frame(b"hello".to_vec().as_slice());
        body.extend(trailer_frame(b"grpc-status: 7\r\ngrpc-message: denied\r\n"));
        (body, Vec::new())
    })
    .await;

    let transport = GrpcNativeTransport::tcp(&addr);
    let result = transport
        .unary("/test.Service/Method", b"ping".to_vec(), None)
        .await;

    let err = result.expect_err("非零 grpc-status 必须报错");
    let text = format!("{:?}", err);
    assert!(text.contains("7"), "错误信息应带上状态码，实际：{}", text);
}
