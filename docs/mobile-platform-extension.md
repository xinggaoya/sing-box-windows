# iOS 与后续平台的落点

> 本文说明**当前架构为 iOS（以及任何后续平台）预留了什么**、
> 哪些部分可以直接复用、哪些需要新增。
> 它不是「iOS 实现计划」——iOS 尚未开工；它是**接口契约与工作量估计的依据**。

## 一句话结论

**业务逻辑层（`crates/singbox-core`、`crates/singbox-api`、`src-tauri/src/shared`）100% 可复用，
零改动；平台壳（`src-tauri/src/mobile/`）需要新增一个 `ios.rs`，
加上一个 Swift 侧的 VPN 插件与一个 libbox 的 XCFramework 产物。**

工作量估算：iOS 的 Rust 侧约 **1～2 天**（照抄 Android 的 `mobile/android.rs`，
换掉传输端点与插件类名）；Kotlin→Swift 侧的 VPN 层约 **3～5 天**
（iOS 的 `NEPacketTunnelProvider` 比 Android 的 `VpnService` 更啰嗦：
需要 Network Extension  entitlement、App Group 共享容器、
以及 `NETransparentProxyProvider` 或 `NEPacketTunnelProvider` 的选择）。

## 分层与复用边界

```
┌─────────────────────────────────────────────────────────────┐
│  crates/singbox-core     纯逻辑：模型 / 配置生成 / 订阅解析     │ ← iOS 直接复用
│  crates/singbox-api      协议层：gRPC 方法 / protobuf / 传输 trait │ ← iOS 直接复用
├─────────────────────────────────────────────────────────────┤
│  src-tauri/src/shared    tauri 业务：订阅编排 / 存储 / 事件中继   │ ← iOS 直接复用
├─────────────────────────────────────────────────────────────┤
│  src-tauri/src/mobile/   平台壳：内核启停 / 路径 / 能力开关      │ ← iOS 新增 ios.rs
│  gen/apple/…（Swift）     VPN 层：隧道建立 / 前台保活           │ ← iOS 新增
└─────────────────────────────────────────────────────────────┘
```

### 已经为 iOS 铺好的路

| 机制 | 位置 | iOS 怎么用 |
| --- | --- | --- |
| `PlatformProfile` | `crates/singbox-core/src/platform.rs` | `Platform::Ios` 已存在；配置生成的平台差异用参数表达，不需要条件编译 |
| `GrpcTransport` trait | `crates/singbox-api/src/transport/mod.rs` | iOS 同样是 unix socket → **直接复用 `grpc_native`** |
| `Endpoint` 抽象 | `crates/singbox-api/src/transport/grpc_native.rs` | 已经是 `Unix` / `Tcp` 枚举，iOS 走 `Unix` |
| `KernelRuntime` trait | `src-tauri/src/shared/system/kernel_runtime.rs` | 实现 `IosKernelRuntime` 并注入 |
| `OsProxyController` trait | `src-tauri/src/shared/system/os_proxy.rs` | iOS 用空实现（VPN 接管全部流量），与 Android 相同 |
| 平台能力开关 | `src-tauri/src/shared/system/platform_info.rs` | 加 `ios` 分支即可 |
| 前端能力开关 | `src/composables/usePlatformCapabilities.ts` | 前端**不需要任何改动**——只认后端给的开关 |
| 事件中继 | `src-tauri/src/shared/proxy_service/event_relay.rs` | 与传输无关，iOS 直接复用 |
| 移动端命令门面 | `src-tauri/src/mobile/commands.rs` | 命令名与语义已固定，平台实现按 `target_os` 分派——iOS 只需实现自己的分支 |
| 平台边界守护 | `scripts/mobile-platform-boundaries.test.mjs` | 阻止共享层直接引用平台模块，保证 iOS target 能编译 |

### 跨平台门面（`mobile/commands.rs`）

移动端命令不再直接注册平台实现，而是注册**门面**：

```rust
// src-tauri/src/mobile/commands.rs
#[tauri::command]
pub async fn mobile_start_kernel(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "android")]
    { crate::mobile::android::mobile_start_kernel(app).await }
    #[cfg(not(target_os = "android"))]
    { Err(unsupported_platform("启动内核")) }
}
```

这样做的意义：

- **iOS target 始终能编译**——门面里的 iOS 分支返回明确错误而不是编译失败；
- 命令集与前端**不需要为新平台改动**；
- 共享层拿传输层也走门面（`mobile::commands::native_transport`），
  不再出现「共享层引用 `crate::mobile::android::`」这类把 iOS 挡在门外的写法。

守护测试会检查：共享层与 `lib.rs` 里**不允许**出现未按 `target_os` 分派的
平台模块引用。

> 注：完整编译 iOS target 需要 macOS 的 Xcode 工具链（C 依赖 `ring` / `objc2`），
> Windows 主机上无法交叉编译，因此 iOS 的编译验证目前靠**静态边界守护**，
> 真正的 `cargo check --target aarch64-apple-ios` 需要在 macOS 上跑一次。

## iOS 需要新增的东西

### 1. Rust 侧：`src-tauri/src/mobile/ios.rs`

与 `android.rs` 结构完全对称，差异只有三处：

```rust
// 1) 插件类名换成 Swift 插件
pub const PLUGIN_CLASS: &str = "singbox.ios.VpnPlugin";   // 待定
pub const PLUGIN_CLASS_NAME: &str = "VpnPlugin";

// 2) 工作目录：iOS 沙盒的 Library/Application Support
//    （不能用 App Group —— 那只在扩展进程之间共享，主进程用不到）

// 3) 内核控制：调 Swift 插件，而不是 Kotlin
```

**传输层不用改**：iOS 的 libbox 也走 `basePath/command.sock`，
`GrpcNativeTransport::with_endpoint(Endpoint::Unix(...))` 直接可用。

### 2. Swift 侧：VPN 扩展

iOS 的隧道在 **Network Extension 进程**里跑（`NEPacketTunnelProvider`），
这带来三个 Android 没有的约束：

| 约束 | 说明 | 对本项目的影响 |
| --- | --- | --- |
| **App Group 共享容器** | 主进程与扩展进程共享配置目录 | libbox 的 `basePath` 必须落在 App Group 里，否则主进程连不上 `command.sock` |
| **启动延迟** | 扩展进程冷启动要几百毫秒 | Rust 侧在 `start` 命令返回后不能立刻连 socket，要等 socket 出现（Android 是同进程、立即可用） |
| **后台保活** | iOS 会杀掉扩展进程 | 「连接」状态不能只存在内存里，需要持久化 |

> ⚠️ 这三点会让 iOS 的 `KernelRuntime` 实现比 Android 多一点逻辑：
> **socket 路径要走 App Group，且连接要带重试。**

### 3. libbox 的 iOS 产物

Android 用的是 gomobile 编译的 `libbox.aar`（`scripts/build-android-libbox.sh`）。
iOS 需要对应的 **XCFramework**（`libbox.xcframework`，含 arm64 模拟器 + 真机 slice）。

gomobile 支持 iOS：`gomobile bind -target=ios`。
迁移 `scripts/build-android-libbox.sh` 成 `scripts/build-ios-libbox.sh` 即可，
脚本结构不用改。

## 已知的、必须在 iOS 开工前解决的问题

| # | 问题 | 影响 | 建议 |
| --- | --- | --- | --- |
| 1 | **共享容器路径未抽象** | Android 的 `basePath` = `filesDir`，iOS 必须用 App Group | 把「内核 basePath」抽成 `KernelRuntime` 的一个方法，而不是 Kotlin/Swift 各自硬编码 |
| 2 | **socket 就绪时机** | iOS 扩展进程启动有延迟，Android 没有 | `KernelRuntime::health()` 需要能表达「正在启动」 |
| 3 | **VPN 状态持久化** | iOS 会被杀进程 | 状态需要落到数据库，而不是只在内存 |
| 4 | **libbox 的 iOS 构建脚本** | 尚不存在 | 从 Android 脚本复制并改 target |
| 5 | **`Endpoint::Tcp` 的移动端语义** | 目前 TCP 端点只用于测试 | iOS 若因沙箱限制用不了 unix socket，需要 TCP 回退路径（已支持） |

## 明确**不**需要改动的部分

这些是「两端各只有一份」的收益所在，iOS 来了也不用动：

- 订阅解析、配置生成、规则语义、模型 → `crates/singbox-core`
- gRPC 方法名、protobuf 编解码、订阅循环 → `crates/singbox-api`
- 订阅下载与切换、存储、备份、自定义规则 → `src-tauri/src/shared`
- 事件中继（状态 / 日志 / 连接 / 代理组推送）→ `src-tauri/src/shared/proxy_service/event_relay.rs`
- 前端全部页面与组件（只认后端能力开关）→ `src/`
