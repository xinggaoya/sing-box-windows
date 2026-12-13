//! **移动端专属层**：安卓（与后续 iOS）。
//!
//! 与 `crate::desktop` 层对称：
//!
//! | | 桌面端（`desktop`） | 移动端（`mobile`） |
//! | --- | --- | --- |
//! | 内核形态 | 外置 `sing-box` 进程 | 进程内 libbox |
//! | 内核控制 | `ProcessManager` + 托盘 + 守护 | Tauri 插件 → Kotlin VPN 层 |
//! | 数据通道 | gRPC-Web（TCP 端口） | **原生 gRPC**（`command.sock` unix socket） |
//! | 系统代理 | 写注册表 / 网络设置 | 无（VPN 接管全部流量） |
//!
//! ## 关键设计
//!
//! 移动端的内核是**进程内**的：Kotlin 侧用 gomobile 绑定启动 libbox，
//! libbox 在 `basePath/command.sock` 暴露**与桌面端完全相同**的
//! `daemon.StartedService` gRPC 服务。
//!
//! 因此移动端**复用桌面端的全部业务逻辑**，只把「怎么连内核」换成
//! [`crate::singbox_api::transport::grpc_native::GrpcNativeTransport`]
//! （原生 gRPC over unix socket）——协议层、订阅解析、配置生成、事件中继
//! 全部是同一份代码。
//!
//! Kotlin 侧只剩三件事：申请 VPN 权限、建立 TUN、启停 libbox。

#[cfg(target_os = "android")]
pub mod android;

// 迁移逻辑本身不依赖 Android API（只读文件 + 写数据库），
// 因此**所有平台都编译**——这样它的单元测试能在桌面 CI 上跑到，
// 不会因为「只在 Android target 编译」而变成没人执行的死代码。
pub mod legacy_migration;

/// 移动端内核命令通道的位置。
///
/// libbox 的 `SetupOptions.commandServerListenPort = 0` 表示使用
/// `basePath/command.sock`（unix socket），`basePath` 由 Kotlin 侧设为
/// 应用私有文件目录。
#[derive(Debug, Clone)]
pub struct CommandEndpoint {
    /// unix socket 绝对路径
    pub socket_path: std::path::PathBuf,
}

impl CommandEndpoint {
    /// 由应用私有目录推导命令 socket 路径。
    ///
    /// Kotlin 侧 `LibboxBootstrap` 用 `context.filesDir` 作为 `basePath`，
    /// libbox 在其下创建 `command.sock`。
    pub fn from_files_dir(files_dir: impl AsRef<std::path::Path>) -> Self {
        Self {
            socket_path: files_dir.as_ref().join("command.sock"),
        }
    }
}
