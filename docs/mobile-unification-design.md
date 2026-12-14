# 统一架构设计：共享核心 + Tauri 移动端（桌面 / 安卓）

**编写日期**：2026-12-11
**状态**：子项目①（共享核心抽取）已实施（分支 `refactor/shared-core`）；②③④ 依次进行
**对应仓库**：本仓库（桌面端）与 `xinggaoya/sing-box-windows-android`（衍生安卓端）
**后续文档**：`docs/mobile-unification-implementation-plan.md`（子项目①的分步计划；②③④ 各有一份，依次产出）

> 本文回答三个问题：**现在是什么样**、**整合后是什么样**、**哪些决定已经做了**。
> 文中标「默认选择」的条目是替项目维护者选的，评审时可以直接改。

---

## 1. 意图

桌面端和安卓端目前是两个独立实现：同一套业务（订阅解析、配置生成、内核控制、应用更新）在 Rust 和 Kotlin 里各写了一遍，内核每升一个版本、sing-box 每加一条约束，都要两边各改一次，而且已经出现两边行为不一致。

目标形态：**一套共享核心（Rust），两个平台壳（桌面 / 安卓）**。业务逻辑只写一处，平台差异收敛到明确的边界上；安卓端改用 Tauri 移动端目标，现有 Kotlin 应用在功能对齐后退役。

## 2. 目标 / 非目标 / 反目标

### 目标

1. 订阅解析、配置生成、规则与 DNS 语义、内核控制、更新检查这些逻辑**只有一份实现**，桌面与安卓共用。
2. 桌面行为**零变化**：88 个 Tauri 命令签名不变、黄金样本逐字段不变、前端除新增移动端外不改。
3. 安卓端由 Tauri 安卓目标承载：Vue 前端 + Rust 后端跑在安卓上，Kotlin 只保留系统要求的 VPN 层。
4. 老安卓用户可直接覆盖升级（沿用包名与签名），订阅与设置自动迁移。
5. 顺带修掉安卓端现有的功能缺口（缺 Reality/uTLS、hysteria1、anytls、端口跳跃；缺 `action: resolve`；`dns.rules` 写 `geoip-cn` 等）与本地化欠账（207 处中文硬编码）。

### 非目标

- **iOS**：不在本次范围。架构上留落点（平台 profile、移动插件目录结构），但不实现 NetworkExtension。
- **安卓「仅代理」模式**（不开 VPN、只暴露本地端口的系统级开关）：本次安卓端只做 VPN 模式；本地 mixed/socks 端口照常监听。
- **迁移 Kotlin 的 Compose 界面与设计系统**：由 Vue 前端取代，不移植。
- **Clash 订阅里的 proxy-groups / rules 转换**：安卓现有实现没有被界面使用，不补。
- **重构桌面内核进程管理**：现有 `kernel_service` 保持原样，只在它外面加一层薄门面。

### 反目标（做成了也算失败）

- 为了让安卓编过，在共享模块里到处撒 `#[cfg]`，把「共享」变成「到处分支」。
- 桌面在搬迁阶段出现任何可观察的行为变化。
- 内核控制长期保留两套实现（Rust 一套、Kotlin 一套）并存。

## 3. 已验证的约束与事实

### 3.1 两个仓库的现状

| 维度 | 桌面端（本仓库） | 安卓端（Kotlin） |
| --- | --- | --- |
| 形态 | Tauri 2（锁定 2.11.5）+ Vue 3 + Rust，单 crate | Kotlin 2.2 + Compose，单模块，libbox 1.14.4 |
| 规模 | Rust 生产代码 30,945 行 / 测试 6,644 行；前端 28,647 行（ts / vue / css / json 合计） | 主代码 13,532 行（其中 VPN 层与引擎宿主 1,241 行）；单元测试 118 个 |
| 接口 | 88 个命令；事件名以前端 `constants/events.ts` 为准 | 无跨语言接口，Compose 直调 |
| 内核接入 | 外置 sing-box 进程，官方 daemon gRPC（gRPC-Web 帧，HTTP/1.1） | 进程内 libbox，`CommandClient`（gomobile 绑定） |
| 内核版本 | 1.14.4（`scripts/fetch-kernel.mjs`） | 1.14.4（仓库内自建流水线，产物走 Git LFS） |
| 本地化 | 4 语言，763 个叶子 key，脚本校验对齐 | 无；207 处中文硬编码 |
| 应用标识 | `cn.moncn.singbox` | 包名 `cn.moncn.sing_box_windows`，minSdk 29 |

上游 sing-box 当前稳定版是 1.14.9，两端都停在 1.14.4——这正是「两处维护」的例子。

### 3.2 可行性验证（2026-12-11，本机）

用仓库外的一次性验证工程实跑，结论如下（工程已删除，两个仓库零改动）：

| 验证项 | 结果 |
| --- | --- |
| 依赖能否编过 Android | 通过。Tauri（含 `tray-icon`、`unstable`、`devtools` 特性）、reqwest、SQLx + SQLite、hyper、zip/tar、aes-gcm 等在 `aarch64-linux-android` 上全部编译链接 |
| 能否产出 APK | 通过。`tauri android init` + `android build` 在本机（NDK 27.2、JDK 21、SDK 35–37）跑通 |
| 能否运行 | 通过。装入 Android 17 模拟器后，Tauri IPC、HTTPS（rustls）、SQLite、`tokio::net::UnixStream` + hyper HTTP/2 握手均正常 |
| 16KB 页对齐 | 通过。NDK 27 需按官方文档加 `link-arg=-Wl,-z,max-page-size=16384`，之后 LOAD 段对齐为 0x4000 |
| 内核接入方式 | 上游源码确认：libbox 的 `CommandServer` 内嵌 `daemon.StartedService`，与桌面外置内核是**同一个服务类型**；监听 Unix socket（`command.sock`）或 `127.0.0.1:<port>`，仅原生 gRPC，没有桌面用的 gRPC-Web 桥 |
| 界面重建 | Activity 在存活进程内重建时，Rust 侧 `setup` 不会重跑，应用状态被复用 |
| 插件先例 | EasyTier 的 `tauri-plugin-vpnservice` 已在 Tauri 插件里承载 Android `VpnService` |

验证工程解析到的 Tauri 是 2.13.0（当前最新）。项目锁定在 2.11.5，需要在第一阶段升级。

### 3.3 必须遵守的既有约束

- **DOC SYNC GATE**：命令、事件、结构、构建脚本的改动都要同步文档。
- **黄金样本**：`testdata/config_golden/*.json` 是配置语义的护栏，搬迁阶段必须逐字段不变。
- **ts-rs 导出**：跨语言类型的唯一事实来源在 `src/types/generated/`，由 Rust 导出，不能手改。
- **前端禁止类型压制**，i18n 四语言 key 必须对齐。
- **sing-box 1.14 约束**（根 `AGENTS.md` NOTES）：`action: resolve`、`dns.rules` 不写 `geoip-cn`、`optimistic` 带显式窗口、`interrupt_exist_connections` 默认 `false`、直连 `http_clients` 不写 `detour` 等——这些知识的归属地就是共享核心。

## 4. 现状架构

```mermaid
flowchart LR
  subgraph D["桌面端 sing-box-windows"]
    direction TB
    DUI["Vue 前端<br/>stores / composables / services<br/>4 语言"] -->|invoke / event| DRS
    DRS["src-tauri 单 crate<br/>88 命令 / 19 事件"]
    DRS --> DP["订阅解析 parser.rs<br/>3004 行，纯函数"]
    DRS --> DC["配置生成 config_*<br/>intent / render / rules / patch"]
    DRS --> DA["gRPC-Web 客户端 singbox_api"]
    DRS --> DK["外置内核进程管理<br/>kernel_service / process"]
    DA --> K1["sing-box 进程<br/>官方 daemon gRPC"]
  end
  subgraph A["安卓端 sing-box-windows-android"]
    direction TB
    AUI["Compose 前端<br/>MVI，中文硬编码"] --> ARS["Kotlin 业务层 v2/*"]
    ARS --> AP["订阅解析<br/>SubscriptionRepository"]
    ARS --> AC["配置模板<br/>TemplateConfigBuilder"]
    ARS --> AA["libbox CommandClient 桥"]
    ARS --> AV["VpnService + libbox<br/>进程内"]
    AA --> K2["libbox 内核<br/>同一个 daemon 服务"]
  end
  DP -. 各自实现 .- AP
  DC -. 各自实现 .- AC
```

### 4.1 重复实现清单

| 逻辑 | 桌面（Rust） | 安卓（Kotlin） | 不一致要点 |
| --- | --- | --- | --- |
| 订阅 / URI / Clash 解析 | `subscription_service/parser.rs`，3004 行，无 Tauri 依赖 | `SubscriptionRepository.kt`（约 300 行）+ `TemplateConfigBuilder.mapProxy` + `ClashConverter.kt` | 桌面有 Reality/uTLS、hysteria1、anytls、snell、端口跳跃、枚举归一化；安卓没有，且会把 ssr 解析成内核不认的 `shadowsocksr`。安卓多 socks/http 的 Clash 映射 |
| 配置生成 / 路由 / DNS | `singbox/config_*`，生成与补丁共用 `ConfigIntent` | `TemplateConfigBuilder` + `ConfigSettingsApplier` + `ConfigDefaults` | 安卓缺 `action: resolve`、`dns.rules` 写 `geoip-cn`、`interrupt_exist_connections=true`、无 `http_clients` / optimistic / 假 DNS；规则集来源不同（SagerNet 对 MetaCubeX） |
| 配置格式迁移 | `settings_patch` 里零散清理 | `ConfigMigrator.kt`，376 行 | 互补：各覆盖对方没有的部分 |
| 内核控制 | `singbox_api`，2316 行，无 Tauri 依赖 | `v2/data/core`，约 1300 行 | 同一个 daemon API，两种传输 |
| 应用内更新 | `update_service.rs` | `v2/data/update/*` | Release 解析、版本比较、资产选择各写一遍 |
| 设置模型 | `AppConfig`，55 字段，SQLite | `AppSettings`，7 字段，SharedPreferences + JSON 文件 | 存储介质与字段集都不同 |
| 内核版本 | `fetch-kernel.mjs` | `update-libbox.sh` + 发布流水线 | 两处独立钉版 |
| 设计令牌 | `tokens.css` | `AppPalette` 等手工对齐一次 | 手工同步 |

### 4.2 真正的平台差异（不可共享，也不该硬合并）

| 能力 | 桌面 | 安卓 |
| --- | --- | --- |
| 内核载体 | 外置进程，可下载 / 换版本 / 守护重启 | 进程内 libbox，随应用打包，随应用升级 |
| 流量接管 | TUN（需提权）或系统代理 | `VpnService`（需用户授权），按应用放行/排除 |
| 系统集成 | 托盘、自启、单实例、窗口装饰、安装包更新 | 前台通知、网络变化监听、APK 安装 |
| 控制通道传输 | gRPC-Web / HTTP/1.1 / `127.0.0.1:<port>` | 原生 gRPC / HTTP/2 / Unix socket |

## 5. 方案对比

| | A. 单仓库三层 | B. 不拆 crate 直接出包 | C. 只抽核心，Kotlin 应用保留 |
| --- | --- | --- | --- |
| 做法 | 抽 `singbox-core` 与 `singbox-api` 两个 crate；`src-tauri` 分 `shared / desktop / mobile`；Kotlin 只剩 VPN 插件；前端单工程加移动外壳 | 在现有 `src-tauri` 里逐个加平台条件编过安卓 | Rust 核心编译成库，Kotlin 经 JNI 调用 |
| 共享逻辑 | 一份 | 名义上一份，实际靠条件分支切割 | 纯逻辑一份，编排与 UI 仍是两份 |
| 安卓功能缺口 | 随共享核心自动补齐 | 不变 | 纯逻辑部分补齐 |
| UI / i18n | 一份 | 一份 | 两份 |
| 主要代价 | 先做一轮纯搬迁重构，再打通安卓，周期最长 | 快，但欠的账原样留着，以后拆等于返工 | 永久双轨 |
| 适用 | 目标形态 | 只为验证可行性 | Tauri 移动端遇到硬阻塞时的退路 |

**选择：A。** 可行性已经验证，B 的唯一优势不再成立；C 放弃了统一前端的收益。

## 6. 整合后架构

```mermaid
flowchart TB
  FE["src/ Vue 前端（单工程）<br/>services · stores · composables · i18n · types<br/>DesktopShell / MobileShell · 能力开关"]
  subgraph APP["src-tauri（Tauri 应用壳，一个 crate）"]
    SH["shared/<br/>存储 · 订阅编排 · 后台任务 · 内核控制与事件中继 · 更新检查"]
    DT["desktop/<br/>进程内核 · 托盘 · 系统代理 · 提权 · 自启 · 窗口 · 安装包更新 · 内核下载"]
    MB["mobile/<br/>VPN 编排 · 内核状态 · APK 更新"]
  end
  subgraph CORE["crates/ 共享核心（Cargo workspace）"]
    SB["singbox-core<br/>订阅解析 · 配置生成/规则/补丁 · 平台 profile · 模型 · Release 解析"]
    API["singbox-api<br/>daemon gRPC 协议与类型 · 两种传输"]
  end
  VP["tauri-plugin-singbox-vpn（Kotlin）<br/>VpnService · PlatformInterface · libbox 引擎"]
  K1["sing-box 进程（桌面）"]
  K2["libbox 内核（安卓）"]
  FE -->|invoke / event，两端同一套契约| SH
  SH --> DT
  SH --> MB
  SH --> SB
  SH --> API
  API -->|gRPC-Web| K1
  API -->|gRPC / Unix socket| K2
  MB -->|插件命令| VP
  VP --> K2
```

### 6.1 目录结构

```text
.
├── Cargo.toml                          # workspace：crates/* + src-tauri
├── .cargo/config.toml                  # target 目录保持 src-tauri/target；Android 16KB 对齐参数
├── crates/
│   ├── singbox-core/                   # 共享核心：纯逻辑，不依赖 tauri / sqlx / reqwest
│   │   └── src/
│   │       ├── subscription/           #   订阅解析（URI / Clash / JSON / base64、枚举归一化）
│   │       ├── config/                 #   intent / render / rules / patch / ownership / schema
│   │       ├── profile.rs              #   PlatformProfile（desktop / android）
│   │       ├── migrate.rs              #   配置格式迁移（合并两端的清理逻辑）
│   │       ├── release.rs              #   GitHub Release 解析 / 版本比较 / 资产选择
│   │       └── model/                  #   AppConfig / Subscription / CustomRule / MobileConfig
│   ├── singbox-api/                    # daemon gRPC 协议层
│   │   └── src/
│   │       ├── proto.rs  types.rs      #   编解码与类型（ts-rs 仍导出到 src/types/generated）
│   │       ├── client.rs               #   ApiClientHandle，与传输无关
│   │       └── transport/              #   grpc_web（桌面）/ grpc_h2_socket（安卓）
│   └── tauri-plugin-singbox-vpn/       # Kotlin 移动插件
│       ├── src/                        #   Rust facade：desktop.rs 占位、mobile.rs 调 Kotlin
│       └── android/                    #   VpnService、PlatformInterface、libbox 引擎宿主
├── src-tauri/
│   ├── tauri.conf.json  tauri.macos.conf.json  tauri.android.conf.json
│   ├── capabilities/{default,desktop,mobile}.json
│   ├── gen/android/                    # tauri android init 生成，纳入版本管理
│   └── src/
│       ├── lib.rs                      # 入口：共享插件 + 平台分支（插件 / setup / 命令表）
│       ├── shared/                     # 两端共用
│       ├── desktop/                    # 桌面专属
│       ├── mobile/                     # 安卓专属
│       └── utils/                      # 通用工具（按文件归属拆分）
└── src/                                # Vue 前端
    ├── platform/                       # runtime.ts（是否移动端）/ capabilities.ts（能力开关）
    ├── shells/                         # DesktopShell.vue / MobileShell.vue
    └── views/mobile/                   # 移动专属布局
```

## 7. 已经做了的决定

以下每一项都是**默认选择**，理由随附；评审时可以推翻。

### D1. 共享核心拆成两个 crate，不拆更细

`singbox-core` 放业务逻辑（订阅解析、配置生成、模型），保持零 IO 依赖，方便用纯函数测试；`singbox-api` 放 daemon gRPC 的协议与传输，因为它必须接触网络。不再按「订阅」「配置」「规则」拆更多 crate——当前规模下只会增加样板。

搬迁时需要解开的耦合点共 6 处，都是把「摸盘 / 起进程 / 定路径」改成「调用方注入」：

| 位置 | 现状 | 改成 |
| --- | --- | --- |
| `config_validator.rs` | 起 `sing-box check` 子进程、写盘，且反向依赖 `subscription_service::helpers` | 校验抽象成 `ConfigValidator` trait；桌面实现（子进程 + 原子写盘）留在 `src-tauri`，安卓实现是空操作——真正的校验由插件在启动 VPN 前调 libbox 的 `checkConfig` 完成，错误原样回传 |
| `config_generator.rs` 的规则集缓存目录 | 直接取 `rule_set_cache_service::cache_dir()` | 由调用方传入缓存目录 |
| `common.rs` 的日志输出路径 | 经 `constants::paths` 探测工作目录 | 由 `PlatformProfile` 提供 |
| `config_render.rs` / `config_intent.rs` → `tun_profile` | `tun_profile` 带平台相关的 `interface_name` | `tun_profile` 随迁进核心，平台值由 profile 给 |
| `AppConfig` 所在的 `storage/state_model.rs` | 与 sqlx 存储服务同模块 | 模型层随迁，存储服务留在 `src-tauri` |
| `state_model.rs` → `utils/proxy_util::DEFAULT_BYPASS_LIST` | 模型层引用了桌面专属模块（系统代理注册表操作）里的常量 | 常量随迁到核心，桌面侧改为从核心引用 |
| `utils/app_util.rs` 的 `get_work_dir_sync()` | 按操作系统拼路径；Android 会落到兜底分支（缓存目录或 `/tmp`，不可持久化） | 引入 `AppPaths`（数据根 / 配置目录 / 日志目录 / 内核路径），桌面取现值，安卓取应用私有文件目录；旧应用的数据也在那里，这是一次性迁移可行的前提。这一处在子项目②开始时落地，其余 5 处在①完成 |

#### ① 完成后的遗留：`shared/` → `desktop/` 的 18 处依赖（② 的前置解耦点）

①把两端共用的业务代码搬进了 `src-tauri/src/shared/`，但该层**仍引用 `crate::desktop::*`**
（18 处 / 9 个文件），分三类：

| 位置 | 引用 | 性质 |
| --- | --- | --- |
| `system/config_service.rs` | `desktop::gen_paths` | 路径注入 |
| `storage/enhanced_storage_service.rs` | `desktop::gen_paths`、`desktop::kernel_auto_manage` | 路径注入 / 内核自动管理 |
| `subscription/subscription_service.rs` | `desktop::gen_paths`、`desktop::inbound_writer`、`desktop::kernel_auto_manage` | 路径注入 / 写 inbound / 内核自动管理 |
| `subscription/subscription_service/helpers.rs` | `desktop::inbound_writer::ProxyRuntimeState` | 写 inbound |
| `system/backup_service.rs` | `desktop::kernel_auto_manage` | 内核自动管理 |
| `system/background_tasks.rs` | `desktop::kernel_service::status`、`desktop::system::update_service` | 内核健康 / 应用内更新 |
| `proxy_service/status.rs` | `desktop::kernel_service::{PROCESS_MANAGER,health,state,installation}`、`desktop::platform::{is_process_running,get_kernel_executable_name}` | 内核进程状态 |
| `config_validator.rs` | `desktop::platform::configure_std_command` | **起子进程校验**（Windows 专属） |
| `subscription/subscription_service/parser_kernel_check.tests.rs` | `desktop::platform::configure_std_command` | 同上（仅测试） |

**② 开工前必须解耦**，否则安卓目标会连带编译 `desktop/`（托盘 / 窗口装饰 / 外置内核 / 提权 /
Windows 平台扫描），与 D10「依赖按平台拆分」冲突。改造方向：抽成 trait，由各平台壳注入实现。

#### ② 已完成：18 处依赖全部解耦，`shared/` 对 `desktop/` 零引用

解耦分三条路径，**没有新增条件编译**：

**1. 纯判定逻辑下沉（平台无关，直接搬家）**

| 原位置 | 新位置 | 理由 |
| --- | --- | --- |
| `desktop/gen_paths.rs` | `shared/system/gen_paths.rs` | 只依赖 `constants::paths` + `rule_set_cache_service` |
| `desktop/platform::configure_std_command` | `shared/utils/process_util.rs` | 「起子进程别弹黑窗」是跨平台需求，安卓端同样要起 `sing-box check` |
| `desktop/kernel_service/health.rs` | `shared/system/kernel_health.rs` | 存活判定只依赖 tokio + std |
| `desktop/kernel_service/installation.rs` | `shared/system/kernel_installation.rs` | 安装态只依赖文件与数据库 |
| `desktop/kernel_service/state.rs` | `shared/system/kernel_state.rs` | 状态机只依赖 serde + `singbox_core` |
| `desktop/kernel_service/versioning.rs` 的版本提取 | `shared/system/kernel_version.rs` | 纯函数 |
| `desktop/inbound_writer.rs` 的生成与写盘部分 | `shared/system/proxy_runtime.rs` | 「怎么生成 inbound」平台无关 |

**2. trait 注入（需要宿主能力的动作）**

| trait | 职责 | 桌面实现 | 安卓实现（②） |
| --- | --- | --- | --- |
| `shared/system/kernel_runtime.rs` → `KernelRuntime` | 内核怎么跑：健康快照 / 安装态 / 自动管理 | `desktop/kernel_runtime.rs`（外置进程 + 端口探测 + 进程扫描） | 进程内 libbox |
| `shared/system/os_proxy.rs` → `OsProxyController` | 系统代理怎么开关 | `desktop/inbound_writer.rs`（Windows 注册表 / macOS 网络设置） | 空实现（VPN 接管全部流量） |

实现由平台壳在 `setup` 里 `app.manage(...)` 注册，共享层通过
`app.try_state::<SharedKernelRuntime>()` 取用——**取不到时给出明确错误而不是静默降级**。

**3. 整块移到桌面层（安卓不适用）**

| 原位置 | 新位置 | 理由 |
| --- | --- | --- |
| `shared/system/background_tasks.rs` | `desktop/system/background_tasks.rs` | 应用内更新（安卓走应用商店）+ 外置进程健康巡检 |

**结果**：`grep -rn "crate::desktop::" src-tauri/src/shared/` → **0 处**。
共享层与桌面层之间只剩三条**受控**通道：`GenPaths` / `PlatformProfile` 参数、
两个 trait、以及 `singbox_core` / `singbox_api` 两个 crate。

> 注：真正**平台中立**的部分是 `crates/singbox-core`（纯逻辑）与 `crates/singbox-api`
> （协议层 + 可替换传输层）——这两个 crate 已由**仓库外的独立 crate** 实测可复用。
> `src-tauri/src/shared/` 带 `tauri`/`sqlx`，只能在**本仓库内**被安卓层复用。

### D2. `AppConfig` 保持扁平不变，安卓专属设置另设 `MobileConfig`

55 个字段原样保留，桌面专属字段（托盘、自启、系统代理）在安卓上存在但不生效。安卓独有的设置（按应用放行/排除列表等）放进独立的 `MobileConfig`，存 `generic_config` 表并经 ts-rs 导出。这样数据库行、前端 `appConfigSchema.ts`、黄金样本全都不用动。

### D3. 平台差异用 `PlatformProfile` 参数化，而不是条件编译

桌面 profile 必须复现当前行为（由黄金样本锁定）。安卓 profile 只描述**真正的平台必要差异**和**默认值差异**：

| 参数 | 桌面 | 安卓 | 性质 |
| --- | --- | --- | --- |
| 是否写 `services: [api]` | 写（外置内核需要） | 不写（libbox 自带命令服务） | 平台必要 |
| 是否**强制**有 `tun` inbound | 按用户设置 | **必须有**（没有 TUN 就没有任何流量入口） | 平台必要 |
| 日志输出 | 写文件 | 不写文件（走命令通道） | 平台必要 |
| TUN 的 `interface_name` | 写（macOS 例外） | 不写，TUN 由 `VpnService` 提供 | 平台必要 |
| TUN 栈 | 按设置 | 必须是 gvisor（system 栈在安卓上 TCP 全部超时） | 平台必要 |
| TUN 的 `dns_address` | 按 `tun_dns_mode` | 不写，DNS 地址由 `VpnService` 下发 | 平台必要 |
| TUN 的 `platform.http_proxy` | 不写 | 写 `enabled: true`（沿用现有安卓行为） | 默认值 |
| TUN 地址 / MTU 默认值 | 现有默认 | `172.18.0.1/30`、9000 | 默认值 |
| mixed / socks 监听 | 按设置 | 本地回环 | 默认值 |
| `urltest.interrupt_exist_connections` | `false` | `true`（沿用现有安卓行为） | 默认值 |
| 默认启用的业务分组 | 现有 5 组 | 现有 8 组（含 Apple / Microsoft / GitHub） | 默认值 |
| 配置校验方式 | 落盘前 `sing-box check` | 落盘时不校验，由插件在启动 VPN 前执行 `checkConfig` | 平台必要 |

其余一律跟随桌面语义：`action: resolve`、`dns.rules` 不写 `geoip-cn`、`http_clients`、optimistic DNS、路由 `final` 的模型。安卓因此会修正现有的几处错误。

**规则集来源**：默认统一到桌面在用的 SagerNet 源（有本地缓存预热链路）。安卓现有分组在共享清单里全部保留，只是数据源改变。

### D4. 内核控制只有一份实现，差异只在传输层

`singbox_api` 现有的 `proto.rs` / `types.rs` / `client.rs` 是与传输无关的，只有建连部分是 reqwest 专属。抽出 `GrpcTransport` trait（一元调用 + 服务端流），提供两个实现：

- **桌面**：现有 gRPC-Web / HTTP/1.1，代码原样搬入。
- **安卓**：hyper HTTP/2 握手 + `tokio::net::UnixStream`，连 libbox 的 `command.sock`。验证工程已确认这套 API 在 Android 上可编译可运行。

于是 `grpc_bridge.rs`（选节点、测速、分组、连接、日志）和 `event.rs`（5 条 gRPC 订阅转 Tauri 事件）在两端是同一份代码，只有「怎么拿到 `ApiClient`」不同。

**退路**：如果真机上 Rust 连不上 libbox 的命令通道，改用 Kotlin 现有的 `CommandClient` 桥接（经 JNI 回调 Rust）。`GrpcTransport` 接口不变，只多一个实现。

**顺序与验收**：② 的第一个技术里程碑就是命令通道验证——Rust 连上 `<basePath>/command.sock`，完成 `GetVersion` 与一条 `SubscribeStatus`。`basePath` 由 Rust 侧决定并传给插件，两端不各自推导。Unix socket 打不通时先试同一条传输的 TCP 端口形态（配 `x-command-secret`），再不通才退到 Kotlin 桥接。

### D5. Kotlin 只保留 VPN 层，原样迁入 Tauri 移动插件

| 去向 | 内容 |
| --- | --- |
| **迁入插件（约 1241 行，基本原样）** | `vpn/*`：`AppVpnService`、`PlatformInterfaceBridge`、`VpnController`、`TunAddressPlan`、`LocalResolver`、`DefaultNetworkMonitor`、`VpnDefaults`、`VpnStateStore`、`NetworkCompat`；引擎宿主：`SingBoxEngine`、`LibboxBootstrap`、`CoreServerCallbacks` |
| **迁入共享核心** | 安卓 profile 的默认值；Clash 的 socks/http 映射；订阅 URL 归一化；Release 资产的 ABI 解析 |
| **删除（由共享核心或 Vue 取代）** | `v2/data/config/*`、`v2/data/subscription`、`v2/data/nodes`、`v2/data/update/*`、`v2/data/core` 的命令通道部分、`v2/feature/*`、`v2/app`、`v2/core`、`ui/*` |

插件对 Rust 暴露的命令：`prepareVpn`（请求授权）、`startVpn`（传配置路径与按应用规则，内部 `StartOrReloadService`）、`stopVpn`、`getVpnStatus`、`installApk`。插件经 JNI 把 VPN 状态变化回调给 Rust，Rust 统一转成现有的 `kernel-*` 事件。

**进程被回收后的自恢复**：插件在启动时把配置路径与选项写入 SharedPreferences。系统因内存回收杀掉进程后会以粘性方式重启 VPN 服务，此时 Kotlin 自己拉起 libbox；Rust 下次初始化时先查询插件状态并尝试连接 `command.sock`，连上就直接接管（对应桌面的「启动恢复」）。

### D6. 前端单工程，共用逻辑层，按能力开关裁剪

- `src/platform/runtime.ts`：`isMobile`（`@tauri-apps/plugin-os` 的 `platform()`）。
- `src/platform/capabilities.ts`：托盘、系统代理、提权、内核下载、自启、窗口装饰 = 仅桌面；按应用代理、APK 更新 = 仅安卓。设置页按它过滤分组，`services/` 按它拦截不该发出的调用。
- 外壳：桌面沿用现有 `MainLayout`；移动端新增 `MobileShell`（底部 Tab：首页 / 代理 / 订阅 / 设置；日志 / 连接 / 出站 / 规则为二级页），处理安全区与触控目标。
- 页面：首页、代理、订阅做移动专属布局（复用同一批 store 与组合式函数）；其余页面复用现有视图，做移动适配（hover 交互改为点击、宽表在窄屏转卡片）。
- 启动链：`useAppBootstrap` 里托盘与窗口相关步骤只在桌面执行。
- 所有新文案进 4 个语言包。

### D7. 命令与事件契约

前端调用方式两端一致。现有 88 个命令按去向分为三类（合计 88）：

| 类别 | 数量 | 命令 | 安卓上的处理 |
| --- | --- | --- | --- |
| 两端共用，实现也共用 | 51 | `db_*`（14）、gRPC 桥（15，含 `kernel_get_status_enhanced_v2`、`network_quality_test`、`probe_service_status`）、订阅（8）、自定义规则（5）、`get_route_rules`、备份导入导出（2）、`toggle_ip_version`、`update_singbox_ports`、`check_network_connectivity`、`wait_for_network_ready`、`get_platform_info`、`get_detailed_platform_info` | 原样可用 |
| 两端共用，平台各自实现 | 14 | `kernel_start_enhanced`、`kernel_stop_enhanced`、`kernel_restart_fast`、`kernel_check_health`、`kernel_auto_manage`、`apply_proxy_settings`、`is_kernel_running`、`check_kernel_version`、`get_kernel_installation`、`get_system_uptime`、`set_tun_proxy`、`check_update`、`download_update`、`download_and_install_update` | 签名不变；实现换成 VPN 服务 / 内置内核 / APK 安装 |
| 桌面专属 | 23 | 托盘（8）、`get_window_control_mode`、`check_admin`、`restart_as_admin`、sudo（3）、`open_devtools`、内核下载 / 导入 / 版本（5：`download_kernel`、`pick_kernel_import_file`、`import_kernel_executable`、`get_latest_kernel_version_cmd`、`get_kernel_releases_cmd`）、`set_system_proxy`、`set_manual_proxy`、`get_api_token` | 不注册，前端按能力开关隐藏 |

另有少量安卓新增命令：VPN 授权与状态、按应用规则、安装 APK。

事件名不变：`traffic-data`、`memory-data`、`groups-data`、`connections-data`、`log-data`、`kernel-*` 等。

### D8. 安卓沿用现有包名与签名，支持覆盖升级（默认选择）

- 安卓包名通过 Gradle 的 `applicationId` 保持为 `cn.moncn.sing_box_windows`（桌面保持 `cn.moncn.singbox`）。Tauri 没有独立的 `applicationId` 配置项，而 `identifier` 又不允许下划线，因此改用「`identifier`/`namespace` 用 `cn.moncn.singbox` + `applicationId` 用旧包名」的方式——Android 允许两者不同。补丁由 `scripts/setup-android-project.mjs` 固化，`android init` 后重跑即可。签名沿用 Kotlin 仓库的 `release.jks`。
- 安卓跟随桌面的版本线（共用 `tauri.conf.json` 里的 `version`），`versionCode` 用 Tauri 的默认公式（2.6.0 → 2,006,000），必须大于旧应用的最后一个值（当前 Kotlin 版本是 6）。`minSdkVersion` 设为 29，与旧应用一致。
- **旧应用只检查安卓仓库的 `releases/latest`**，且只认已转正的版本。所以签名 APK 必须同步发布到安卓仓库的 Release（同一个 tag），资产名要带 ABI 段（如 `app-arm64-v8a-release-v2.6.0.apk`）——旧应用的更新器按 `-<abi>-` 匹配资产。这样老用户在旧应用里点更新，拿到的就是 Tauri 版。
- 安卓仓库因此不归档：代码冻结，只保留为旧应用的更新渠道（README 标注已迁移）。
- 首次启动时做一次性迁移：读取旧应用的 `subscriptions.json` 与 SharedPreferences，写入 SQLite。

> ⚠️ 需要维护者知情：Kotlin 仓库把签名密钥文件和口令公开提交了。沿用这套签名等于接受「任何人都能签出可覆盖安装的包」。如不能接受，改为「新包名 + 新签名」，代价是老用户需卸载重装（设置通过导出/导入迁移）。

**实现方式（Tauri 2.13 的硬约束）**：Tauri 的 `identifier` **不允许下划线**，
而旧安卓应用的包名 `cn.moncn.sing_box_windows` 含下划线。Android 允许
`namespace`（源码包名）与 `applicationId`（安装包名）不同，因此：

| 项 | 取值 | 说明 |
| --- | --- | --- |
| `identifier` / `namespace` | `cn.moncn.singbox` | Tauri 要求；Kotlin 源码包路径跟随 |
| `applicationId` | `cn.moncn.sing_box_windows` | **保持旧包名** → 覆盖升级 + 旧数据原地保留 |

> 踩坑记录：最初把 identifier 直接设成旧包名，构建被 Tauri 的标识符校验拦下
> （`must contain only alphanumeric characters, hyphens, and periods`）。


### D9. 内核与 libbox 的版本收敛到一处

- 新增 `scripts/fetch-libbox.mjs`，与 `fetch-kernel.mjs` 共用同一个版本解析（默认最新稳定版），下载 `libbox.aar` 到插件的 `android/libs/`（gitignore）。
- libbox 的构建脚本从 Kotlin 仓库迁入（它调用的就是上游自带的 `cmd/internal/build_libbox`），由一个独立的工作流产出 AAR 并发布到本仓库的 `libbox-v<版本>` Release。
- 迁移期间两个脚本都显式钉在 1.14.4（`fetch-kernel.mjs` 的 stable 轨道现在会解析到 1.14.9），保证「只搬家、不换内核」；升到 1.14.9 作为之后的独立步骤（按既有约定先用真实二进制跑 `sing-box check`），之后才启用「默认最新稳定版」。

### D10. Tauri 升到 2.13，依赖按平台拆分

| 依赖 | 处理 |
| --- |---|
| `autostart` / `single-instance` / `window-state` / `websocket` / `web-dev-bridge` / `rfd` | 只在非 Android 目标声明；`lib.rs` 的注册随之加平台条件 |
| `reqwest` | 桌面保持 `native-tls-vendored`；Android 用 `rustls-tls-webpki-roots` |
| `sqlx` | 桌面保持 `runtime-tokio-native-tls`；Android 用 `runtime-tokio` + `tls-none`（SQLite 用不到 TLS） |
| `tokio-tungstenite`、`core-foundation`、`security-framework` | 代码中零引用，直接删除 |
| `tray-icon` 等 Tauri 特性 | Tauri 自身已按目标隔离，无需处理 |
| `tauri-plugin-os` | 两端都需要（前端靠它判断平台） |
| Android 链接参数 | 16KB 对齐参数写入 `.cargo/config.toml` |

已知差异：Android 上 TLS 信任内置的 Mozilla 根证书，用户自装的 CA 不再生效。

### D11. 分四个子项目按顺序推进

| 序 | 子项目 | 内容 | 出口条件 |
| --- | --- | --- | --- |
| ① | 抽共享核心 | Tauri 升到 2.13（单独提交：Rust crate、CLI、JS API 三处同步，MSRV 1.88 → 1.94）；建 workspace；两个 crate；解前 5 处耦合点；`src-tauri` 分出 `shared / desktop` 两层 | 全部门禁通过；黄金样本逐字段不变；88 个命令签名不变 |
| ② | 安卓打通 | 双入口与依赖拆分；`gen/android`；Kotlin 插件与 libbox 供应链；socket 传输；VPN 编排与冷启动附着 | 模拟器/真机上「能装、能授权、能连、能选节点、能导订阅」，命令通道验证通过 |
| ③ | 移动端界面 | 能力层；移动外壳；移动专属页面；设置页；i18n | 四语言对齐；移动端可完成全部日常操作 |
| ④ | 发布与切换 | 安卓 CI 与签名；更新链路与资产命名；同步发布到安卓仓库；旧数据迁移；Kotlin 仓库冻结；文档 | 发布一个可覆盖升级的版本，并在旧应用里验证「检查更新 → 安装 → 数据保留」；Kotlin 仓库代码冻结 |

**规模**：按单人粗估约 17–23 人日（① 4–5、② 5–7、③ 6–8、④ 2–3），不确定性主要在 ②。①是纯搬迁，每一步可独立回退。

## 8. 风险与退路

| 风险 | 影响 | 退路 |
| --- | --- | --- |
| Rust 连不上 libbox 的命令通道 | 安卓拿不到分组 / 状态 / 日志 | D4 的备选：Kotlin `CommandClient` 桥接 |
| 模式切换（`SetClashMode`）在安卓的命令通道上不可用（Kotlin 版曾报 invalid argument） | 首页模式切换失效 | 改为写配置 + `ReloadService`（Kotlin 版现有的做法） |
| 「界面被划掉、进程由 VPN 服务保活、再次打开」时 Rust 侧重复初始化 | 后台任务重复、事件重复 | 共享服务做成进程级单例（`OnceLock`），不挂在 Tauri 托管状态上；在 ② 里用真机验证 |
| 数据目录在安卓落错位置（现状 `get_work_dir_sync` 的兜底分支指向缓存目录） | 配置被系统清理、旧数据读不到 | D1 的 `AppPaths` 注入；② 里首台真机上先验证路径 |
| WebView 体验与旧设备上的 System WebView 版本 | 页面渲染异常或卡顿 | 前端构建 target 与 WebView 下限对齐；Kotlin 仓库在 Tauri 版稳定前保持可发布 |
| 搬迁过程中桌面回归 | 已发布功能受损 | ① 里搬迁与行为修改分开提交；黄金样本 + 全部门禁 |
| 覆盖升级失败（签名或 versionCode 不匹配） | 老用户无法升级 | 发布前用旧版本真机验证；失败则退到「新包名 + 导出/导入迁移」 |

## 9. 留给实施计划的

- 逐文件的搬迁清单与提交切分（搬迁提交不含逻辑修改）。
- `GrpcTransport` 的具体接口形状、订阅关闭语义在两种传输下的实现。
- `PlatformProfile` 的字段定义顺序与测试矩阵（桌面 golden 不变 + 安卓 profile 的 `checkConfig` 校验）。
- 插件 Kotlin 代码的包名迁移、Gradle 配置（Kotlin / AGP 版本与 libbox 的兼容）、ProGuard 规则。
- 移动外壳与移动页面的具体布局、断点与触控细节。
- libbox 构建工作流的具体步骤；安卓发布 job 的矩阵与签名注入方式。
- 一次性数据迁移的字段映射。
- 文档同步清单（各层 `AGENTS.md`、`CHANGELOG.md`、`development.md`、`release-playbook.md`）。

## 10. 待维护者确认

1. **D8 包名与签名**：沿用现有包名和已公开的签名密钥，还是换新包名和新签名？
2. **D3 规则集来源**：安卓端从 MetaCubeX 切到 SagerNet 是否可以接受？
3. **Kotlin 仓库去向**：Tauri 安卓版发布首个稳定版后代码冻结，只保留为旧应用的更新渠道（见 D8）。


> **iOS 等后续平台的落点**：见 [`docs/mobile-platform-extension.md`](mobile-platform-extension.md)。
> 核心结论：`crates/singbox-core`、`crates/singbox-api`、`src-tauri/src/shared` 三层
> **零改动可复用**；平台壳只需新增一个 `mobile/ios.rs` + Swift 侧 VPN 扩展。
> 文档里列出了 iOS 特有的三个约束（App Group 共享容器、扩展进程启动延迟、
> 后台保活）与五个必须先解决的问题。
