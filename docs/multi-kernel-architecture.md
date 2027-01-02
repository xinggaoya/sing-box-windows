# 双内核 / 多内核架构实施方案（Sing-Box + Mihomo）

> 状态：已实施（2027-01）
>
> 目标：项目可以安装多个内核，并由用户指定当前运行哪一个；后续新增内核只需补充契约与适配器，不改前端数据模型。

## 1. 目标与边界

- **运行模型**：同一时刻只运行一个「活跃内核」，安装、配置、版本记录与进程相互隔离；切换内核会先停旧内核、再拉起新内核，启动失败自动回滚。
- **内核原生配置优先**：每个订阅同时保存两份原生产物——sing-box JSON（`subscription-x.json`）与 Mihomo YAML（`subscription-x.mihomo.yaml`）。Clash/Mihomo 订阅内容直接保存为原生 YAML 并由 Mihomo 运行，**不再把 Clash 配置转换成 sing-box 再转回 Mihomo**；只有订阅源不提供 Clash YAML（URI 列表 / sing-box JSON）时才回退到 `mihomo-core::compile_config` 生成一次。
- **运行时叠加而非改写**：Mihomo 启动时从原生订阅 YAML 复制到 `<work>/mihomo/config.yaml`，只叠加应用设置（端口、TUN、模式、日志级别、缺省 DNS、自定义规则、`external-controller`），订阅的 `proxies` / `proxy-groups` / `rules` / `rule-providers` 原样保留；单内核的旧订阅若缺少 `.mihomo.yaml`，首次切换时自动编译生成一次兼容副本。
- **前端接口稳定**：代理组、节点切换、测速、模式、连接、日志、规则、出站等命令签名不变，由适配层映射到 sing-box gRPC 或 Mihomo Clash REST API。
- **平台范围**：桌面端（Windows / Linux / macOS）支持双内核；移动端目前固定 sing-box（libbox 进程内实现）。
- **当前不并行运行两个内核**：两者会争用同一代理端口、API 端口、TUN 路由与系统代理，且前端只有一套运行态视图。

## 2. 分层设计

```
┌──────────────────────── 前端 Vue 3 ────────────────────────┐
│ 设置 → 内核：内核卡片、安装/版本/下载、切换确认             │
│ 代理 / 连接 / 日志 / 规则：继续消费统一模型                  │
│ 能力矩阵（activeCapabilities）控制显隐；内核名优先读目录     │
└───────────────────────────┬────────────────────────────────┘
                            │ Tauri commands + events（接口不变）
┌───────────────────────────▼────────────────────────────────┐
│ shared/proxy_service（桌面与移动端共用）                     │
│  - adapter.rs：KernelAdapter 契约 + adapter_for（穷尽 match）│
│  - commands.rs：统一 Tauri 命令门面（只做转发）              │
│  - kernels/singbox/：api → relay → 启动钩子 / 诊断 / 规则    │
│  - kernels/mihomo/：api / relay / quality / 启动钩子         │
│  - event_relay.rs：中继公共运行时（任务表/停止/退避/事件发射）│
│  - route_rule_reader / status：统一模型 + 解析               │
└───────────────┬──────────────────────────┬──────────────────┘
                │                          │
┌───────────────▼──────────┐  ┌────────────▼─────────────────┐
│ crates/kernel-contract   │  │ crates/mihomo-core           │
│ 内核标识 / 元数据 / 能力矩阵│ │ 节点、分组、规则、DNS、TUN    │
│ 目录条目 / 安装态类型     │  │ 编译与 YAML 校验              │
└──────────────────────────┘  └──────────────────────────────┘
                │
┌───────────────▼────────────────────────────────────────────┐
│ desktop（平台壳）                                           │
│  runtime：按适配器钩子准备配置 → 启进程 → 稳定校验 → 中继    │
│  ProcessManager：使用 kernel-contract 的启动参数            │
│  download / import / embedded / archive：元数据来自契约      │
│  switch：停旧 → 落库 → 拉新 → 失败回滚                      │
│  guard L1/L2：适配器 close_all_connections / fallback_to_auto │
│  TUN helper 协议 v2：携带内核副本；参数由 kernel-contract 派生│
└─────────────────────────────────────────────────────────────┘
```

### 2.1 `crates/kernel-contract`

- `KernelKind`：`sing-box` / `mihomo`（可扩展枚举，`ALL` 为静态切片），提供显示名、目录名、配置文件名、可执行文件名、仓库名；同时是内核静态元数据的唯一来源：
  - `parse_strict`（识别别名、未知值报错）与 `parse`（宽容回落默认内核）；`index` / `from_index` 供进程内缓存编码；
  - `version_args`（读取版本号参数）、`embedded_version_file_name`、`default_version`；
  - `launch_args`（启动参数：工作目录 + 配置文件）、`release_asset_name`（各平台 Release 资产名）；
  - `matches_release_executable`（发布包内可执行文件识别，兼容 Mihomo 的 `mihomo-windows-<arch>.exe`）；
  - `identity_markers`（手动导入时识别二进制的特征词）。
  桌面下载/归档/导入/嵌入/进程管理、共享配置校验与 TUN helper（`crates/singbox-tun-helper`）全部从这些方法派生，不再各自维护 `match`。
- `KernelCapabilities` / `KernelDescriptor` / `KernelCatalogEntry` / `KernelInstallation`：
  - 经 ts-rs 导出到 `src/types/generated/`；
  - 前端根据能力矩阵隐藏不支持的功能；`config_profile_editor` 控制设置页「高级」里的 sing-box 专属配置区（DNS/FakeDNS/TLS 等）。
- 能力矩阵：

| 能力 | sing-box | Mihomo |
| --- | --- | --- |
| TUN / 系统代理 | ✅ | ✅ |
| 代理组 / 测速 / 连接 / 日志 | ✅ gRPC | ✅ REST + WS |
| 单节点延迟测试 | ❌（gRPC 无对应 RPC） | ✅ `/proxies/{name}/delay` |
| 自定义规则 / 路由规则 | ✅ | ✅（编译到 YAML 规则） |
| 配置生成 / 高级参数编辑（`config_profile_editor`） | ✅ | ❌ |
| 出站总览 | ✅ | ✅ |
| 网络质量测试 | ✅ 内核原生 | ✅ 代理带宽回退 |
| STUN | ✅ | ❌ |
| 服务端点（Tailscale/USBIP/OpenConnect/OpenVPN） | ✅ | ❌ |
| 移动端 | ✅ | ❌ |
| 内嵌安装 | ✅ | ✅ |

### 2.2 `crates/mihomo-core`

纯逻辑 crate（禁止 tauri / sqlx / reqwest / tokio）：

- **`native.rs`（原生优先路径）**：
  - `is_native_subscription_yaml` 识别订阅原文是否可直接交给 Mihomo 运行；
  - `prepare_native_runtime_config(source_yaml, app_config, runtime, custom_rules)` 在原生 Clash YAML 上叠加运行时设置：端口/监听地址、`external-controller`（清空 `secret`）、`mode`、`log-level`、`ipv6`、TUN（按运行态启用或移除）、缺省 `dns` / `sniffer` / `geox-url`、自定义规则（插到 `MATCH` 之前）；
  - 订阅缺少 `proxy-groups` 或 `rules` 时补齐应用默认分组/规则；已有订阅分组与规则完整保留；
  - 应用显式开启的广告拦截与应用分组作为附加规则插入订阅规则之前；同名分组/规则不重复添加；
  - DNS 只补缺省项（`default-nameserver` / `nameserver` / `proxy-server-nameserver` / `direct-nameserver` / `fallback` 等），不覆盖订阅已有键；订阅显式 `dns.enable: false` 时保留关闭；
  - TUN 叠加映射 `inet6-address`（数组）与 `tun_dns_mode`（显式写同名 `dns-mode`，hijack → `dns-hijack`，native/disabled → 空 `dns-hijack`），并保留显式 `route-exclude-address`；Mihomo 1.19 顶层 `tun` 不接受 `inet4-address`（IPv4 地址由 `dns.fake-ip-range` 派生），不再输出该字段；
  - 不触碰 `proxies` 字段，兼容订阅自带的 `rule-providers` 等 Mihomo 特性。
- **`compile_config`（兼容回退）**：仅用于旧订阅或非 Clash 订阅源的一次性生成：
  - 节点：VMess / VLESS / Trojan / Shadowsocks / Hysteria / Hysteria2 / TUIC / AnyTLS / SOCKS / HTTP / WireGuard / Snell，含 TLS、uTLS、REALITY、WS / gRPC / H2 / HTTPUpgrade、端口跳跃、SS 插件、速率字段；
  - 分组：`selector → select`、`urltest → url-test`，内置 `direct → DIRECT`、`block → REJECT`，不可用成员自动剔除并回退 `DIRECT`；
  - 规则：`route.rules` → Mihomo 规则行（`GEOSITE` / `GEOIP` / `DOMAIN-*` / `IP-CIDR` / `PORT` 等），末尾补 `MATCH`；
  - DNS：国内解析器为主、境外 DoH 走默认代理组、`fallback-filter`、Fake-IP 地址段转换；
  - TUN：从活动配置的 `tun` inbound 生成；
  - 端点：mixed 端口、allow-lan、bind-address、mode、API 端口（`external-controller`）、`geox-url` 镜像与地理库自动更新；
  - 记录跳过节点与告警，不因单个不兼容节点废掉整份配置。
- `parse_yaml` 供规则页读取与前端校验复用。

### 2.3 运行时隔离

| 项目 | sing-box | Mihomo |
| --- | --- | --- |
| 工作目录 | `<work>/sing-box/` | `<work>/mihomo/` |
| 可执行文件 | `sing-box(.exe)` | `mihomo(.exe)` |
| 启动参数 | `run -D <dir> -c <config.json>` | `-d <dir> -f <config.yaml>` |
| 配置校验 | `check --config <json>` | `-t -f <yaml>` |
| 版本读取 | `version` | `-v` |
| 下载包 | `sing-box-<ver>-<os>-<arch>.*` | `mihomo-<os>-<arch>-v<ver>.zip/.gz` |
| 版本列表 | `SagerNet/sing-box` | `MetaCubeX/mihomo` |
| 控制 API | gRPC-Web `127.0.0.1:<api_port>` | REST `127.0.0.1:<api_port>` |

`AppConfig.active_kernel` 持久化活跃内核；`kernel_selection` 维护进程内缓存，供同步路径（路径解析、进程名扫描、TUN helper）读取。数据库 `app_config.active_kernel` 列带默认值 `sing-box`，旧库由 `ensure_columns` 自动补列。

#### 配置产物与路径

| 产物 | 路径 | 说明 |
| --- | --- | --- |
| sing-box 主配置 | `active_config_path`（`sing-box/configs/subscription-x.json`） | 订阅解析/设置补丁/自定义规则注入的宿主 |
| Mihomo 原生订阅配置 | 与主配置同目录的 `subscription-x.mihomo.yaml` | Clash YAML 直接落盘；无原生源时兼容编译生成一次 |
| Mihomo 运行时配置 | `<work>/mihomo/config.yaml` | 每次启动从原生 YAML 叠加运行时设置生成，可随时重建 |

订阅下载/刷新流程：

1. 生成模式优先用 Clash UA 拉取，同时解析节点生成 sing-box JSON；
2. 若响应是原生 Clash YAML（或 base64 封装）→ 直接写入 `*.mihomo.yaml`（`NativeArtifactSource::Subscription`）；
3. 否则（URI 列表 / sing-box JSON）→ 回退 `mihomo-core::compile_config` 生成（`ConvertedFallback`）；
4. 原始配置模式：sing-box JSON 按原逻辑只改端口；Clash YAML 直接作为 Mihomo 原生配置，同时为 sing-box 生成兼容配置；双格式订阅通过 Clash UA 额外拉取一次；
5. 删除/回滚订阅时同步清理或恢复 `*.mihomo.yaml` 与 `.bak`。

#### 订阅自动选择内核

- `Subscription.preferred_kernel` 记录订阅源原生格式对应的首选内核：
  - 原生 Clash / Mihomo YAML（含 base64 封装）→ `mihomo`；
  - sing-box JSON（含 base64 封装）→ `sing-box`；
  - URI 节点列表等通用格式 → `null`，沿用当前活跃内核。
- 添加、使用、刷新、回滚订阅时前端调用 `set_active_config_path(..., autoSelectKernel: true)`；后端在应用配置前通过 `KernelRuntime::select_kernel` 检查订阅首选内核：
  - 桌面端目标内核已安装且与当前不同：先停旧内核、落库新内核与版本、刷新缓存，再由配置应用流程用目标内核启动一次；返回 `active_kernel` / `kernel_switched` / `preferred_kernel`。
  - 目标内核不可用或切换失败：保持当前内核，使用已生成的兼容配置运行，返回 `kernel_fallback` 供前端提示。
  - 移动端只有进程内 sing-box，Mihomo 偏好保持当前内核并用兼容配置运行。
- 启动恢复调用 `setActiveConfig` 时不传 `autoSelectKernel`，避免覆盖用户手动选择的内核；用户主动添加/切换/刷新订阅时才自动选择。
- 前端同步结果为 `applySubscriptionSelection(path, kernel, version)` 一次写入 AppStore，避免自动保存用旧路径/旧内核互相覆盖；订阅卡片展示首选内核标签。
- 自动更新刷新当前订阅时先回写 `preferred_kernel` 再应用配置，因此订阅格式变化也会按新格式选择内核。

### 2.4 Mihomo API 映射

实现位于 `src-tauri/src/shared/proxy_service/kernels/mihomo/`：`api.rs`（Clash REST 与模型映射）、`relay.rs`（轮询 + WebSocket 中继）、`quality.rs`（带宽回退）。

| 前端命令 / 能力 | Mihomo 端点 | 映射说明 |
| --- | --- | --- |
| 版本 | `GET /version` | 去掉 `v` 前缀 |
| 代理组 | `GET /proxies` | 有 `all` 的条目 → `Group`；延迟取 `history` 末项 |
| 选择节点 | `PUT /proxies/{group}` `{name}` | 直接透传 |
| 整组测速 | `GET /group/{group}/delay` | URL 取 `singbox_urltest_url`，超时 5s |
| 单节点测速 | `GET /proxies/{name}/delay` | 仅 Mihomo；sing-box gRPC 无对应 RPC |
| 模式 | `GET/PATCH /configs` | `rule/global/direct` |
| 连接 | `GET /connections`、`DELETE /connections[/{id}]` | 映射为既有 `ConnectionsPayload` |
| 流量 | `/connections` 总量差分 | 每秒推送 `traffic-data`（首帧只建立基线） |
| 内存 | `WS /memory` | 映射为 `memory-data`（首页内存/连接页消费） |
| 日志 | `WS /logs?level=info` | 映射为 `log-data` 并剥离 ANSI |
| 出站列表 | `GET /proxies` | 平铺为 `OutboundList` |
| 路由规则 | 读编译后的 `config.yaml` | 映射为 `RouteRuleList` |
| 服务状态 / 弃用告警 | `/version` / 空集合 | 仅用于兼容命令 |
| 网络质量测试 | 本地 mixed 入口循环下载 Google 静态图片 / 向 Google 204 端点上传 | Mihomo 回退实现；精度字段填 0 |

事件中继：`kernels/mihomo/relay.rs` 启动四个任务（连接/流量每秒轮询、代理组 1.5 秒轮询并去重推送、日志 WebSocket 自动重连、内存 WebSocket），公共的任务表/停止通知/重连退避/事件发射在 `proxy_service/event_relay.rs`，与 `kernels/singbox/relay.rs` 共用同一组 Tauri 事件名。

### 2.5 切换与回滚

`set_active_kernel(kernel)`：

1. 严格校验内核标识并检查目标内核已安装且版本可读；
2. 若当前内核在运行：走完整 `stop_kernel`（停守护、排空 API、清理事件中继、停进程）；
3. 更新 `active_kernel` 与活跃版本记录，刷新缓存；
4. 原状态为运行中时调用 `orchestrated_start_kernel` 拉起目标；
5. 启动失败：停止残留目标进程、恢复原内核配置并重新拉起，返回明确错误。

前端切换确认框提示连接会短暂中断；切换成功后同步 AppStore 字段，避免自动保存把旧值写回后端。

**守护自愈**：`guard` 检测到「进程活着但代理链路失败」时按 L1 → L2 → L3 升级。L1/L2 委托给适配器：`close_all_connections`（sing-box 走 gRPC / Mihomo 走 Clash REST `DELETE /connections`）与 `fallback_to_auto_group`（sing-box 切「手动切换 → 自动选择」，Mihomo 把包含首个 url-test 组的 selector 切到该组），返回被切掉的原节点 tag 由守护层统一上报事件。L3 必须真正停掉旧内核再重新拉起（`stop_kernel_keep_guard` 保留守护循环，避免在守护任务内 abort 自己）；旧实现复用普通启动命令，进程仍在运行时会直接返回「内核已在运行中」，导致隧道假死时永远不重启。

**启动生命周期钩子**：`runtime.rs` 的启动流程只做通用编排（解析运行态 → 适配器 `prepare_start` → `resolve_start_config_path` → 启动进程 → 稳定校验 `startup_max_checks` → `start_event_relay`）；sing-box 的 JSON 配置生成/端口/入站/DNS/日志滚动与 Mihomo 的运行时 YAML 叠加分别位于两个适配器。

### 2.7 内核适配器（`KernelAdapter`）

`src-tauri/src/shared/proxy_service/` 的分层：

```
proxy_service/
  adapter.rs        # KernelAdapter trait + adapter_for(kind) 穷尽 match + active_adapter()
  commands.rs       # 统一 Tauri 命令门面（签名不变，只做转发）
  event_relay.rs    # 中继公共运行时：任务表 / 停止通知 / 清理纪元 / 重连退避 / 统一事件发射
  route_rule_reader.rs / status.rs / custom_rule_crud.rs / platform_policy.rs
  kernels/
    mod.rs
    singbox/{mod.rs, api.rs, relay.rs}     # gRPC 控制面 + server-streaming 中继
    mihomo/{mod.rs, api.rs, relay.rs, quality.rs}  # Clash REST + 轮询/WS + 带宽回退
```

- **契约范围**：控制面（版本、分组、选节点、测速、单节点延迟、连接关闭、模式、出站、日志清理/级别、服务状态）、诊断（`probe_api`、网络质量测试、STUN、`is_api_ready`）、路由规则读取、订阅页当前配置文本、健康检查配置路径、启动钩子（`prepare_start` / `resolve_start_config_path` / `startup_max_checks` / `start_event_relay`）、自愈 L2（`fallback_to_auto_group`）、配置校验（`validate_config` / `validate_config_file`）。
- **分派方式**：Tauri 命令、`kernel_get_status_enhanced_v2`、`mode.rs`、`guard.rs`、`runtime.rs`、`process/manager.rs` 全部通过 `adapter_for(kind)` / `active_adapter()` 取实现；`active_adapter()` 读取 `kernel_selection::cached_kind()`（不再每条命令读库）。`adapter_for` 对 `KernelKind` 做穷尽 `match`，新增枚举变体时编译器强制补全。
- **平台维度**：`KernelRuntime` 仍负责「桌面外置进程 / 移动端进程内 libbox」的平台接缝；`KernelAdapter` 负责「内核控制面与生命周期」的差异。桌面端两个适配器均可用，移动端只注册 sing-box 适配器（`kernels::mihomo` 为 `#[cfg(desktop)]`）。
- **启动失败归因**：`prepare_start` / `resolve_start_config_path` 返回 `LaunchFailure { code, message, source, detail }`，由 `runtime.rs` 原样上报 `kernel-error` 事件（保留原有的错误码 / 提示文案 / 阶段 source）。

## 3. 下载、导入与安装态

### 2.6 TUN 辅助服务

- 协议版本升至 **v2**；请求增加可选 `kernel` 字段（`sing-box` / `mihomo`）。
- helper crate 依赖 `kernel-contract`：内核副本路径、可执行文件名、启动参数与配置格式（`.json` 内核清洗日志/缓存输出，YAML 内核原样以 0600 临时副本传入）全部由 `KernelKind` 派生，新内核安装到 helper 目录即被自动发现。
- 安装脚本（macOS LaunchDaemon / Linux systemd / Windows Service）复制当前已安装的所有内核到特权目录。
- `ping` 按请求内核返回对应副本的 SHA-256，`helper_ready_for_current_kernel` 只校验活跃内核副本。
- `start` 按内核选择可执行文件与参数；sing-box 配置继续做日志/缓存路径清洗，Mihomo YAML 以 0600 临时副本传入，缓存与地理库写入其用户工作目录。
- Mihomo TUN 叠加映射应用里的 `tun_ipv6` / `tun_dns_mode` / `mtu` / `auto_route` / `strict_route` / 排除地址；`dns_mode` 显式写为 `hijack` / `native` / `disabled`，仅 hijack 写 `dns-hijack`（其余写空数组覆盖默认劫持）；IPv4 TUN 地址由 Mihomo 按 `dns.fake-ip-range` 派生。
- Windows helper 在做完路径归属校验后剥离 `fs::canonicalize` 产生的 `\\?\` 扩展长度前缀再传给内核（Mihomo 用 `/` 拼接地理库路径，带前缀会被 Windows 判为非法路径直接退出）；内核 stdout 与 stderr 统一重定向到 `<work>/<内核目录>/sing-box-stderr.log`（Mihomo 日志写 stdout）。helper 版本变更时需同步 `tun_service.rs::HELPER_VERSION`，否则已有安装不会触发更新。
- 清理逻辑同时识别 helper 目录与旧版用户目录中的各内核进程（进程名来自 `KernelKind::ALL` 的可执行文件名）。
- 启动阶段只调用 `recover_tun_service` 做无提权静默恢复（仅尝试启动已注册到 SCM 且未响应的服务），不再自动弹 UAC 安装/更新；安装与更新由用户开启 TUN 时的 `ensure_tun_service` 显式授权流程负责。
- Windows 安装脚本为服务配置 SCM 失败恢复动作（3 次 `restart`，间隔 3 秒）并给安装用户 SID 授予启动/查询权限（`CCLCSWRP`）；`ensure_installed` 在提权前同样先尝试无提权启动已注册服务。

## 3. 下载、导入与安装态

- `download_kernel(version?, kernel?)`：支持按内核生成发布资产 URL（`gh-proxy.com` 优先，`v6.gh-proxy.com` / `ghfast.top` / `ghproxy.net` 与 GitHub 原站回退）；单源等待响应头超时 12s、数据流空闲超时 15s，非最后源前 12s 平均速度低于约 32 KB/s 会切换下一个源；`.gz` 单文件走 gzip 解压；Mihomo Windows zip 内的 `mihomo-windows-<arch>.exe` 自动识别并重命名为 `mihomo.exe`；更新非运行内核不会中断当前网络。下载进度事件额外携带 `downloaded_bytes` / `total_bytes` / `speed_bps`，前端用人类可读单位显示已下载/总量与实时速度，后端事件按 150ms 节流避免高频 IPC。
- `import_kernel_executable(file_path, kernel?)`：支持可执行文件与 zip / tar.gz / tgz / tar / gz，按内核校验版本输出与文件名提示；Mihomo zip 同样按发布包命名识别。
- `get_kernel_catalog`：返回当前平台支持的内核列表、活跃标记、安装态、版本、路径与能力矩阵。
- `get_kernel_installation(kernel?)` / `check_kernel_version(kernel?)`：默认活跃内核，可指定目标内核。
- **双内核内嵌安装**：`scripts/fetch-kernel.mjs` 默认同时拉取 sing-box 与 Mihomo，并分别写入 `sing-box(.exe)` + `version.txt`、`mihomo(.exe)` + `mihomo-version.txt`；`scripts/kernel-targets.mjs` 将四个文件全部注入 Tauri 资源映射。应用启动与 `check_kernel_version(kernel?)` 会分别调用 `embedded::ensure_embedded_kernel_for` 为两个内核补齐/升级本地副本（独立目录、独立版本文件、独立二进制版本探测），非活跃内核安装不会覆盖活跃内核的 `installed_kernel_version` 缓存。Mihomo 资源命名对应上游 `MetaCubeX/mihomo` 发布资产（Windows `.zip`、Linux/macOS 单文件 `.gz`）。

## 4. 前端

- `appConfigSchema` 新增 `active_kernel`（55 个字段）。
- `KernelStore` 新增：`catalog`、`activeKernel`、`switchingKernel`、`activeCapabilities`、按内核版本缓存（`latestByKernel` / `releasesByKernel`）、`switchActiveKernel()`、`refreshCatalog()`。
- 设置 → 内核：内核卡片（当前运行 / 已安装 / 未安装）、选中内核的安装状态与告警、版本选择与下载/导入均作用于选中内核；点击已安装的非活跃内核弹出切换确认并重启。
- 诊断卡片按能力矩阵隐藏 Mihomo 不支持的「网络质量测试」与「服务端点」区域。
- 四语言文案同步（zh-CN / en-US / ja-JP / ru-RU）。

## 5. 新增内核扩展指南

> 编译器强制点：`KernelKind` 新增变体后，`kernel-contract` 内的 `match`（显示名/目录/配置名/可执行名/仓库/元数据）与 `adapter_for` 会编译报错，按提示补全即可；其余位置不再需要散落的 `if kernel == ... else sing-box`。

1. **契约**：在 `crates/kernel-contract` 的 `KernelKind`（含 `ALL`）、`parse_strict`、`capabilities_for`、`descriptors` 与各元数据方法（`version_args` / `launch_args` / `release_asset_name` / `matches_release_executable` / `identity_markers` / `embedded_version_file_name` / `default_version`）中注册新内核；运行 `cargo test -p kernel-contract` 重新生成 `src/types/generated/`。
2. **配置核心**：新建纯逻辑 crate（如 `crates/<kernel>-core`）实现原生配置的读取 / 运行时叠加 / 校验；如支持订阅直出原生格式，在 `subscription_service` 的首选内核识别与双产物落盘里接入。
3. **适配器**：新建 `src-tauri/src/shared/proxy_service/kernels/<id>/`（参考 `singbox/` 与 `mihomo/`），实现 `KernelAdapter`；在 `kernels/mod.rs` 注册模块（移动端不支持的加 `#[cfg(desktop)]`），并在 `adapter_for` 补 `match` 分支。控制 API 映射到既有模型（`Groups` / `OutboundList` / `ConnectionsPayload` / `ClashModeStatus` 等），事件中继复用 `event_relay` 的公共运行时与统一事件名。
4. **启动钩子**：启动前配置准备写进适配器 `prepare_start` / `resolve_start_config_path`（返回 `LaunchFailure` 保留错误码与阶段）；`startup_max_checks` 描述首次启动的稳定窗口；`validate_config_file` 供进程管理器 spawn 前校验；如需新增错误码/文案在 `runtime.rs` 的失败归类中补充。
5. **桌面元数据复用**：下载（`download.rs` → `release_asset_name` / `default_version`）、归档识别（`archive.rs` → `matches_release_executable`）、导入校验（`import.rs` → `version_args` / `identity_markers`）、内嵌安装（`embedded.rs` → `embedded_version_file_name`）、进程参数（`manager.rs` → `launch_args`）与 TUN helper（`crates/singbox-tun-helper`，副本路径/启动参数/配置格式取自契约）会自动覆盖新内核；仅当需要新的资产布局时再扩展契约方法。
6. **脚本与前端**：`scripts/fetch-kernel.mjs` / `scripts/kernel-targets.mjs` 目前各自维护发布资产命名，新增内核时需同步它们（后续可收敛为共享清单）；前端更新 `src/utils/kernel.ts` 的 `KERNEL_KINDS` 与四语言文案，内核卡片与显示名从内核目录（`catalog`）自动生效，功能显隐由能力矩阵驱动。为新命令更新 `scripts/tauri-commands.baseline.json`。

## 6. 已知限制

- 移动端仅支持 sing-box（Mihomo 为外置进程模型）。
- Mihomo 不提供 STUN、服务端点 API；网络质量测试为本地 mixed 入口的代理带宽回退，不是内核原生测量，精度字段固定为 0，`outboundTag` / `http3` / `serial` 不参与。
- 单节点延迟测试仅 Mihomo 提供（`/proxies/{name}/delay`）；sing-box 1.14 gRPC 没有对应 RPC，前端按 `node_delay_test` 能力隐藏按钮。
- Mihomo 首次启动需下载 GeoSite / GeoIP 数据（已配置 `gh-proxy` 镜像），首次稳定窗口放宽至约 3 分钟；后续启动直接复用工作目录缓存。
- Mihomo 原生订阅直接保留 `proxies`、`proxy-groups`、`rules`、`rule-providers`；仅当订阅源不提供 Clash YAML 时才走节点字段映射回退，暂不支持的节点会被跳过并在日志中列出。
- **应用设置叠加是附加式的**：广告拦截/应用分组规则插在订阅规则之前，订阅自己的 `rules` 仍保留；DNS 只补缺省项，不覆盖订阅已有 nameserver / fallback / fake-ip，显式 `dns.enable: false` 保持关闭。
- 旧订阅（升级前创建、只有 `.json`）在首次切换到 Mihomo 时会由 `mihomo-core::compile_config` 生成一次 `*.mihomo.yaml` 兼容副本；刷新订阅后即改为原生 YAML。
- 订阅页「查看/编辑当前配置」在 Mihomo 下读取原生 Clash YAML；保存时会按原生 YAML 重新生成兼容的 sing-box JSON。

## 7. 验证

- `cargo test -p kernel-contract -p mihomo-core`：契约、原生 Mihomo YAML 运行时叠加、应用设置/DNS/TUN 叠加、兼容回退编译、规则/节点/DNS 映射。
- 设置 `MIHOMO_BIN=<真实 mihomo 可执行文件>` 后运行 `cargo test -p mihomo-core compiled_yaml_passes_real_mihomo_check_when_binary_is_provided`，用真实 `mihomo -t` 校验生成 YAML。
- 全量门禁：`pnpm lint`、`pnpm type-check`、`pnpm format:check`、`pnpm test:i18n`、`pnpm test`、`pnpm test:scripts`、`pnpm test:kernel-targets`、`cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`node scripts/verify-core-tests.mjs`。
