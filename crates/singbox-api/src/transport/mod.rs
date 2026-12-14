//! gRPC **传输层**抽象。
//!
//! ## 为什么要有这一层
//!
//! 上游 sing-box 的 `daemon.StartedService` 服务，桌面端与移动端的**接入方式不同**：
//!
//! - 桌面端：内核是外置进程，`type: api` 只暴露 **HTTP/1.1 + gRPC-Web**（见
//!   [`grpc_web`])，走 `127.0.0.1:<api_port>`。
//! - 移动端：内核是进程内的 libbox，命令服务提供**原生 gRPC / HTTP/2**，
//!   走 Unix socket（`command.sock`）。
//!
//! 两者是**同一个服务**，协议帧格式也一样（`[flag:u8][length:u32 BE][protobuf]`），
//! 差别只在传输层：怎么建连、trailer 放在哪。
//!
//! 因此这里把「传输」抽成 trait：协议编解码（[`crate::proto`]）、请求方法名、
//! 订阅循环与响应类型（[`crate::types`]）都留在上层共用，只有建连方式各自实现。
//!
//! ## 边界
//!
//! [`GrpcTransport`] 只负责「把一段 protobuf 载荷发出去、把响应载荷收回来」，
//! 不解析业务语义——解码仍在 [`crate::proto`]，这样两端共用同一份编解码实现。

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use crate::client::ApiResult;

/// 装箱后的 future：让 trait 方法能返回借用自 `&self` 的异步结果。
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 服务端流：逐条吐出 protobuf 消息的载荷。
///
/// 载荷是**已剥离 gRPC 帧头**的 protobuf 字节（帧头解析属于**协议层**
/// `crate::client::read_frame` 的事，传输层只负责喂字节）。
/// 流结束返回 `Ok(None)`；传输出错返回 `Err`。
pub trait GrpcStream: Send {
    /// 取下一条消息；`Ok(None)` 表示流正常结束。
    fn next(&mut self) -> BoxFuture<'_, ApiResult<Option<Vec<u8>>>>;
}

/// gRPC 传输：一元调用 + 服务端流。
pub trait GrpcTransport: Send + Sync {
    /// 发起一次一元（unary）调用，返回响应载荷。
    ///
    /// `timeout` 为 `None` 表示用传输自身的默认超时。gRPC 状态非 0 时返回
    /// `ApiError::Grpc`。
    fn unary(
        &self,
        method: &str,
        body: Vec<u8>,
        timeout: Option<Duration>,
    ) -> BoxFuture<'_, ApiResult<Vec<u8>>>;

    /// 打开一条服务端流。
    fn open_stream(
        &self,
        method: &str,
        body: Vec<u8>,
    ) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>>;
}

/// `Box<dyn GrpcStream>` 也要能当流用——传输层返回的就是这个类型。
impl<T: GrpcStream + ?Sized> GrpcStream for Box<T> {
    fn next(&mut self) -> BoxFuture<'_, ApiResult<Option<Vec<u8>>>> {
        Box::pin(async move { (**self).next().await })
    }
}

#[cfg(feature = "grpc-web")]
pub mod grpc_web;

#[cfg(feature = "grpc-native")]
pub mod grpc_native;

#[cfg(feature = "grpc-web")]
pub use grpc_web::GrpcWebTransport;

#[cfg(feature = "grpc-native")]
pub use grpc_native::GrpcNativeTransport;

#[cfg(test)]
mod tests;
