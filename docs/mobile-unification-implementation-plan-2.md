# 实施方案：子项目② 安卓打通（+ ③ 界面 / ④ 发布）

**编写日期**：2026-12-13
**基线**：`refactor/shared-core` @ `5f9bb40`（子项目①已完成并通过四轮评审）
**依据**：`docs/mobile-unification-design.md`（D1–D11）
**前置**：`docs/mobile-unification-implementation-plan.md`（子项目①，Task 0–6 全部完成）

> 本文回答：**安卓端怎么真正进到本仓库并跑起来**，以及**怎么为 iOS 等后续平台留落点**。

---

## 1. 目标与非目标

### 目标

1. 安卓端源码在本仓库内，能构建出**可安装运行**的 APK。
2. 桌面端**行为零变化**：88 个命令名与签名不变、黄金样本逐字段不变、生成类型零变化。
3. 业务逻辑**只有一份**：订阅解析、配置生成、模型、gRPC 协议、订阅编排、存储、代理服务
   全部由 `crates/*` 与 `src-tauri/src/shared/` 承担，安卓不重写。
4. **内核控制只有一份实现**：Rust 直接连进程内 libbox 的 `command.sock`（原生 gRPC），
   与桌面走 gRPC-Web 只是**传输层不同**，协议编解码与方法名共用。
5. 架构上为 **iOS 等后续平台**留明确落点：平台 profile、插件目录结构、
   移动端传输层三者都与「安卓」解耦。

### 非目标

- iOS **不实现**（无 NetworkExtension、无 Xcode 工程），只留架构落点。
- 安卓「仅代理」模式（不开 VPN、只暴露本地端口）：本次只做 VPN 模式。
- 迁移 Kotlin 的 Compose 界面与设计系统：由 Vue 前端取代。
- 旧安卓应用的界面不迁移（它的 Kotlin 仓库冻结后只作更新渠道）。

### 反目标

- 为了让安卓编过，在共享模块里到处撒 `#[cfg(target_os = "android")]`。
- 桌面在搬迁阶段出现任何可观察的行为变化。
- 内核控制在 Rust 与 Kotlin 两处长期并存。

---

## 2. 已验证的事实（本机，2026-12-13）

| 项 | 实测 |
| --- | --- |
| 工具链 | JDK 21.0.13、NDK `27.2.12479018`、SDK platforms 35/36/37、build-tools 34/35/36 |
| Rust 目标 | `aarch64-linux-android` / `armv7-linux-androideabi` / `i686-linux-android` / `x86_64-linux-android` 已安装 |
| 辅助工具 | `cargo-ndk v4.1.2` 已安装 |
| 旧安卓应用 | `applicationId cn.moncn.sing_box_windows`、`minSdk 29`、`targetSdk 36`、`versionCode 6`、`versionName 1.3.2`、AGP 8.13.2、Kotlin 2.2.21 |
| 签名 | `app/signing/release.jks`（⚠️ 密钥与口令在旧仓库公开提交，见 §7 风险） |
| libbox | `app/libs/libbox.aar`（119 MB，v1.14.4，NDK 28.0.13004108 构建） |
| VPN 层规模 | `vpn/*` 10 个 Kotlin 文件 / 1005 行；引擎宿主 `v2/data/core/` 12 个文件 |
| 内核通道 | libbox `SetupOptions.commandServerListenPort = 0` → Unix socket `basePath/command.sock`；Kotlin 侧用 gomobile 绑定的 `CommandClient` 走**原生 gRPC** |

**推论**：

- AAR 里是预编译 `.so`，不受本机 NDK 版本影响（本机 NDK 只影响我们自己编的 Rust 代码）。
- Rust 侧要连 `command.sock` 走原生 gRPC → 需要 HTTP/2 客户端
  （`h2` crate + `hyper-util::rt::TokioIo` 包 `tokio::net::UnixStream`），
  **不引入 prost/tonic**（保持「手写 protobuf、零构建期依赖」的既有决策）。
- 原生 gRPC 传输**不是安卓专属**——iOS 的进程内 libbox 同样是
  `command.sock` + 原生 gRPC，所以它落在**平台中立**的位置（见 A3）。

---

## 3. 目标结构

```
sing-box-windows/
├── crates/
│   ├── singbox-core/        # 纯逻辑（已有）
│   └── singbox-api/         # 协议层 + 传输层（已有）
│       └── src/transport/
│           ├── mod.rs        # GrpcTransport / GrpcStream trait（已有）
│           ├── grpc_web.rs   # 桌面：gRPC-Web over HTTP/1.1（已有）
│           └── grpc_native.rs# 移动端（安卓+iOS）：原生 gRPC over Unix socket（新增）
├── src-tauri/
│   ├── src/
│   │   ├── shared/           # 两端共用（已有）
│   │   ├── desktop/          # 桌面专属（已有）
│   │   ├── mobile/           # 移动端专属（新增）：平台 profile、内核宿主、传输装配
│   │   └── constants/        # 应用常量（已有）
│   └── plugins/
│       └── vpn/              # Kotlin VPN 插件（新增，从旧安卓仓库迁入）
│           ├── kotlin/       # AppVpnService / VpnController / …（约 1005 行）
│           └── rust/         # Tauri 插件的 Rust 侧（Builder + 命令）
├── src/platform/             # 前端能力开关（新增，见 A11）
└── gen/android/              # Tauri 安卓工程（生成物，gitignore）
```

**iOS 落点**：`mobile/` 不叫 `android/`，`grpc_native.rs` 不叫 `grpc_android.rs`，
插件目录 `plugins/vpn/` 的 Kotlin 部分未来会对应 `plugins/vpn-ios/`（Swift）。
平台差异由 `PlatformProfile` 参数表达（D3），不是条件编译。

---

## 4. 任务清单（子项目②）

每个任务独立提交、独立评审。`BASE`/`HEAD` 由控制器维护。

### A1. `PlatformProfile` 与 `AppPaths`（D1 第 6 处 / D3）

**目的**：把「平台差异」从代码里的条件分支变成**参数**，这是后续所有解耦的基础。

- 新增 `crates/singbox-core/src/platform.rs`：
  ```rust
  pub struct PlatformProfile {
      pub name: Platform,            // Desktop / Android / Ios
      pub paths: AppPaths,
      pub dns_cn: String,
      pub dns_resolver: String,
      pub tun_interface_name: Option<String>,
      pub write_api_service: bool,   // 桌面写 services:[api]，移动端不写
      pub urltest_url: String,
      pub default_groups: Vec<String>,
  }
  pub struct AppPaths { pub data_dir: PathBuf, pub config_dir: PathBuf,
                        pub log_dir: PathBuf, pub kernel_path: PathBuf,
                        pub cache_dir: PathBuf }
  ```
- `GenPaths` 并入 `AppPaths`（或让 `PlatformProfile` 取代 `GenPaths`）。
- 桌面 `default_gen_paths()` 改为构造 `PlatformProfile::desktop()`。

**验收**：`cargo test --workspace` 全绿；黄金样本逐字段不变（桌面 profile 等价于现状）。

### A2. 解耦 `shared → desktop` 的 18 处依赖

清单见 `src-tauri/src/shared/mod.rs` 的逐文件表。改造原则：

| 依赖 | 改造为 |
| --- | --- |
| `desktop::gen_paths`（4 处） | `PlatformProfile` 注入 |
| `desktop::inbound_writer::{ProxyRuntimeState, apply_proxy_runtime_state}`（3 处） | 提到 `shared/`（它写的是 sing-box 配置，与平台无关） |
| `desktop::kernel_auto_manage::auto_manage_with_saved_config`（3 处） | 抽 `KernelController` trait，由平台壳注入 |
| `desktop::kernel_service::{PROCESS_MANAGER, health, state, installation}` + `platform::is_process_running` + `platform::get_kernel_executable_name`（7 处） | 抽 `KernelStatusProvider` trait |
| `desktop::platform::configure_std_command`（2 处） | 抽 `ConfigChecker` trait（安卓实现走 libbox `checkConfig`） |
| `desktop::system::update_service`（1 处） | 抽 `AppUpdater` trait（安卓实现为空操作/应用商店） |

**验收**：`grep -rn "crate::desktop" src-tauri/src/shared/` 无输出；全部门禁绿。

### A3. `singbox-api` 的原生 gRPC 传输（`grpc-native` feature）

- 新增 `crates/singbox-api/src/transport/grpc_native.rs`：
  - `h2::client::handshake(TokioIo::new(UnixStream))`
  - gRPC 帧：`[flag:u8][len:u32 BE][payload]`（与 `read_frame` 同一套线格式）
  - unary / server-streaming 两种调用
  - trailer 从 HTTP/2 的 `HEADERS`（trailers=true）取 `grpc-status` / `grpc-message`
- feature 化：`grpc-native = ["dep:h2", "dep:hyper-util", "dep:bytes"]`，
  `default = ["grpc-web"]`（桌面不变）。
- 新增 `crates/singbox-api/src/transport/tests.rs` 守护：假传输驱动（已有）+
  帧编解码的单测。

**验收**：`cargo test -p singbox-api --features grpc-native` 绿；
`--no-default-features` 仍绿（桌面不受影响）。

### A4. Tauri 安卓工程初始化

- `pnpm tauri android init`（在 `src-tauri/gen/android/` 生成）。
- `tauri.android.conf.json`：`identifier = "cn.moncn.sing_box_windows"`（D8 覆盖包名）、
  `minSdkVersion = 29`。
- 生成的 `app/build.gradle.kts`：`applicationId` / `minSdk` 与上面对齐；
  `versionCode` 用 Tauri 默认公式（必须 > 6）。
- `.gitignore` 排除 `gen/android/` 的构建产物（保留工程骨架？——**保留**，
  因为插件代码要写进 `gen/android/app/src/main/java/…`）。

**验收**：`pnpm tauri android build --debug` 能产出 APK（空壳，无功能）。

### A5. 依赖按平台拆分（D10）

`src-tauri/Cargo.toml`：

- 只在非 Android 目标：`tauri-plugin-autostart`、`tauri-plugin-single-instance`、
  `tauri-plugin-window-state`、`tauri-plugin-websocket`、`tauri-plugin-web-dev-bridge`、
  `tauri-plugin-rfd`（用 `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]`）。
- `reqwest`：桌面 `native-tls-vendored`；安卓 `rustls-tls-webpki-roots`。
- `sqlx`：桌面 `runtime-tokio-native-tls`；安卓 `runtime-tokio` + `tls-none`。
- 删除零引用的 `tokio-tungstenite`、`core-foundation`、`security-framework`。
- `.cargo/config.toml`：Android 链接参数 `link-arg=-Wl,-z,max-page-size=16384`（16KB 页对齐）。

**验收**：`cargo build --target aarch64-linux-android` 成功；桌面构建不变。

### A6. libbox 引入

- 新增 `scripts/fetch-libbox.mjs`：与 `fetch-kernel.mjs` 共用版本解析，
  下载 `libbox.aar` 到 `src-tauri/gen/android/app/libs/`（gitignore）。
- 迁移期显式钉 1.14.4（与旧安卓仓库的 `libbox.version.json` 一致）。
- Kotlin 侧 `implementation(files("libs/libbox.aar"))`。

**验收**：`node scripts/fetch-libbox.mjs --version 1.14.4` 成功。

### A7. Kotlin VPN 插件迁入

从旧安卓仓库 `cn.moncn.sing_box_windows/vpn/*`（10 文件 / 1005 行）迁入
`src-tauri/plugins/vpn/kotlin/`，包名保持 `cn.moncn.sing_box_windows.vpn`（D8）。
**基本原样**，只做：
- `LibboxBootstrap` / `SingBoxEngine` / `CoreServerCallbacks` 的接口对齐；
- 去掉对旧 DI 容器（`v2/*`）的引用，只保留平台 API 与 libbox。

### A8. Tauri 移动插件（Rust 侧）+ 命令契约

`src-tauri/plugins/vpn/rust/lib.rs`：
- `tauri::plugin::Builder` 注册命令：`prepare_vpn`、`start_vpn`、`stop_vpn`、
  `get_vpn_status`、`install_apk`（D5）。
- Kotlin `@TauriPlugin` 实现同名命令。
- VPN 状态变化经 `PluginHandle` 回调 Rust → Rust 转成现有 `kernel-*` 事件。

### A9. 命令契约分流（D7）

- `src-tauri/src/lib.rs`：`generate_handler!` 按 `cfg(target_os)` 分流——
  桌面专属的 23 个命令在安卓**不注册**；14 个「平台各自实现」的命令换成移动端实现。
- 新增 `src-tauri/src/mobile/` 模块承载移动端实现（内核宿主、传输装配、
  `KernelController` / `KernelStatusProvider` / `ConfigChecker` / `AppUpdater` 的安卓实现）。
- 命令名与签名**一个都不改**（前端契约不变）。

### A10. 安卓内核状态 → 事件

桌面 `desktop/kernel_service/event.rs` 的 5 个 gRPC 订阅中继，
在安卓侧改为连 `command.sock` 的原生 gRPC 订阅 → 同样的事件名推给前端。

### A11. 前端能力开关（D6 的能力层）

- 新增 `src/platform/capabilities.ts`：
  ```ts
  export const capabilities = {
    tray: false, systemProxy: false, elevation: false, kernelDownload: false,
    autostart: false, windowChrome: false,          // 仅桌面
    perAppRouting: true, apkUpdate: true,             // 仅安卓
  }
  ```
- `src/platform/runtime.ts`：`isMobile`（`@tauri-apps/plugin-os`）。
- `services/` 按能力拦截不该发出的调用；设置页按能力过滤分组。

### A12. 构建产出 + 冒烟

- `pnpm tauri android build --debug --target aarch64-linux-android` 产出 APK。
- 模拟器/真机安装 → 验证：能启动、能授权 VPN、能拉起内核、能取到分组与状态、
  日志页有输出、订阅能导入。

---

## 5. 子项目③ 移动端界面（Task B1–B5）

| 任务 | 内容 |
| --- | --- |
| B1 | `MobileShell`（底部 Tab：首页/代理/订阅/设置；日志/连接/出站/规则为二级页）+ 安全区 + 触控目标 |
| B2 | 首页 / 代理 / 订阅的移动专属布局（复用同一批 store 与组合式函数） |
| B3 | 其余页面窄屏适配（hover 交互改点击、宽表转卡片） |
| B4 | 所有新文案进 4 个语言包（`pnpm test:i18n` 守护） |
| B5 | 启动链按能力裁剪（`useAppBootstrap` 里托盘/窗口步骤只在桌面执行） |

## 6. 子项目④ 发布与切换（Task C1–C4）

| 任务 | 内容 |
| --- | --- |
| C1 | 包名 / 签名 / versionCode 配置（D8）；`release.jks` 从旧仓库迁入并**换新口令** |
| C2 | 旧应用一次性数据迁移（`subscriptions.json` + SharedPreferences → SQLite） |
| C3 | APK 产物命名（带 ABI 段，供旧应用更新器匹配）+ 发布流水线 + 同步到旧安卓仓库 Release |
| C4 | **iOS 落点文档**：`PlatformProfile::ios()`、`plugins/` 目录约定、iOS 需要什么（NetworkExtension 插件、Swift 侧 VPN 实现、libbox 的 iOS 产物） |

## 7. 风险与退路

| 风险 | 退路 |
| --- | --- |
| Rust 连不上 `command.sock`（h2 握手或帧格式不对） | 退到 Kotlin `CommandClient` 桥接（D4 的备选）：Rust 通过 Tauri IPC 问 Kotlin 取数据，但协议编解码仍复用 `singbox-api` |
| `mode 切换`（`SetClashMode`）在移动端通道上不可用 | 改为写配置 + `ReloadService`（旧 Kotlin 版现有做法） |
| 进程被回收后重复初始化 | 共享服务做成进程级单例（`OnceLock`）；插件启动时把配置路径写入 SharedPreferences，Rust 初始化时先查插件状态 |
| 数据目录在安卓落错位置 | `AppPaths`（A1）注入应用私有目录；A12 首台真机先验证 |
| 16KB 页对齐失败 | `.cargo/config.toml` 加 `link-arg=-Wl,-z,max-page-size=16384`（NDK 27 官方要求） |
| 旧应用覆盖升级失败（签名/versionCode 不匹配） | 退到「新包名 + 导出/导入迁移」 |
| ⚠️ **旧仓库公开了签名密钥与口令** | 沿用等于接受「任何人都能签出可覆盖安装的包」。C1 会**换新口令**并把密钥移出仓库（用 CI secrets）；已发布包仍需旧密钥才能升级——因此**首个 Tauri 版必须用旧密钥签名**，之后才能换。此项需维护者最终拍板 |

## 8. 留给维护者确认

1. **签名策略**：首个 Tauri 版沿用旧 `release.jks`（老用户可覆盖升级，但密钥已公开），
   还是换新签名（老用户需卸载重装）？默认按**沿用**推进，C1 落地时再确认。
2. **规则集来源**：安卓端从 MetaCubeX 切到 SagerNet 是否可接受（D3 相关）。
3. **旧安卓仓库的处置**：Tauri 版发布首个稳定版后冻结，只保留为旧应用的更新渠道（D8）。

---

## 9. 出口条件

- 子项目②：APK 可安装运行；桌面端零行为变化；`grep -rn "crate::desktop" src-tauri/src/shared/` 无输出。
- 子项目③：移动端界面在窄屏可用；4 语言包 key 对齐；桌面界面零变化。
- 子项目④：签名/包名/版本号就位；旧应用数据可迁移；iOS 落点文档明确。
- 全程：`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、
  `cargo fmt --all -- --check`、`pnpm` 全套门禁通过；黄金样本逐字段不变；
  `src/types/generated` 零变化；88 个命令名与签名不变。
