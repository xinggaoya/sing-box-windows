# TAURI BACKEND KNOWLEDGE BASE

## OVERVIEW

Rust + Tauri 后端根目录，聚合命令注册、插件配置、平台打包配置与构建元信息。

## STRUCTURE

```
src-tauri/
├── src/            # 业务代码（shared/desktop/constants + lib.rs/main.rs）
│   ├── shared/     # 桌面与安卓共用层（storage/subscription/proxy_service/system/utils/config_validator）
│   ├── desktop/    # 桌面专属层（kernel_service/tray/platform/process/system/utils）
│   └── constants/  # 应用常量

├── Cargo.toml      # 依赖、激进 release profile、平台差异依赖
├── tauri.conf.json # 应用窗口/打包配置（基线 decorations:false；macOS 由 tauri.macos.conf.json 切原生 Overlay，Linux 由 tauri.linux.conf.json 打开透明窗口，bundle 全平台目标）
├── resources/kernel/ # pnpm kernel:fetch 下载的双内核二进制与版本文件（sing-box/mihomo，不入库）
└── icons/          # 多平台图标资源（**生成物**，源自 scripts/brand_spec.py，见 docs/brand-assets.md）
                    #   含 tray.png / tray-template.png：托盘专用位图，不走 default_window_icon()
```

## WHERE TO LOOK

| Task           | Location          | Notes                               |
| -------------- | ----------------- | ----------------------------------- |
| 命令注册总入口 | `src/lib.rs`      | `invoke_handler` 暴露边界（含多内核命令 `get_kernel_catalog` / `set_active_kernel` / `proxy_delay`） |
| 多内核路径 / 切换 | `src/shared/system/kernel_selection.rs` + `src/desktop/kernel_service/switch.rs` | 活跃内核缓存；独立工作目录；停旧启新与失败回滚 |
| 内核适配器 / 控制面分派 | `src/shared/proxy_service/adapter.rs` + `src/shared/proxy_service/kernels/` | `KernelAdapter` 契约；`commands.rs` / `status.rs` / `route_rule_reader.rs` / `mode.rs` / `guard.rs` / `runtime.rs` 均委托给活跃内核适配器；事件中继公共运行时 `event_relay.rs` + 内核实现在 `kernels/*/relay.rs`；新增内核实现 `kernels/<id>/` 并在 `adapter_for` 补 `match`（穷尽） |
| Mihomo 配置 / API | `src/shared/system/mihomo_runtime_config.rs` + `src/shared/proxy_service/kernels/mihomo/` | 原生 YAML 保存（`*.mihomo.yaml`）与运行时叠加；`api.rs` Clash REST 映射、`quality.rs` 带宽回退、`relay.rs` 轮询 + WS |
| 进程主入口     | `src/main.rs`     | 仅启动入口，逻辑薄                  |
| 后端分层实现   | `src/shared/` + `src/desktop/` | shared = 两端共用；desktop = 桌面专属 |
| sing-box gRPC 客户端 | `crates/singbox-api/` | 替代 sing-box `experimental.clash_api`；桌面端经 `src/lib.rs` 的 `pub use singbox_api;` 保持旧路径兼容；Mihomo 走 Clash REST/WS |
| 内核安装态判定 | `src/desktop/kernel_service/installation.rs` | 文件层事实：已安装 / 文件丢失（疑似被杀软隔离）/ 未安装 / 文件存在但不可读；`check_kernel_version` 与 `get_kernel_installation` 共用同一判定 |
| 路由 / DNS 规则语义 | `crates/singbox-core/src/config/config_rules.rs` | 生成路径与补丁路径共用的规则定义与对齐（含 `action: resolve`） |
| 配置生成 / 补丁 | `crates/singbox-core/src/config/config_generator.rs` / `settings_patch.rs` | 两条路径共享 `config_intent` 语义 |
| 应用内更新     | `src/shared/system/update_service.rs` | 自研 GitHub Release 更新，非 tauri-plugin-updater；macOS 下载 DMG 后自动挂载由用户拖拽 |
| 平台差异实现   | `src/desktop/platform/` + `Cargo.toml` | cfg(windows/unix/macos)        |
| 打包行为       | `tauri.conf.json` | 窗口与 bundle 相关                  |
| 三端 TUN 辅助服务 | `src/desktop/system/tun_service.rs` + `crates/singbox-tun-helper/` | macOS LaunchDaemon + Unix socket / Linux systemd + Unix socket / Windows Service (SCM) + Named Pipe；连接即会话租约；GUI 不提权、不保存密码；helper 只运行特权目录下的内核副本（路径/可执行名/启动参数/配置格式由 `kernel-contract` 派生）；启动期只调用 `recover_tun_service` 做无提权静默恢复，安装/更新只在开启 TUN 的显式流程（`ensure_tun_service`）中触发；`bundle.externalBin` 只写在桌面平台配置（`tauri.{windows,linux,macos}.conf.json`）打包 sidecar，wrapper 预构建 `singbox-tun-helper`，`pnpm tauri prepare-helper` 单独生成 host sidecar 供 CI / 本地 cargo 门禁使用 |
| 窗口原生外观   | `src/desktop/system/window_chrome.rs` + `tauri.macos.conf.json` + `tauri.linux.conf.json` | macOS 在**建窗期**就是原生 Overlay 标题栏（红绿灯 + 原生圆角/阴影）；Linux 建窗期打开透明窗口，页面 CSS 用 `clip-path` 画圆角；后端只探测不切换；`get_window_control_mode` 回读结果给前端；`persisted_window_state_flags()` 排除 `StateFlags::DECORATIONS`（窗口状态插件不得还原装饰） |
| 日志目录 / 写入器   | `src/shared/utils/log_util.rs` | 日志目录、轮转、清理任务、全局 fmt subscriber |

## CONVENTIONS

- Tauri command 返回值统一 `Result<T, String>`。
- 领域服务优先放在 `src/shared/*`（两端共用）或 `src/desktop/*`（桌面专属），避免在 `lib.rs` 堆业务逻辑。
- 新命令必须在 `lib.rs` 注册，且与前端 service 名称对齐。
- 异步任务放启动阶段后台执行，避免阻塞应用启动。

## ANTI-PATTERNS

- ❌ 在 `lib.rs` 直接写大量业务逻辑而不下沉模块。
- ❌ 命令签名不统一，导致前后端错误处理不一致。
- ❌ 平台相关逻辑不放 `platform/` 而散落在通用模块。

## COMMANDS

```bash
pnpm tauri prepare-helper   # 直接跑 cargo clippy/test 前：生成 host 版 TUN helper sidecar（build.rs 校验 externalBin）
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --workspace --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --workspace
```

## NOTES

- `tauri_plugin_websocket` 仅在 `lib.rs` 注册一次，无重复注册；但运行态数据由后端按活跃内核通过 gRPC 订阅或 Clash REST/WS 轮询转成 Tauri event，该插件属遗留。
- `Cargo.toml` 配置了激进的 release profile（LTO/codegen-units=1/strip/panic=abort），排障时注意 release 与 dev 行为差异（panic 直接 abort，不可恢复）。
- **双内核（sing-box / Mihomo）**：`AppConfig.active_kernel` 选择运行内核；两者目录与配置独立（`<work>/sing-box/config.json` / `<work>/mihomo/config.yaml`），同一时刻仅运行一个。共享命令（`commands` / `status` / `route_rule_reader` / `mode`）与启动编排、守护 L1/L2、配置校验统一经 `shared/proxy_service/adapter.rs` 的 `KernelAdapter` 分派到 `kernels/singbox/`（gRPC）或 `kernels/mihomo/`（Clash REST）；`adapter_for` 是穷尽 `match`，新增内核时编译器强制接入；事件中继公共运行时在 `event_relay.rs`，内核实现在 `kernels/*/relay.rs`；内核静态元数据（版本参数、内嵌版本文件名、默认版本、启动参数、发布资产命名、可执行文件识别、导入特征词、解析别名）只在 `crates/kernel-contract` 定义，桌面下载/归档/导入/嵌入/进程管理/TUN helper 共用。Mihomo 使用原生 Clash YAML（与主配置同目录的 `*.mihomo.yaml`，Clash 订阅直接落盘），启动时由 `mihomo_runtime_config` 只叠加端口/TUN/缺省 DNS/自定义规则等运行时设置到 `<work>/mihomo/config.yaml`；仅旧订阅或非 Clash 源回退到 `mihomo-core::compile_config` 生成一次。订阅刷新会同时写 JSON 与原生 YAML，删除/回滚同步处理原生副本。`Subscription.preferred_kernel` 记录订阅源首选内核（Clash YAML → mihomo、sing-box JSON → sing-box），`set_active_config_path(auto_select_kernel: true)` 在应用配置前调用 `KernelRuntime::select_kernel`（桌面端停旧内核、落库新选择后再启动；移动端保持 sing-box），切换失败回退当前内核兼容配置；`download_subscription`/`add_manual_subscription` 在应用前同步更新首选内核元数据。事件中继额外订阅 `/memory` 并映射为 `memory-data`；守护 L1/L2 按活跃内核分派（Mihomo 走 Clash REST），L3 先停旧内核再拉起；`get_current_config` 在 Mihomo 下返回原生 Clash YAML。原生订阅会叠加应用显式开启的广告拦截/应用分组规则，DNS 只补缺省项（显式 `dns.enable: false` 保留）；TUN 叠加映射 `inet6-address`（数组）与 `tun_dns_mode`（显式 `dns-mode`）；`proxy_delay` 提供 Mihomo 单节点测速，`network_quality_test` 在 Mihomo 下走本地 mixed 入口的下载/上传测量。TUN helper 协议为 v2，请求带 `kernel` 字段并复制全部已安装内核副本；移动端仅支持 sing-box。详见 `docs/multi-kernel-architecture.md`。
- **API 协议**：sing-box 内核交互使用 1.14+ 官方 `type: "api"`（gRPC-Web over HTTP/1.1），由 `crates/singbox-api/` 客户端实现；Mihomo 使用 `external-controller` Clash REST/WS API。sing-box 的 `experimental.clash_api` 兼容层已彻底移除。
- **gRPC 协议覆盖（2027-01 核对）**：稳定版 1.14.13 仍为 API 4（proto 与 1.14.4 逐字节相同），当前客户端已覆盖 34/42 个稳定版方法（另含 1 个 API 7 的 `TailscaleReauthenticate`，共 35 个：日志管理 `ClearLogs`/`GetDefaultLogLevel`、`StartSTUNTest`、ClashMode/通知订阅、Tailscale 控制、OpenConnect/OpenVPN 认证等）；连接事件由 `src/shared/proxy_service/connection_state.rs` 的有状态聚合器处理 `reset/NEW/UPDATE/CLOSED`，并映射 `chainList`/`processInfo`/端口/入站字段。1.15 beta 为 API 7，`TailscaleReauthenticate` 需用 `singbox_api::api_version_at_least` 门控；`kernel_get_status_enhanced_v2` 已返回 `api_version`/`api_supported`。未覆盖接口与原因见 `crates/singbox-api/AGENTS.md`。
- **「已安装」与「运行中」是两件事**：状态接口 `kernel_get_status_enhanced_v2` 里的 `version` 取自**运行中**内核的 `GetVersion`（Mihomo 为 `GET /version`），内核一停就是 `null`；文件层事实走 `installed` / `installed_version` / `install_state`（由 `installation.rs` 给出）。前端**不得**用 `version` 判断「内核是否已安装」——那会把「内核没在跑」误报成「未安装」。
- **内核版本与 gRPC 基线**：稳定版最新为 **1.14.13**（API 4，proto 与 1.14.4 逐字节相同；CI/安卓发布仍固定 1.14.4，应用内下载默认取最新稳定版），1.15 beta 已到 API 7。`src-tauri/resources/kernel/<平台>/<架构>/` 为 gitignore 的构建期产物（覆盖 windows/amd64+arm64、linux/amd64、macos/arm64+amd64 共 5 个目标），每个目标同时包含 sing-box（`sing-box(.exe)` + `version.txt`）与 Mihomo（`mihomo(.exe)` + `mihomo-version.txt`）；内核版本号兜底值在 `src/desktop/kernel_service/download.rs`（sing-box 现为 1.14.4，Mihomo 为 1.19.36）。升级 sing-box 时先 diff 上游 `daemon/*.proto` 与 `service/api/web_bridge.go`，再跑黄金配置 `sing-box check`；升级 Mihomo 时先用真实二进制跑 `mihomo -t -f <编译配置>`。
- **双内核内嵌安装**：`desktop/kernel_service/embedded.rs` 按 `KernelKind` 分别处理两个内嵌内核：Windows 版本文件为 `version.txt` / `mihomo-version.txt`，安装目录为 `<work>/sing-box` 与 `<work>/mihomo`；启动自动管理与 `check_kernel_version(kernel?)` 均覆盖两个内核。Mihomo 发布包的 Windows zip 内可执行文件名为 `mihomo-windows-<arch>.exe`，下载/导入/资源映射统一经 `archive::find_executable_for_kernel` 识别。
- **规则与代理提供者管理**未实现：官方 gRPC API 未暴露对应管理接口。规则页的运行时路由规则改为读**活动配置文件**的 `route.rules`（`src/shared/proxy_service/route_rule_reader.rs::get_route_rules`）——上游 `daemon.StartedService` **没有** `GetRules`；代理提供者管理等待上游 API 扩展。
- ⚠️ **macOS TUN 走独立 LaunchDaemon helper，不要恢复 sudo 密码 / 整个 GUI 管理员重启方案**：`desktop/system/tun_service.rs` 负责一次性 `osascript` 安装、ping/安装校验与 `HelperSession` 会话租约；`ProcessManager` 在 macOS + TUN 时通过它启动内核，连接断开即停止内核；helper 启动前把配置的 `log.output` / `cache_file.path` 清洗到用户工作目录并传 `SUDO_UID`/`SUDO_GID`，避免 root 文件残留。helper 源码在 `crates/singbox-tun-helper/`，构建由 `scripts/tauri-wrapper.mjs` 预构建并复制为 `src-tauri/binaries/singbox-tun-helper-<triple>`（`pnpm tauri prepare-helper` 可单独生成 host sidecar；`externalBin` 仅放在桌面平台配置里，基础配置不含它，否则安卓构建也会被 build.rs 要求 android sidecar）。
- ⚠️ **Windows 的 `elevation::can_run_tun_kernel()` 不能再按「GUI 是否管理员」判断**：TUN 已交给 SYSTEM 权限的辅助服务运行，`windows::elevated_launch_available()` 必须返回 `true`（提权通道恒可用）；若返回 `false`，`platform_policy` 会把运行态 `runtime_tun_enabled` 静默降级为 `false`，出现「TUN 开关开着但配置没有 tun inbound、内核以本地非 TUN 模式启动」。服务是否已安装/内核哈希一致由 `ProcessManager::start_tun_via_service` 校验并返回 `TUN_SERVICE_NOT_READY` 触发前端自动安装。
- ⚠️ **Windows TUN 辅助服务（Windows Service + Named Pipe）的提权脚本不能在 PowerShell 管道里依赖 `-Wait`**：`Start-Process -Verb RunAs ... -PassThru | ForEach-Object { exit $_.ExitCode }` 在 Windows PowerShell 5.1 中 `-Wait` 不等待、`ExitCode` 为空，外层会以 0 退出并立刻删除临时脚本，提权子进程随后找不到脚本（表现为「TUN 辅助服务安装后未就绪」）。`build_windows_elevation_command` 必须显式 `$process.WaitForExit()` 并传回退出码；提权子进程不继承自定义环境变量，脚本路径要作为参数/字面量传入。安装脚本的 `icacls` 用用户 SID 时必须带 `*` 前缀（如 `'*' + $ownerSid + ':(OI)(CI)RX'`），否则报 1332；安装/服务日志写入 `C:\ProgramData\cn.moncn.singbox\tun-helper*.log`。
- ⚠️ **Windows 启动阶段不得触发 TUN 辅助服务提权安装**：`useAppBootstrap` 只调用 `recover_tun_service`（`tun_service::recover_installed_service`），它仅对**已注册到 SCM** 且不响应的服务做无提权启动（Win32 `OpenSCManagerW/OpenServiceW/StartServiceW`），不安装、不更新、不弹 UAC；安装/更新只由用户开启 TUN 时的 `ensure_tun_service` 负责（`ensure_installed` 先尝试无提权拉起已注册服务，再做提权安装；当前活跃内核不存在时直接报错不弹窗）。Windows 安装脚本会为服务配置 SCM 失败恢复动作（`sc failure ... restart/3000` × 3）并给安装用户 SID 授予 `CCLCSWRP`（可启动/查询），服务被系统或安全软件终止后能自动拉起或由应用免提权启动。判断「服务是否已安装」必须查 SCM 注册状态（`tun_service::service_registered`），不要用 `C:\ProgramData\cn.moncn.singbox` 目录是否存在。
- ⚠️ **Windows TUN helper 传给内核的路径必须剥离 `\\?\` 扩展长度前缀**：`fs::canonicalize` 在 Windows 上返回 `\\?\C:\...`，Mihomo 用 `/` 拼接地理库路径（`\\?\...\mihomo/GeoSite.dat`）会被 Windows 判为非法路径，内核启动即 `Parse config error` 退出（sing-box 不受影响）。`win_impl.rs::validate_paths` 校验归属后调用 `strip_verbatim_prefix` 再传给 `-d` / `-f`；同时 helper 必须把内核 stdout 与 stderr 一并重定向到日志（Mihomo 日志走 stdout）。修改 helper 行为后要提升 `crates/singbox-tun-helper/Cargo.toml` 版本并同步 `tun_service.rs::HELPER_VERSION`，否则已安装服务会因版本一致而不会触发更新。
- **应用更新**不走 tauri-plugin-updater，由 `src/shared/system/update_service.rs` 自研（GitHub Releases API；Windows / Android / macOS 支持应用内下载，macOS 为下载后自动挂载 DMG、由用户拖入「应用程序」完成安装）。
- 单实例由 `tauri_plugin_single_instance` 插件实现（tauri.conf.json 无配置段）；窗口基线配置 `decorations: false` 自绘顶栏，**macOS 例外**：由 `tauri.macos.conf.json` 在**建窗期**就用系统原生 Overlay 标题栏（红绿灯 + 原生圆角/阴影）；**Linux 例外**：由 `tauri.linux.conf.json` 在**建窗期**打开 `transparent: true`，窗口底色与圆角由页面 `src/assets/main.css` 的 `clip-path` 画出，最大化/全屏由 `useWindowShape.ts` 同步 class 去掉裁剪；Windows 保持无边框自绘。⚠️ 不要在运行时用 `set_decorations` 切换 macOS 窗口样式（GCD 延迟生效会丢 `FullSizeContentView`）。⚠️ `tauri-plugin-window-state` 必须配合 `window_chrome::persisted_window_state_flags()` 注册（排除 `StateFlags::DECORATIONS`）：该插件默认把 `decorated` 一起保存/恢复，旧版本缓存的 `decorated: false` 会在启动时把 macOS 的原生 Overlay 标题栏重置回无边框（红绿灯/原生圆角/阴影全部丢失）。⚠️ single-instance 回调运行在 `WM_COPYDATA` 同步消息处理栈内，恢复/重建窗口必须走 `defer_show_main_window`（投递到事件循环后再建窗），不能直接调 `show_main_window`。
- 新增/修改命令后必须同步：`lib.rs` 注册、前端 service、对应层级 AGENTS.md（见根 AGENTS.md 的 DOC SYNC GATE）。
- **全局 tracing subscriber 只能设置一次**：`log_util::install_direct_subscriber` 在 `lib.rs::run()` 里调用，全局默认只能设置一次；后续任何需要安装 subscriber 的代码都会失败。
- **开发调试走浏览器直连**：`pnpm tauri dev` 后可用普通浏览器打开 vite dev server 地址调试前端，并拿到真实后端数据（外部插件 `tauri-plugin-web-dev-bridge`）。桥在应用进程内合成真正的 Tauri IPC 消息，因此新命令无需在插件侧登记。用法见根目录 `docs/development.md`，自动化测试见 `docs/automation.md`。
- ⚠️ **路由规则里的 IP 匹配需要 `action: "resolve"`**：sing-box 1.11+ 起，`route.rules` 里的 `ip_cidr` / `geoip-*` 规则集**只在目标已经是 IP 时才命中**，目标仍是域名时**不会隐式解析**。因此 `geoip-cn`（按 IP 判定国内）必须排在一条 `{"action":"resolve"}` 规则之后，否则它对域名流量**完全不生效**——国内站点会一路落到 `final` 走代理。规则定义与顺序集中在 `crates/singbox-core/src/config/config_rules.rs`（`build_route_rules` / `sync_route_rules`），**新增/调整规则只能改那里**，不要在两条路径里各写一份。
- ⚠️ **`dns.rules` 里不要写 `geoip-cn`**：IP 规则集在 DNS 阶段无法匹配"尚未解析的域名"（先有鸡还是先有蛋），且属于 sing-box 1.14 起废弃的 "Legacy Address Filter Fields"（1.16 移除，内核会打印弃用告警）。IP 判定一律交给 `route.rules`。
- ⚠️ **`dns.optimistic` 必须显式写出陈旧窗口**：裸 `optimistic: true` 隐含**3 天**的陈旧窗口，被污染的解析结果会被钉住 3 天，表现为"后台跑久了网络就坏，只能重启内核"（重启只是清空了内存缓存）。配置里始终写成 `{"enabled": true, "timeout": "<用户配置>"}`。
- ⚠️ **`urltest.interrupt_exist_connections` 保持 `false`**：urltest 每次测速都可能改选节点，开启后**所有**走该分组的长连接（视频 / 远程桌面 / 下载）会被成批掐断。sing-box 官方默认同样是 `false`。
