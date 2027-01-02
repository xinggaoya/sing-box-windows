# PROJECT KNOWLEDGE BASE

**Updated:** 2027-01-02T00:00:00+08:00  
**Commit:** 4b7e697  
**Branch:** master

## OVERVIEW

跨平台多内核图形客户端（Windows x64/ARM64、Linux、macOS、Android）；桌面端支持 sing-box / Mihomo 双内核，移动端固定 sing-box（进程内 libbox）。
前端为 Vue 3 + TypeScript，后端为 Tauri 2 + Rust；前后端通过 Tauri command + event 双通道通信。
桌面端内核交互按活跃内核分派：sing-box 使用 1.14+ 官方 gRPC API（`type: "api"`，gRPC-Web 帧），Mihomo 使用 Clash REST/WS（`external-controller`）；sing-box 的 `experimental.clash_api` 兼容层已彻底移除。

## STRUCTURE

```
./
├── crates/              # Cargo workspace 成员（与桌面/移动端共用的共享核心 + 平台辅助进程）
│   ├── kernel-contract/ # 多内核契约：KernelKind / 能力矩阵 / 目录与安装态类型 / 内核静态元数据（版本参数、启动参数、发布资产命名等；ts-rs 导出）
│   ├── mihomo-core/     # Mihomo 原生配置：Clash YAML 运行时叠加 + sing-box JSON → YAML 兼容回退编译
│   ├── singbox-core/    # 纯逻辑：模型 / TUN profile / 配置生成 / 订阅解析（禁 tauri、sqlx）
│   ├── singbox-api/     # gRPC 协议层：daemon 协议编解码 + 可替换传输层（GrpcTransport trait）
│   └── singbox-macos-helper/ # macOS TUN 的 root LaunchDaemon helper（Unix socket 租约）
├── scripts/             # 内核下载 fetch-kernel、tauri wrapper、目标矩阵、i18n 校验、国家码生成
│                       # + 安卓工程初始化 setup-android-project、libbox 构建 build-android-libbox
│                       # + 门禁守护（tauri-commands 命令名基线 / ci-workspace CI 配置 / verify-core-tests 共享核心结果）
├── src-tauri/           # Rust 后端 + Tauri 打包
│   └── src/
│       ├── shared/          # 桌面与安卓共用层（storage/subscription/proxy_service/system/utils）
│       ├── desktop/         # 桌面专属层（kernel_service/tray/platform/process/system/utils）
│       ├── mobile/          # 移动端层（commands 跨平台门面 / android 安卓实现 / legacy_migration 旧数据迁移）
│       ├── constants/       # 应用常量
│       ├── lib.rs           # 命令注册入口（桌面 90 个 / 移动端 57 个）
│       └── main.rs          # 进程入口（逻辑薄）
│   └── mobile/             # 安卓手写源码的事实来源（Kotlin + AndroidManifest）
│                          # setup-android-project.mjs 把它注入 gen/android/（gen/ 是 Tauri 生成物，init 会重建）
├── docs/                # 开发文档（development / i18n / release-playbook / automation / CHANGELOG
│                       # / brand-assets / multi-kernel-architecture / mobile-platform-extension）
├── plugins/             # 独立仓库的插件源码占位（gitignore），如浏览器调试桥
└── .github/workflows/   # ci.yml（质量门禁）+ release.yml / promote-release.yml（两阶段发布）
```

## DOC SYNC GATE（提交前文档门禁）

> **规则：提交前若本次改动涉及功能变更、行为调整、接口/命令增删、结构或流程变化，必须先按需更新对应文档，再提交。**

提交前用 `git diff --stat` 扫一遍改动范围，按下表对照：

| 变更类型                        | 必须同步的文档                                                                             |
| ------------------------------- | ------------------------------------------------------------------------------------------ |
| 新增/修改 Tauri 命令、事件名、gRPC 接口 | 对应层级 AGENTS.md（根 / `src/` / `src/stores/` / `src-tauri/` / `crates/singbox-core/` / `crates/singbox-api/`）；涉及通信架构时加 `docs/development.md`     |
| 内核版本 / sing-box API 协议变化 | `crates/singbox-api/AGENTS.md`、`src/AGENTS.md` 与 `src-tauri/AGENTS.md` 的 NOTES          |
| 用户可见功能变化（含 fix）       | `docs/CHANGELOG.md` 的 `[未发布]` 段                                                       |
| 构建脚本、依赖、npm scripts、CI  | 根 AGENTS.md 的 COMMANDS 段；发布相关加 `docs/release-playbook.md`                         |
| 品牌图形 / Logo / 各平台图标 / 托盘图标 | `docs/brand-assets.md`（构图与平台约定）+ 根 AGENTS.md 的 NOTES                            |
| 目录结构、模块职责、启动链调整   | 对应层级 AGENTS.md 的 STRUCTURE / CODE MAP / WHERE TO LOOK                                 |
| 移动端平台新增 / 边界调整        | `docs/mobile-platform-extension.md`（iOS 落点）+ `scripts/mobile-platform-boundaries.test.mjs` |
| i18n 新增语言或键结构调整        | `docs/i18n.md`                                                                             |

纯 fix 且不改变行为/接口时可不改结构文档，但仍建议补 CHANGELOG `[未发布]` 条目。

## WHERE TO LOOK

| Task                 | Location                                          | Notes                                    |
| -------------------- | ------------------------------------------------- | ---------------------------------------- |
| 前端启动链路         | `src/main.ts`, `src/boot/useAppBootstrap.ts`      | 初始化顺序与事件桥都在这里               |
| 前端调用后端         | `src/services/invoke-client.ts`                   | 统一入口（端口注入+数据恢复等待）        |
| 前端事件消费         | `src/services/event-service.ts` + `src/constants/events.ts` | 事件名常量约 28 个；统一精确退订 |
| 应用配置字段         | `src/stores/app/composables/appConfigSchema.ts`     | 54 个字段的单一事实来源；load/save/watch 全自动生成 |
| TUN 切换状态机       | `src/composables/useTunToggle.ts`                    | 置位→应用→重启→失败回滚（含运行态恢复）；含 sudo 重试与提权 |
| 提权状态判定（后端） | `src-tauri/src/desktop/system/elevation/`                | Windows 读进程 token 判定提权；Unix 查 UID |
| 排序/分组列表        | `src/composables/useSortableGroupedList.ts`          | 日志页与连接页共用 |
| 内核错误归因         | `src/utils/kernel-errors.ts`                         | sudo 错误码识别 + 权限不足识别 + 失败文案三级回退 |
| store 初始化守卫     | `src/utils/store-init.ts`                             | `flushWatchers()` 取代 setTimeout 赌调度 |
| 路由与托盘空白页     | `src/router/index.ts`, `src/views/BlankView.vue`  | `/blank` 是非标准但关键路径              |
| 语言切换生效链路     | `src/stores/app/LocaleStore.ts`                    | `currentLocale` 必须同步到 `i18n.global.locale`，否则 store/service 层的 `i18n.global.t` 停在初始语言 |
| sing-box gRPC API 客户端 | `crates/singbox-api/`                            | 替代 sing-box `experimental.clash_api`；含传输层抽象与 API 版本能力判断（v1.14.13/API 4 → v1.15-beta/API 7）；方法覆盖与协议约束见 `crates/singbox-api/AGENTS.md` |
| 连接事件聚合         | `src-tauri/src/shared/proxy_service/connection_state.rs` | `SubscribeConnections` 增量事件 → 活跃连接快照；映射 `chainList`/`processInfo`/端口/入站字段，带单测 |
| 多内核契约 / 能力矩阵 | `crates/kernel-contract/`                        | `KernelKind`（含 `parse_strict`、`index`、版本/启动参数、内嵌版本文件名、发布资产命名、可执行文件识别、导入特征词）、`KernelCapabilities`、目录/安装态类型；新增内核先改这里 |
| 内核适配器 / 控制面分派 | `src-tauri/src/shared/proxy_service/adapter.rs` + `kernels/` | `KernelAdapter` 契约（控制面/诊断/路由规则/当前配置/启动钩子/配置校验/自愈 L2）；`kernels/{singbox,mihomo}/` 各一个实现，`adapter_for` 为穷尽 `match`；命令层 `commands.rs` 只做转发 |
| Mihomo 原生配置       | `crates/mihomo-core/`                            | `native.rs` 原生 Clash YAML 运行时叠加；`compile_config` 仅作旧订阅/非 Clash 源回退 |
| 活跃内核选择 / 切换   | `src-tauri/src/desktop/kernel_service/switch.rs` + `src-tauri/src/shared/system/kernel_selection.rs` | `active_kernel` 落库 + 进程内缓存；停旧→启新，失败回滚 |
| Mihomo REST 适配与中继 | `src-tauri/src/shared/proxy_service/kernels/mihomo/` + `event_relay.rs` | `api.rs` Clash API → 既有模型；`relay.rs` 连接/流量/分组轮询 + 日志/内存 WS；`quality.rs` 带宽回退 |
| 双内核 TUN 辅助服务   | `src-tauri/src/desktop/system/tun_service.rs` + `crates/singbox-tun-helper/` | 协议 v2：helper 目录同时携带各内核副本，内核路径/可执行名/启动参数/配置格式由 `kernel-contract` 派生；启动期只做无提权静默恢复（`recover_tun_service`），安装/更新只在开启 TUN 时触发 |
| 多内核实施方案        | `docs/multi-kernel-architecture.md`              | 架构、能力矩阵、映射、切换回滚与扩展指南 |
| 共享核心（纯逻辑）    | `crates/singbox-core/`                           | 模型 / 配置生成 / 订阅解析；桌面与移动端共用 |
| gRPC 传输层抽象       | `crates/singbox-api/src/transport/`              | `GrpcTransport` / `GrpcStream`；移动端接原生 gRPC 的接入点 |
| 后端入口与命令注册   | `src-tauri/src/lib.rs`                            | 90 个命令；setup 同步+异步初始化链       |
| 内核生命周期         | `src-tauri/src/desktop/kernel_service/`          | orchestrator/runtime/guard/state/event/archive（外置进程，桌面专属） |
| 内核存活判定         | `src-tauri/src/shared/system/kernel_health.rs`   | 唯一判定入口：端口 > 托管句柄 > 平台扫描（两端共用） |
| 内核安装态判定       | `src-tauri/src/shared/system/kernel_installation.rs` | 文件层事实（已安装/文件丢失疑似被隔离/未安装/不可读）；与运行态 `version` 分开，勿混用 |
| 内核运行时能力抽象   | `src-tauri/src/shared/system/kernel_runtime.rs`   | `KernelRuntime` trait：桌面注入 `DesktopKernelRuntime`，安卓注入进程内 libbox 实现 |
| 系统代理能力抽象     | `src-tauri/src/shared/system/os_proxy.rs`         | `OsProxyController` trait：桌面改注册表，安卓为空实现（VPN 接管全部流量） |
| 移动端命令门面       | `src-tauri/src/mobile/commands.rs` | 命令名与语义固定，平台实现按 `target_os` 分派；iOS 只需实现自己的分支 |
| 跨语言数据契约       | `src-tauri/src/mobile/plugin_contract.rs` | Rust ↔ Kotlin 的字段名**逐字比对**的守护测试；字段名漂移在桌面 CI 上就能发现 |
| 移动端（安卓）桥接   | `src-tauri/src/mobile/android.rs` + `src-tauri/mobile/kotlin/cn/moncn/singbox/vpn/` | Rust → Kotlin 用 Tauri 插件 `run_mobile_plugin`；Kotlin → Rust 用「标记 + Rust 轮询」 |
| 平台边界守护         | `scripts/mobile-platform-boundaries.test.mjs` | 共享层不得直接引用平台模块（否则 iOS target 编译不过）；`shared/` 不得引用 `crate::desktop::*`；移动端可见范围内对桌面专属命令的调用点白名单 |
| 旧安卓数据迁移       | `src-tauri/src/mobile/legacy_migration.rs` | 同一个 `applicationId` → 数据原地保留；迁移 `singbox.json` / `subscriptions.json` 与 SharedPreferences |
| 平台能力开关（后端） | `src-tauri/src/shared/system/platform_info.rs` | 系统代理 / 提权 / 托盘 / 窗口按钮 / 下载内核 / 应用内更新的开关集合 |
| 平台能力开关（前端） | `src/composables/usePlatformCapabilities.ts` | 模块级单例；前端只按开关显隐，不写平台分支 |
| 移动端界面           | `src/components/layout/MobileTabBar.vue` + `src/views/HomeView.vue` | 底部 Tab 导航；首页主操作 = 连接/断开 VPN |
| iOS 落点             | `docs/mobile-platform-extension.md` | 业务逻辑三层零改动可复用；平台壳需新增 `mobile/ios.rs` |
| 原生 gRPC 传输       | `crates/singbox-api/src/transport/grpc_native.rs` | 移动端：h2 over unix socket（`command.sock`）；桌面端用 `grpc_web.rs` |
| 内核版本管理         | `src-tauri/src/desktop/kernel_service/versioning.rs` | 默认最新版；指定版本下载前前端强制确认兼容风险 |
| 订阅解析与模式切换   | `src-tauri/src/shared/subscription/` + `crates/singbox-core/src/subscription/` | 订阅编排在 shared，解析在共享核心 |
| sing-box 配置生成    | `crates/singbox-core/src/config/config_generator.rs`   | 1.14 DNS（mDNS）与自定义规则注入 |
| 配置语义唯一来源    | `crates/singbox-core/src/config/config_intent.rs`     | `AppConfig` → 配置语义的纯映射，生成/补丁共用 |
| 配置渲染共享层       | `crates/singbox-core/src/config/config_render.rs`      | 入口/假 DNS 等两条路径共用的纯函数 |
| 路由/DNS 规则语义    | `crates/singbox-core/src/config/config_rules.rs`       | 规则定义与对齐（生成/补丁共用），含 `action: resolve` |
| 配置补丁与归属       | `crates/singbox-core/src/config/settings_patch.rs` + `ownership.rs` | 按归属打补丁；外来配置只改端口 |
| 自定义规则 CRUD      | `src-tauri/src/shared/proxy_service/custom_rule_crud.rs` + `crates/singbox-core/src/model/custom_rule.rs` | 5 个命令，存 `generic_config` 表 key=`custom_rules`；所有写活动配置的出口都要重注入 |
| 运行时路由规则（只读） | `src-tauri/src/shared/proxy_service/route_rule_reader.rs` | 读活动配置文件 `route.rules`（上游无 `GetRules`） |
| 自定义规则 UI        | `src/components/rules/CustomRulePanel.vue` + `src/stores/kernel/CustomRuleStore.ts` | 规则页 CRUD 面板（走文件+重启） |
| 内核安装/启动失败归因 | `src/composables/useKernelDiagnosis.ts` + `src/components/kernel/KernelDiagnosisCard.vue` | 诊断 kind → 本地化文案（配置非法/被隔离/权限/端口占用）；首页与设置页共用同一组件 |
| 出站总览页面        | `src/views/OutboundsView.vue` + `src/composables/useOutboundList.ts` | 侧边栏「出站」独立页（路由 `/outbounds`），代理页零占用 |
| 网络诊断 / 服务状态  | `src/views/setting/components/SettingsDiagnosticsCard.vue` | 维护页诊断指标 + `probe_service_status` |
| 内核压缩包解压       | `src-tauri/src/desktop/kernel_service/archive.rs`   | zip/tar.gz/tgz/tar；阻塞 IO 在 spawn_blocking |
| 国家 / 地区常量     | `src/constants/countries.ts`                       | 国旗码由 scripts/gen-country-codes.mjs 生成 + 测试守护 |
| 品牌图形 / 图标资产 | `scripts/brand_spec.py` + `docs/brand-assets.md`    | 单一事实来源：改图形只改这里，再跑 `pnpm brand:icons` |
| 节点名 → 国旗解析   | `src/composables/useNodeFlag.ts`                   | 地名正则 → 本地化国名 → 裸 token 三层兜底；注意 flag-icons 文件名恒为小写 |
| 首页运行环境/节点模式| `src/composables/useHomeDashboard.ts`               | 平台+管理员探测、节点模式、一键测速 |
| 订阅表单（三来源）  | `src/composables/useSubscriptionForm.ts`            | URL / 手动 JSON / 手动 URI 的校验与提交 |
| 页面样式           | `src/assets/views/*.css`                            | 用 `@import` 而非 script import，保留 scoped 语义 |
| 应用配置读写         | `src-tauri/src/shared/storage/database.rs` + `enhanced_storage_service.rs` | WAL + busy_timeout + user_version；AppConfig 内存快照 |
| 存储实现             | `src-tauri/src/shared/storage/`                | SQLite + OnceCell 单例初始化             |
| 应用内更新           | `src-tauri/src/shared/system/update_service.rs`       | 自研 GitHub Release 下载；Windows/Android 拉起安装器，macOS 下载并自动挂载 DMG 由用户拖拽 |
| 托盘                 | `src-tauri/src/desktop/tray/`                         | 启动偏好、状态刷新、动作分发             |
| 发布流水线           | `.github/workflows/release.yml` + `promote-release.yml` | 两阶段发布，glibc 兼容检查         |
| 浏览器调试桥         | 外部插件 `xinggaoya/tauri-plugin-web-dev-bridge` | 让普通浏览器直连**运行中**的真实后端（真实数据，非 mock）；Rust 侧 git 依赖 + 前端 npm git 依赖，详见 `docs/development.md` |
| 浏览器自动化测试     | `docs/automation.md`                              | AI/脚本驱动浏览器做端到端调试与回归；基于浏览器调试桥，含 agent-browser 命令清单与常见坑 |
| 三端 TUN 特权服务 | `src-tauri/src/desktop/system/tun_service.rs` + `crates/singbox-tun-helper/` | GUI 不提权/不保存密码；首次开启经一次系统授权安装特权服务；连接即租约，断开即停特权内核；Windows 服务配置 SCM 失败恢复，启动期只做无提权静默恢复、不弹授权窗（`recover_tun_service`） |
| 窗口装饰 / 平台原生外观 | `src-tauri/src/desktop/system/window_chrome.rs` + `src/composables/useWindowChrome.ts` + `src/composables/useWindowShape.ts` | macOS 切原生 Overlay 标题栏（红绿灯 + 原生圆角/阴影）；Windows 保留原生 frame；Linux 透明窗口 + 页面 CSS `clip-path` 圆角（`tauri.linux.conf.json` + `src/assets/main.css`） |

## CODE MAP

| Symbol / Area                 | Type               | Location                                                | Role                                |
| ----------------------------- | ------------------ | ------------------------------------------------------- | ----------------------------------- |
| `useAppBootstrap`             | Frontend bootstrap | `src/boot/useAppBootstrap.ts`                           | 统一串联 store 初始化与后端事件桥接 |
| `run()`                       | Backend entry      | `src-tauri/src/lib.rs`                                  | 插件注册、异步初始化链、命令暴露    |
| `kernel_start_enhanced` 等    | Tauri commands     | `src-tauri/src/desktop/kernel_service/*`               | 内核启停与健康检查                  |
| `get_groups`/`get_route_rules` 等 | Tauri commands  | `src-tauri/src/shared/proxy_service/commands.rs` + `adapter.rs` + `kernels/` | 统一命令门面委托给活跃内核的 `KernelAdapter`（sing-box gRPC / Mihomo Clash REST）：查询/选择/测速/自定义规则 |
| `download_subscription` 等    | Tauri commands     | `src-tauri/src/shared/subscription/subscription_service.rs`     | 订阅下载、切换、回滚                |
| `EnhancedStorageService`      | Storage service    | `src-tauri/src/shared/storage/enhanced_storage_service.rs` | 应用配置与结构化数据持久化          |
| `config_generator`            | Config builder     | `crates/singbox-core/src/config/config_generator.rs`         | 规则/outbounds/DNS 组装与 1.14 注入 |
| `ConfigIntent`                | Config semantics   | `crates/singbox-core/src/config/config_intent.rs`            | `AppConfig` → 配置语义的唯一映射点    |
| `config_render`               | Config renderer    | `crates/singbox-core/src/config/config_render.rs`             | 生成/补丁两条路径共用的纯函数         |
| `config_rules`                | Rule semantics     | `crates/singbox-core/src/config/config_rules.rs`              | 路由/DNS 规则的定义与对齐（含 resolve） |
| `Ownership`                   | Config ownership   | `crates/singbox-core/src/config/ownership.rs`                 | 本程序创建的 tag 清单，判定配置归属   |
| `event_relay.rs` 中继         | Event relay        | `src-tauri/src/shared/proxy_service/event_relay.rs` + `kernels/{singbox,mihomo}/relay.rs` | 公共运行时（任务表/停止/重连退避/统一事件发射）与两套内核实现：sing-box gRPC server-streaming / Mihomo REST 轮询 + WS → Tauri event；连接增量事件交给 `connection_state::ConnectionTracker` 聚合 |

## CONVENTIONS

- 命名：组件 PascalCase，页面 `*View.vue`，组合式函数 `useXxx.ts`。
- 路径别名：`@/* -> src/*`。
- TS 禁止：`as any`、`@ts-ignore`、`@ts-nocheck`。
- Rust 约定：命令返回 `Result<T, String>`，模块/函数 snake_case。
- 跨语言类型：Rust 结构体经 ts-rs 导出到 `src/types/generated/`（唯一事实来源，git 跟踪），不要手改生成文件。ts-rs 的 `export_to` 相对基准是 `<包根>/bindings/`：`src-tauri/` 用 `../../`，`crates/<name>/` 用 `../../../`。
- 格式化：2 空格、`singleQuote: true`、`semi: false`、`printWidth: 100`。

## ANTI-PATTERNS (THIS PROJECT)

- ❌ 提交 secrets、日志、临时文件、本地覆盖文件。
- ❌ 为"过类型检查"使用类型压制。
- ❌ 跳过 `pnpm lint` / `pnpm type-check` / `cargo clippy`。
- ❌ 首次构建前不执行 `pnpm kernel:fetch`。
- ❌ 在 commit 中保留调试输出与一次性脚本改动。
- ❌ 功能变更不更新文档直接提交（见 DOC SYNC GATE）。

## COMMANDS

```bash
# 开发（桌面应用 + vite dev server；浏览器可直接调试，见 docs/development.md）
pnpm install            # 首次
pnpm kernel:fetch       # 首次构建前必须（默认拉取当前平台 sing-box + Mihomo）；--all 为全平台；--kernel 可限定内核
pnpm tauri dev

# 品牌资产（Logo / 各平台图标 / 托盘图标；产物已入库，改图形时才需要跑）
# 单一事实来源是 scripts/brand_spec.py，详见 docs/brand-assets.md
pnpm brand:icons        # = gen-brand-assets.py + gen-android-icons.py（需 pip install pillow）

# 安卓（Tauri 移动目标）
pnpm android:setup      # 初始化 / 重建 Android 工程（固化 Gradle 补丁 + 注入 Kotlin 源码与 Manifest，init 可重复执行）
pnpm android:libbox     # 从源码构建 libbox.aar（Linux/macOS 宿主；产物约 300 MB，不入库）
pnpm android:build      # 构建 APK / AAB（--target aarch64 x86_64，两个 ABI 都出 Rust 库）
pnpm android:dev        # 连真机调试

# 质量门禁（CI 跑的就是这些）
pnpm lint
pnpm type-check
pnpm format:check
pnpm test:i18n
pnpm test
pnpm test:scripts
pnpm test:kernel-targets
# 直接运行下面的 cargo clippy / test 前必须先生成 host 版 TUN helper sidecar
# （Tauri build.rs 编译期会校验桌面平台配置里的 bundle.externalBin）
pnpm tauri prepare-helper
# 安卓侧编译门禁（需要 NDK 与 cargo-ndk）
#
# ⚠️ **改任何 Rust 代码后都必须跑这条**：移动端专属的代码只在 Android target
#    下编译，桌面 CI 跑 `--workspace` 时 `cfg(not(desktop))` 分支根本不参与编译——
#    漏一个 await 桌面测试全绿，Android 构建却直接失败。
#    CI 已有对应步骤（scripts/ci-workspace.test.mjs 守护它不被删掉）。
cargo ndk -t arm64-v8a check --manifest-path src-tauri/Cargo.toml --workspace
pnpm test:scripts
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --workspace --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --workspace
node scripts/verify-core-tests.mjs   # 确认共享核心的测试真的跑了（CI 里的独立 step）

# 构建（全部经 scripts/tauri-wrapper.mjs 包装）
pnpm tauri build
pnpm tauri build:windows:arm64
pnpm tauri build:linux:rpm
```

## UNIQUE STYLES

- 前端与后端都使用"事件驱动"：前端 `eventService` + 后端 Tauri event；运行态数据按活跃内核由 gRPC 订阅或 Clash REST/WS 经 `event_relay.rs` 转成 Tauri event 推送。
- 启动链是双阶段：`main.ts` 初始化 + `useAppBootstrap` 实际业务引导。
- 后端 `lib.rs` setup 后单任务顺序异步：存储初始化 → 启动恢复 → 残留进程清理 → 订阅升级刷新 → 内核自动管理 → 托盘状态刷新 → 后台任务 → 订阅自动更新。
- Linux CI 固定 Ubuntu 22.04，并强制 glibc <= 2.38 兼容性检查。

## NOTES

- 测试：后端 510 项（`cargo test --manifest-path src-tauri/Cargo.toml --workspace`，含共享核心用例；另有 3 项平台相关 ignored），前端 267 项（`vitest`，覆盖 TUN 切换状态机、排序分组、内核错误归因、事件退订、配置 schema、国旗码同步、订阅表单三来源、节点名→国旗解析、跨语言类型漂移守护等易回归逻辑）。CI（`.github/workflows/ci.yml`）在 PR/push 时跑 lint / type-check / prettier / i18n key 校验 / vitest / 内核目标矩阵 / 脚本单测 / cargo fmt / clippy / cargo test 全部门禁。
- ⚠️ **共享核心的测试必须真的跑到**：`src-tauri` 是 workspace 的默认成员，cargo 命令一旦漏了 `--workspace`（或被加了 `--exclude` / `--doc` 等），共享核心的 191 个用例（含 3 个配置黄金样本守护）就一次都不跑，而 CI 仍然是绿的。两道防线：`scripts/ci-workspace.test.mjs` 守 CI **配置**（cargo 命令带 `--workspace`、`pull_request.paths` 覆盖 `crates/**`、不得有 `if:` / `continue-on-error`），`scripts/verify-core-tests.mjs` 守**结果**（独立跑一次 `cargo test -p singbox-core`，断言用例数 ≥ 171、failed = 0、ignored = 0）。改 CI 或 npm scripts 时两个都要同步。
- **配置生成黄金样本**：`crates/singbox-core/src/config/testdata/config_golden/*.json` 固化 4 组 `AppConfig` 的生成结果；改配置生成逻辑时必须让快照**逐字段不变**（`SINGBOX_BLESS_GOLDEN=1` 重新生成），否则说明配置语义漂移。
- **内核 gRPC API 基线（2027-01-01 核对）**：最新稳定版 **1.14.13**（2026-12-31 发布）的 `APIVersion = 4`，`daemon/started_service.proto` 与 1.14.4 **逐字节相同**；CI 与安卓发布仍固定拉取 1.14.4，应用内下载默认取最新稳定版（仓库内嵌资源在 `src-tauri/resources/kernel/<平台>/<架构>/`，gitignore，构建期由 `pnpm kernel:fetch` 拉取）。**1.15.0-beta.8 / testing 已到 `APIVersion = 7`**：新增 `TailscaleReauthenticate`、NetBird、统一 VPN 状态/认证接口，`Log.defaultLevel` 与 `USBIPServerStatus.readOnly` 为新字段；协议层已在 `crates/singbox-api` 做前向兼容解码，并对仅 API 7 存在的方法用 `api_version_at_least(api, API_VERSION_1_15)` 门控。当前客户端覆盖 34/42 个稳定版方法（再加 1 个 API 7 方法共 35 个），未封装的 Taildrop/SSH/USB 设备供给及 1.15 beta 接口清单见 `crates/singbox-api/AGENTS.md`。**升级内核前先跑 `sing-box check -c <黄金配置>`**（用真实二进制），并 diff `daemon/*.proto` 与 `service/api/web_bridge.go`。
- **双内核内嵌资源**：`src-tauri/resources/kernel/<平台>/<架构>/` 同时放置 `sing-box(.exe)` + `version.txt` 与 `mihomo(.exe)` + `mihomo-version.txt`（均由 `pnpm kernel:fetch` 拉取、gitignore）；`scripts/kernel-targets.mjs::getKernelResourceMap` 将四个文件映射进当前 target 的 `bundle.resources`。后端 `desktop/kernel_service/embedded.rs` 按 `KernelKind` 分别安装/升级内嵌内核，启动自动管理与 `check_kernel_version` 均覆盖两个内核；Mihomo Windows 发布包内可执行文件名为 `mihomo-windows-<arch>.exe`，由 `archive::find_executable_for_kernel` 统一识别。
- **内核下载带进度显示**：`scripts/fetch-kernel.mjs` 的 `downloadFile` 会按块统计字节并回调 `onStart(total)` / `onProgress(delta)`，由 `createProgressReporter` 渲染——TTY 下用 `\r` 原地刷新一行进度条（百分比 / 已下载 / 速度 / ETA），非 TTY（CI）下退化成周期性打印一行；代理源不给 `content-length` 时按未知总量处理；单源增加响应头/流空闲超时，避免失效镜像卡死。进度逻辑是纯函数（`formatBytes` / `formatDuration` / `formatProgressLine`），改动时须让 `scripts/fetch-kernel.test.mjs` 的断言保持通过；`--no-progress` / `SING_BOX_NO_PROGRESS=1` 可关闭。
- **应用内内核下载**：`src-tauri/src/desktop/kernel_service/download.rs` 使用多镜像顺序回退（`gh-proxy.com` 优先，清理失效 fastgit 源），单源 12s 响应超时 / 15s 空闲超时 / 首 12s 低速切换；进度事件带 `downloaded_bytes` / `total_bytes` / `speed_bps` 并按 150ms 节流，前端 `useKernelDownload` 用 `formatBytes` / `formatSpeed` 与四语言文案格式化。`LongDownload` 客户端总超时 1h，实际停滞由下载层空闲超时兜底。
- ⚠️ **路由规则的 IP 匹配必须先 `resolve`**：sing-box 1.11+ 起，`route.rules` 里的 `ip_cidr` / `geoip-*` 规则集只在目标已经是 IP 时才命中，**域名目标不会隐式解析**。没有 `{"action":"resolve"}` 规则时 `geoip-cn` 对域名流量完全不生效 → 不在 `geosite-cn` 里的国内站点（域名清单永远不完整）会一路落到 `final` 走代理。规则顺序集中在 `crates/singbox-core/src/config/config_rules.rs::build_route_rules`，**只改那里**。
- ⚠️ **`dns.rules` 不写 `geoip-cn`**：IP 规则集在 DNS 阶段无法匹配未解析的域名，且属 sing-box 1.14 起废弃的 "Legacy Address Filter Fields"（1.16 移除，内核打印弃用告警）。IP 判定交给 `route.rules`。
- ⚠️ **`dns.final` 默认国内解析器**（`dns_cn`）：未命中任何 DNS 规则的域名由国内解析器**直连**解析，不依赖代理链路——否则代理一挂，全部域名解析失败（国内站点也打不开）。
- ⚠️ **`dns.optimistic` 必须带显式陈旧窗口**：裸 `optimistic: true` 隐含**3 天**陈旧窗口，被污染的解析结果会被钉住 3 天（"后台跑久了网络就坏、只能重启内核"）；配置里始终写成 `{"enabled":true,"timeout":"..."}`。
- ⚠️ **`urltest.interrupt_exist_connections` 保持 `false`**：urltest 改选节点会成批掐断走该分组的长连接（"后台跑久了网络就断"），官方默认同样是 `false`。
- ⚠️ **`http_clients` 直连客户端不能写 `detour`**：sing-box 1.14+ 对「detour 指向空 direct 出站」直接 `FATAL`（`detour to an empty direct outbound makes no sense`），冷缓存时内核根本起不来。直连要表达成**不写 `detour`**（走系统 dialer）。统一由 `singbox/config_render.rs::build_http_clients` 渲染，生成与补丁两条路径共用。
- ⚠️ **内核日志的 ANSI 颜色码只能在接收侧剥离**：上游 sing-box 写日志时给带 ID 前缀的行加了 ANSI 转义码（`ESC[38;5;<n>m`），而写入「平台日志」（本项目走 gRPC `SubscribeLog`）的 formatter **没有**禁用颜色（上游把 `DisableColors` 那段代码注释掉了）；且 `log.disable_color` 在 option 里是 `json:"-"`，**不参与配置解析**，无法通过生成配置关闭。统一在 `src-tauri/src/shared/utils/ansi.rs::strip_ansi` 剥离，调用点在 `src-tauri/src/shared/proxy_service/kernels/singbox/relay.rs::emit_log`（放后端而非前端 store，是为了让列表/复制/导出/搜索拿到同一份干净文本）。
- ⚠️ **Windows 上不能用 rename 滚动内核日志**：内核用 Go 打开 `sing-box.log`，Go 在 Windows 上的 `sharemode` 不含 `FILE_SHARE_DELETE`，句柄被持有时重命名必然返回 `ERROR_SHARING_VIOLATION`（WinError 32）→ 滚动静默失效 → 日志无限增长。必须用 **copytruncate**（复制到 `.1` + 原地截断），见 `src-tauri/src/desktop/kernel_service/log_rotation.rs`。
- ⚠️ **Windows 进程探测不能用「stdout 非空」当判据**：PowerShell 会自动加载用户 profile（oh-my-posh 等主题工具会往 stdout 打印），会把「没找到进程」误判成「找到了」→ 报「检测到非托管内核进程正在运行」（issue #64）。必须加 `-NoProfile` + 命中才打印专用标记 + 整行匹配，见 `src-tauri/src/desktop/platform/windows.rs` 与 `src-tauri/src/desktop/utils/process_util.rs`。
- i18n：以 `zh-CN` 为基准，`pnpm test:i18n`（`scripts/check-i18n.mjs`）校验 4 个语言包 key 完全对齐；**禁止**在组件里写 `locale.startsWith('zh') ? '中文' : 'English'` 或 `t(key, '中文兜底')`，一律走 locale 语言包。
- 事件：统一走 `eventService`，并使用 `on*()` 返回的 unlisten 做**精确**退订；「清空某事件全部监听器」是显式的 `removeAllListenersForEvent()`。已移除 `mitt` 事件总线（事件链从 4 跳缩到 2 跳）。
- 发布为两阶段：tag 触发 `release.yml` 产 Pre-release（多平台矩阵，含 windows-arm64），再手动触发 `promote-release.yml` 转正式；Release Notes 取自 `docs/CHANGELOG.md`。
- ⚠️ **发布流水线钉死了 runner 镜像版本，macOS 侧用 `macos-15`（arm64）/ `macos-15-intel`（x64）**：**不要**改成 `macos-latest` —— 钉版是为避开 latest 镜像的 DMG 打包回归。但反过来也**不能沿用已退役的标签**：`macos-14` 系列（含 `-large` / `-xlarge`）已于 2026-11-02 从 GitHub Actions 下架，用它会让 macOS 那一腿在**分配 runner 时瞬间取消**（无 runner、0 个 step），预发布因缺产物而无法发布。退役名单与排查步骤见 `docs/release-playbook.md`。
- **多内核运行模型（当前为 sing-box / Mihomo 双内核）**：同一时刻只运行一个活跃内核（`AppConfig.active_kernel`），桌面端支持 sing-box 与 Mihomo，移动端仍固定 sing-box。控制面/诊断/路由规则/配置校验/启动钩子统一经 `shared/proxy_service/adapter.rs` 的 `KernelAdapter` 按活跃内核分派（`kernels/singbox/` 与 `kernels/mihomo/` 实现，`adapter_for` 穷尽 `match`，新增内核会编译报错强制接入）；内核静态元数据由 `kernel-contract` 的 `KernelKind` 提供。两个内核安装目录、配置、版本探测完全隔离；订阅同时保存原生产物：sing-box JSON（`active_config_path`）与 Mihomo YAML（同目录 `*.mihomo.yaml`）；Clash/Mihomo 订阅直接落盘为原生 YAML，启动时由 `mihomo_runtime_config` 仅叠加端口/TUN/自定义规则等运行时设置到 `<work>/mihomo/config.yaml`，不改写订阅 `proxies/proxy-groups/rules`。只有旧订阅或非 Clash 订阅源才回退到 `mihomo-core::compile_config` 生成一次。订阅通过 `Subscription.preferred_kernel` 记录首选内核（Clash YAML → `mihomo`，sing-box JSON → `sing-box`，URI/通用格式为空），添加/使用/刷新/回滚时 `set_active_config_path(autoSelectKernel: true)` 会通过 `KernelRuntime::select_kernel` 自动切换（失败回退当前内核兼容配置），启动恢复不传该标志以免覆盖手动选择。Mihomo 控制走 Clash REST API（`external-controller`），事件中继轮询 `/connections` 与 `/proxies` 并通过 WS 订阅 `/logs` 与 `/memory`（映射为 `memory-data`）。守护自愈按活跃内核分派：Mihomo 的 L1/L2 走 Clash REST（关闭全部连接、切到首个 url-test 组），L3 先真正停掉旧内核（保留守护循环）再重新拉起；`get_current_config` 在 Mihomo 下返回原生 Clash YAML。原生订阅会叠加应用显式开启的广告拦截/应用分组规则，DNS 只补缺省项（显式 `dns.enable: false` 保留），TUN 叠加映射 `inet6-address`（数组）与 `tun_dns_mode`（显式 `dns-mode`）；`proxy_delay` 提供 Mihomo 单节点测速，网络质量测试在 Mihomo 下走本地 mixed 入口的下载/上传测量。首次启动需下载地理库（`geox-url` 指向 gh-proxy 镜像），稳定窗口会放宽；修改内核路径/名/启动参数时必须同步 `kernel-contract`、`constants::paths`、`ProcessManager`、下载/导入与 TUN helper。
- **安卓 CI 构建有四条硬约束**：Go 1.27.0 / NDK 28.0.13004108 / 只建 `android/arm64` / sing-box 版本固定 `v1.14.4`。改 `release.yml` 的 `build-android` 前先读 `docs/release-playbook.md` 的「安卓构建的硬约束」，那里同时记了三个会静默吞掉成功的脚本陷阱（legacy AAR 退出码、`set -e` 下的管道退出码、`RETURN` trap 的 unbound variable）。
- 应用更新不走 tauri-plugin-updater，由 `src-tauri/src/shared/system/update_service.rs` 自研（GitHub Releases API；Windows / Android / macOS 支持应用内下载，macOS 为下载后自动挂载 DMG、由用户拖入「应用程序」的半自动安装）。
- `tauri-plugin-websocket` 仍在 Rust 侧注册但属遗留；运行态数据链路为：按活跃内核由 gRPC 订阅或 Clash REST/WS 经后端转成 Tauri event。
- 分层 AGENTS 已在 `src/`、`src/stores/`、`src-tauri/`、`crates/singbox-core/`、`crates/singbox-api/` 细化；改到哪层就核对哪层的文档。
- **浏览器直连真实后端（调试与自动化测试的主入口）**：本项目集成外部插件 [tauri-plugin-web-dev-bridge](https://github.com/xinggaoya/tauri-plugin-web-dev-bridge)，让普通浏览器能驱动**运行中**的应用并拿到**真实**数据（真实数据库 / 真实内核查询 / 真实事件流），而不是任何形式的前端 mock。机制是桥在应用进程内合成一条真正的 Tauri IPC 消息（携带 `invoke_key`）投递给应用自身的命令处理器。**用法见 `docs/development.md` 的「浏览器调试桥」**；**AI/脚本化端到端测试见 `docs/automation.md`**。release 构建自动跳过，桌面端行为完全不变。
- ⚠️ **重建主窗口只能在事件循环所在线程，且不能从 Win32 同步消息回调里直接建窗**：`WebviewWindowBuilder::build()` 在其他线程会挂起；若调用方再 `join()` 等它，主线程就永久卡死（窗口不出现、托盘几秒钟后也不再响应）。在 single-instance 的 `WM_COPYDATA` 等跨进程 `SendMessage` 处理栈内直接创建 WebView2 同样会卡死在嵌套消息泵上。用 `desktop/tray/service/window.rs` 的 `mark_main_thread()` 记录的主线程 id 判断：在主线程直接建，其他线程用 `run_on_main_thread` 调度；single-instance 回调这类 Win32 同步消息入口必须先调用 `defer_show_main_window()` 投递回事件循环，待回调返回后再建窗。
- ⚠️ **应用内更新的安装方式三端不同**：检查更新与加速下载（`gh-proxy` 优先、失败回退直连）在 `shared/system/update_service.rs` 共用；Windows 拉起 exe/msi，Android 只把 APK 通过 `FileProvider` 暴露成 `content://` 再拉起系统安装器（不能静默自装，且需要 `REQUEST_INSTALL_PACKAGES` 权限与 `file_paths.xml` 里的 `<files-path>`）；macOS 只匹配 DMG 资产（不匹配 `.app.tar.gz`），下载完成后 `open` 挂载镜像并打开 Finder，由用户拖入「应用程序」完成替换（半自动、无需应用内提权），安装阶段提示走 i18n 键 `setting.update.installStartedMacos`。
- ⚠️ **移动端安全区的前提是 `viewport-fit=cover`**：`index.html` 的 viewport 必须带它，否则 edge-to-edge 下 `env(safe-area-inset-*)` 恒为 0 —— 顶栏压进状态栏、底部 Tab 被手势条盖住。顶栏高度写成 `calc(56px + env(safe-area-inset-top))`，底部 Tab 写成 `calc(56px + env(safe-area-inset-bottom))`；因为全局是 `box-sizing: border-box`，**不能**只加 `padding-bottom` 而不把高度补上（否则 padding 会吃掉内容区）。视口高度用 `100dvh`，不要用 `100vh`。
- ⚠️ **图标不是手改的**：所有 Logo / 应用图标 / 托盘图都由 `scripts/brand_spec.py` 这一份图元描述生成（`pnpm brand:icons`）。手工改 `src-tauri/icons/`、`src/assets/logo.svg`、`public/favicon.*` 或 `mobile/android-res/` 会被下次生成覆盖。各平台留白、iOS 必须不透明、Android adaptive 前景不能带底板等约定见 `docs/brand-assets.md`。
- ⚠️ **Android 图标的事实来源是 `src-tauri/mobile/android-res/`**：`tauri android init` 往 `gen/android` 里放的是 **Tauri 默认图标**（黄蓝双环），所以 `scripts/setup-android-project.mjs` 每次都会把 android-res 注入进去，并删掉残留的 `drawable-v24/ic_launcher_foreground.xml`（部分 ROM 会优先解析它，导致图标时好时坏）。
- ⚠️ **托盘图标用专用位图，不用 `default_window_icon()`**：后者是 tauri-build 塞进可执行文件的那一档，高 DPI 下放大发虚，且留白是按桌面图标优化的。`desktop/tray/icon.rs` 直接 `include_bytes!("icons/tray.png")`（加粗笔画的小尺寸变体）；macOS 走 `tray-template.png` + `icon_templated`，由系统按菜单栏明暗着色（代价：系统代理/TUN 的模式色提示在 macOS 上失效，模式信息由菜单与 tooltip 承载）。
- ⚠️ **Android 的两个路径事实（都踩过坑）**：
  1. `Api::register_android_plugin(name, class)` 的第一个参数是**包名**，Tauri 内部会拼 `"{name 里的点换成斜杠}/{class}"` 再 `Class.forName`。传全限定类名会得到 `...VpnPlugin/VpnPlugin`，App 启动即 `ClassNotFoundException`。
  2. `app_data_dir()` 在 Android 上是 **`<dataDir>`（`/data/user/0/<包名>`）**，不是 `filesDir`，也不是 `filesDir/{identifier}`；`filesDir` 是 `<dataDir>/files`，且由系统**惰性创建**（第一次 `Context.getFilesDir()` 才建）。首次启动时直接拿 `<dataDir>/files` 可能还不存在，必须主动 `create_dir_all`，否则会回落到 `<dataDir>`，令 libbox 的 `basePath` 与配置目录分家、旧应用放在 `files/` 根下的数据在迁移时看不见。
- ⚠️ **移动端 TUN 协议栈恒为 `gvisor`，不是用户选项**：`system` / `mixed` 的 TCP 走「内核 socketpair + 监听端口转发」，Android 上实测全部超时，只有 UDP/QUIC 可用——典型症状是「浏览器能上 Google，微信等 TCP 应用完全没网」。由 `PlatformProfile::forced_tun_stack()` → `ConfigIntent::with_platform()` 统一覆盖，生成 / 补丁 / 历史配置归一化（`settings_patch::force_tun_stack`）三条路径都生效；桌面端仍按用户配置。另：TUN DNS 地址（`172.19.0.2`）落在默认 `route_exclude_address`（`172.16.0.0/12`）内，`AppVpnService` 必须为它**始终**补一条主机路由，否则系统 DNS 不进 TUN。
- ⚠️ **移动端的 TUN inbound 是平台事实，不是用户选项**：移动端没有系统代理，VPN 的唯一流量入口就是配置里的 `tun`。少了它，libbox 不会回调 `PlatformInterface.openTun`，`VpnService` 不会 `establish()`——界面显示「已连接」、内核也在跑，但流量完全不经过代理。由 `PlatformProfile::requires_tun()` → `ConfigIntent::with_platform()` 强制打开，并且 `apply_port_settings_only_with_intent` 会给**外来订阅配置**补一条（`ensure_tun_inbound`）；启动清洗（`config_service::normalize_mobile_config`）也会给历史配置补上。改配置生成时不要把它当成用户设置再「尊重」一次。
- ⚠️ **Android 上 `Window::is_visible()` 恒为 false**：tao 的 Android 实现直接返回 false（只有一行 "ignored on Android" 的告警）。启动链里任何「窗口不可见 → 做点什么」的逻辑（本项目的「最小化到托盘 → `/blank`」）在移动端必须跳过，否则 App 启动即进入没有导航的空白页。
- ⚠️ **Tauri 安卓插件命令在 Android 主线程上执行**：`PluginHandle.invoke` 是反射直调，整条链路不切线程。插件里任何阻塞等待（`future.get` / 同步 IO / 等 native 调用）都会卡住 UI（ANR 阈值 5 秒）。长时间操作一律用「提交到后台队列 + 完成时回主线程 resolve」。
- ⚠️ **窗口装饰三平台不一样，别用同一套假设改**：macOS 的原生标题栏在**建窗期**由 `src-tauri/tauri.macos.conf.json` 决定（`decorations:true` + `titleBarStyle:"Overlay"` + `hiddenTitle:true`）——**不要**在运行时用 `set_decorations(true)` 去切：tao 的 `set_style_mask_async` 走 GCD 主队列延迟生效，而随后的 `set_title_bar_style(Overlay)` 读的是当时的旧 mask，最终会丢掉 `FullSizeContentView`、窗口退化成普通标题栏。后端只**探测**不切换（`src-tauri/src/desktop/system/window_chrome.rs`，按 `is_decorated()` 判定，配置缺失时回退自绘按钮）。Windows 侧 tao 即使无边框也保留 `WS_CAPTION`，Win11 因此自动给出原生圆角与 DWM 阴影（实测：圆角 ~8px、四周 8px 非客户区、客户区顶边只内缩 1px → 内容顶到窗口最上沿），**不要动**。Linux 由 `src-tauri/tauri.linux.conf.json` 在建窗期打开 `transparent: true`，页面 `src/assets/main.css` 用 `html.os-linux body` 的 `clip-path` 画圆角，`useWindowShape.ts` 在最大化/全屏时去掉裁剪——不要再依赖 Wayland 合成器（X11/不同桌面环境表现不一致），也不要用不透明窗口做 CSS 圆角（四角会露出窗口底色）。⚠️ `tauri-plugin-window-state` 必须用 `persisted_window_state_flags()` 排除 `StateFlags::DECORATIONS` 注册（`src-tauri/src/lib.rs`）：该插件默认连 `decorated` 一起保存/恢复，旧版本遗留的 `decorated: false` 会在启动时 `set_decorations(false)`，把 macOS 原生 Overlay 标题栏重置回无边框（红绿灯/圆角/阴影全部消失）。三份窗口配置靠 `scripts/tauri-window-config.test.mjs` 守护不漂移。
