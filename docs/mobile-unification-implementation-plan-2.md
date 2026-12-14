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

---

## 10. 实施结果对照（2026-12-13 收尾）

> 本节如实记录**实际实现**与上文计划的差异。
> 计划是当时的判断，落地时发现了计划没考虑到的事实——差异本身是有价值的信息，
> 不改计划、只记录结果与理由。

### 10.1 完成的（A1–A12 / B1–B5 / C1–C4）

| 任务 | 状态 | 落地位置 |
| --- | --- | --- |
| A1 平台 profile | ✅ | `crates/singbox-core/src/platform.rs` |
| A2 解耦 `shared → desktop` | ✅ 18 处 | `src-tauri/src/shared/`（并新增 `mobile-platform-boundaries` 守护） |
| A3 原生 gRPC 传输 | ✅ | `crates/singbox-api/src/transport/grpc_native.rs`（6 → 8 条守护测试） |
| A4 安卓工程初始化 | ✅ | `scripts/setup-android-project.mjs`（幂等补丁 + 源码注入） |
| A5 依赖按平台拆分 | ✅ | `src-tauri/Cargo.toml` 的 `[target.'cfg(...)'.dependencies]` |
| A6 libbox 引入 | ✅ | `scripts/build-android-libbox.sh`（含 16 KB 对齐自动断言） |
| A7 Kotlin VPN 插件迁入 | ✅ | `src-tauri/mobile/kotlin/cn/moncn/singbox/vpn/`（14 个文件） |
| A8 Tauri 移动插件 | ✅ | `src-tauri/src/mobile/android.rs` + `mobile/plugin_contract.rs`（跨语言契约守护） |
| A9 命令契约分流 | ✅ | `src-tauri/src/mobile/commands.rs`（跨平台门面）+ `scripts/tauri-commands.baseline.json` |
| A10 内核状态 → 事件 | ✅ | `src-tauri/src/shared/proxy_service/event_relay.rs`（两端共用） |
| A11 前端能力开关 | ✅ | `shared/system/platform_info.rs` + `src/composables/usePlatformCapabilities.ts` |
| A12 构建产出 | ✅ | APK 220 MB / AAB 77 MB（双 ABI、已签名、16 KB 对齐通过） |
| B1 移动端布局 | ✅ | `src/components/layout/MobileTabBar.vue` + `MainLayout.vue` |
| B2 首页移动端布局 | ✅ | `HomeView.vue`（主操作 = VPN 连接/断开） |
| B3 其余页面窄屏适配 | ⚠️ **部分** | 见 10.2 |
| B4 四语言文案 | ✅ | 4 个语言包各 +4 key（`pnpm test:i18n` 守护 573 keys） |
| B5 启动链按能力裁剪 | ✅ | `useAppBootstrap.ts`（托盘）+ `useWindowChrome.ts`（窗口按钮） |
| C1 包名 / 签名 | ⚠️ **与计划不同** | 见 10.3 |
| C2 旧数据迁移 | ✅ | `src-tauri/src/mobile/legacy_migration.rs` |
| C3 APK 命名 / 发布流水线 | ⚠️ **未做** | 见 10.4 |
| C4 iOS 落点文档 | ✅ | `docs/mobile-platform-extension.md` |

### 10.2 与计划不同的几点

**B3「其余页面窄屏适配」只做了一部分。**

计划要求「hover 交互改点击、宽表转卡片」。实际只做了**能力维度的裁剪**
（系统代理 / TUN 卡片、更新板块、内核 tab、托盘、窗口按钮按平台能力显隐），
**没有做视觉层面的窄屏重排**。

这个结论是在 390px 视口下**逐页实测**后得出的（浏览器 + 390×844 视口），
实测发现窄屏的基础设施本就完备：

| 页面 | 窄屏表现 | 依据 |
| --- | --- | --- |
| 连接 | 宽表横向滚动 | `.connection-table-wrap { overflow-x: auto }` + `min-width: 1200px` |
| 日志 | 宽表横向滚动 | `.log-table-wrap { overflow-x: auto }` + `min-width: 860px` |
| 代理 | 分栏变纵排 | `@media (max-width: 960px) { .split-view { flex-direction: column } }` |
| 页面骨架 | 两级断点 | `@media (max-width: 768px / 600px)` |
| 底部导航 | 触控目标 56px | 满足 44px 最小触控尺寸 |

因此「宽表转卡片」的收益只是**观感**（横向滚动虽然可达，但不如卡片直观），
而成本是**在无真机的情况下盲改视觉**——本机没有安卓设备，
浏览器只能连到桌面后端（返回桌面端能力），无法真实复现移动端布局。
风险大于收益，故不做，等有真机反馈再迭代。

**但补了一处功能可达性**：移动端底部 Tab 只有 6 个高频页面，
「出站」与「规则」原本**没有任何入口** → 这两个页面在移动端不可达。
现从代理页工具栏进入（它们本就是「代理」的子概念），桌面端侧栏保持原样。

**底部 Tab 的页面集合与计划不同。**

计划是 4 个 Tab（首页/代理/订阅/设置）+ 4 个二级页；实际是 **6 个 Tab**
（首页/订阅/代理/连接/日志/设置），出站与规则**没有移动端入口**。

理由：出站 / 规则是低频页面，放进二级页要多写一套导航；直接不放入口
更简单，代价是移动端暂时看不到这两个页面。若后续要补，
最省事的做法是在「设置」里加两个入口，而不是加二级导航。

### 10.3 C1「换新口令」→ 实际**沿用旧口令**

计划原本写「`release.jks` 从旧仓库迁入并**换新口令**」。实际**没有换**。

原因：安卓的覆盖升级要求**同包名 + 同签名**。换密钥后，设备上的旧应用
无法被新包覆盖，用户必须卸载重装——那会连带删掉旧数据，
与「旧应用数据原地迁移」的目标直接冲突。

因此首个可覆盖升级的版本**必须**沿用旧密钥与旧口令。
口令明文在旧仓库里这件事本身是个安全问题，已记录在
`docs/tun-privilege-restart-issues.md` 之外的后续项里：
等旧应用停止更新（渠道冻结）后，再计划一次「强制换钥」的版本。

### 10.4 C3「APK 产物命名 + 发布流水线 + 同步到旧仓库 Release」→ **未做**

计划里的这一条**没有实现**。已完成的只是**构建与签名链路**
（`pnpm android:build` 产出可安装的已签名 APK / AAB）。

未做的部分：

- APK 文件名带 ABI 段（供旧应用更新器匹配）；
- GitHub Actions 出包（需要把签名密钥放进 CI secrets）；
- 把产物同步到旧安卓仓库的 Release（供旧应用用户升级）。

**这是本轮唯一明确未完成的子项目④条目**，留给维护者决定：
CI 出包需要先确定密钥托管方式与发布节奏，
不能在没有维护者确认的情况下擅自接入发布流水线。

### 10.5 命令数：88 → 89（桌面）/ 55 → 57（移动）

- 桌面端新增 1 条只读命令 `get_platform_capabilities`
  （前端按平台能力开关显隐功能，两端都要用，无法只挂移动端）；
  整合前的 88 条一条不少、一条不多，该差异已显式登记在命令基线文件里，
  守护测试会区分「有意新增」与「意外变化」。
- 移动端比计划多 2 条：`get_detailed_platform_info` 与 `toggle_ip_version`
  ——它们的实现本就是跨平台的，只是原先注册在桌面层，已下沉到共享层。

### 10.6 未做的验证

- **模拟器验证已完成**（Android 17 / x86_64，无头 AVD + adb）：
  安装 → 启动 → 授权 → 连接 → 状态 → 停止 全链路跑通，证据见
  `docs/mobile-unification-progress.md` 的「第七轮」。
  这一轮抓到并修了 3 个只在设备上暴露的 Critical：
  插件类路径重复、`app_data_dir` 取错父目录、新装时 `files/` 尚未创建。
  同时也确认了 `command.sock` 的实际路径就是 `filesDir/command.sock`
  （`gRPC GetVersion OK -> 1.14.4`）。
- **仍无法在本环境闭环的**：
  1. 真实订阅 / 公网下的代理效果——模拟器到公网 ICMP 不通
     （停掉 VPN 后同样 100% 丢包），只能确认「流量进入 tun0」；
  2. 长时间稳定性与系统回收后的重连；
  3. 旧应用真实数据（同一 `applicationId`）的原地迁移——需要旧版本数据样本。
- **iOS target 的完整编译**——需要 macOS 的 Xcode 工具链
  （C 依赖 `ring` / `objc2` 在 Windows 上无法交叉编译）。
  替代方案是静态边界守护（`scripts/mobile-platform-boundaries.test.mjs`），
  确保共享层不引用平台模块、iOS target 不会被安卓专属代码挡住。

### 10.7 门禁基线（收尾时）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **435 passed** |
| `cargo test -p singbox-core` | ✅ **188 passed**（含 4 组黄金样本） |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed**（CI 已加此步骤） |
| `cargo ndk -t arm64-v8a check` | ✅ |
| Kotlin `:app:compileUniversalDebugKotlin` | ✅ BUILD SUCCESSFUL |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **255 passed** / 22 files |
| `pnpm test:scripts` | ✅ **45 passed** |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |
| 命令集 | desktop **89** / mobile **57** |

### 10.8 实施后的复评与运行时修复

计划落地后共做了 6 轮独立复评（每轮都修完 Critical / Important 复跑门禁）。
复评发现的**Critical 都是「实现与计划对不上」的真 bug**，不是风格问题，已全部修完：

| 问题 | 影响 | 落点 |
| --- | --- | --- |
| 移动端配置没有 `tun` inbound | VPN 连上但不代理任何流量 | `PlatformProfile::requires_tun` + `ensure_tun_inbound` |
| Android `is_visible()` 恒 false | 启动即进 `/blank` 空白页，出不来 | 移动端跳过托盘检查 |
| 插件命令在主线程执行 + `future.get(30s)` | 重载时 ANR，超时后状态与事实相反 | 回调式 reload + 分离超时 |
| `startForeground()` 在守卫之后 | 重复点连接触发 FGS 超时杀进程 | 提到守卫之前 |
| 迟到的启动在断开后建 TUN | fd 泄漏 / 流量被导入无人读取的隧道 | 代次回滚 + `onDestroy` 兜底 |
| 跨语言字段命名不一致 | 参数被静默丢弃，内核永远起不动 | snake_case + `plugin_contract` 守护 |

逐条记录与验证证据见 `docs/mobile-unification-progress.md`。
