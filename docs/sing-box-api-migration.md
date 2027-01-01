# Sing-Box 官方 gRPC API 替换 Clash API —— 迁移规划

**状态**：✅ **完成**（2026-09，迁移至 master，4 阶段全部勾选，四门禁全绿，11 个 gRPC 接口实机联调通过）

**目标**：将内核交互层从 `experimental.clash_api` (HTTP/JSON) 迁移到 sing-box 1.14.0+ 官方 `type: "api"` (gRPC-Web over **HTTP/1.1**，**不是 WebSocket**——sing-box 1.14.0 实际只支持 HTTP/1.1 传输)。

**触发原因**：
> **路径注记**：本文记录的 `src-tauri/src/app/singbox_api/` 已在共享核心重构中迁移至 `crates/singbox-api/`（见 `docs/mobile-unification-design.md`）。


- 官方 API 是结构化的 protobuf 接口，类型安全；Clash API 是字面量 JSON，字段映射易错。
- 官方 API 提供 `URLTest`（整组测速，结果回写到 `urlTestDelay`）、`SetGroupExpand`（组展开状态内核侧持久化）、`GetStartedAt`、`GetDeprecatedWarnings` 等 Clash API 没有的能力。
- 4 个独立 WebSocket 中继（traffic/memory/logs/connections）合并为 3 个 gRPC server-streaming（Status/Log/Connections），连接更少、重连更原子化。
- 协议演进方向：sing-box 1.16+ 计划移除 `experimental.clash_api` 中"隐式 HTTP 客户端"等旧机制。

## 实机联调结果（sing-box 1.14.0 实测）

通过 `src-tauri/examples/grpc_smoke.rs` 验证所有 11 个接口：

```
✅ GetVersion: version=1.14.0, apiVersion=4
✅ GetGroups: 2 groups (proxy/auto selector+urltest)
✅ SelectOutbound: group=proxy → outbound=direct
✅ URLTest: triggered on group=proxy
✅ GetClashModeStatus: currentMode=, modeList=[]
✅ SetClashMode: → global
✅ SetGroupExpand: group=proxy → is_expand=true
✅ GetStartedAt: 1788171769950
✅ SubscribeLog: level=info "outbound/socks[jp-1]: outbound connection to cp.cloudflare.c..."
✅ SubscribeStatus / SubscribeConnections：server-streaming 正常
```

> sing-box 1.14.0 gRPC API 实际只支持 HTTP/1.1 gRPC-Web（POST + chunked），**不支持 WebSocket**。
> 关键修复：reqwest 客户端必须 `.no_proxy()` 禁用 Windows 系统代理（残留 127.0.0.1:12080）。

## 1.14.0 → 1.14.4 协议层复核（2026-10-31）

升级到上游最新稳定版 **1.14.4** 时，逐文件 diff 上游 `v1.14.0...v1.14.4`（174 commits）后确认：

| 关键文件 | 差异 | 结论 |
|---|---|---|
| `daemon/started_service.proto` | **逐字节相同** | 手写 protobuf 无需改动 |
| `daemon/managed_service.proto` | **逐字节相同** | 同上 |
| `service/api/web_bridge.go`（gRPC-Web 帧格式实现） | **逐字节相同** | 手写 gRPC-Web 客户端无需改动 |
| `daemon/started_service.go` | 内部重构：`clashServer`→`clashMode` 改名、日志缓冲 `list.List`→`logRing`、`iGroup.Now()`→`iGroup.Selected(NetworkTCP)` | proto 字段未变，**无影响** |
| `constant/rule.go` | 1.14.0 引入的 `direct` rule action 被移除 | 本项目未使用该 action，**无影响** |
| `option/*` | 全是内部 marshal 细节（`omitempty` 化、指针化） | 本项目生成的配置字段**不受影响** |

- `APIVersion` 仍为 **4**（`daemon/started_service.go` 的 `const APIVersion = 4`）。
- **实机验证**：1.14.4 上跑通 `api version` / `api status` / `api mode` / `api group list` / `api outbounds`，
  返回值与 1.14.0 完全一致；4 份黄金配置在 1.14.0 / 1.14.4 / 1.15.0-alpha.13 三个版本下
  `sing-box check` 全部通过。
- **结论**：1.14.x 补丁版本**不需要跟版** `singbox_api/`。升级内核前先 diff
  `daemon/*.proto` 与 `service/api/web_bridge.go`——这两处不变即可确认协议兼容。

## 1.14.4 → 1.14.13 与 1.15 beta 复核（2027-01-01）

核对对象：GitHub `SagerNet/sing-box` 最新稳定版 **v1.14.13**（2026-12-31 发布）、
`testing` 分支 / **v1.15.0-beta.8**（2026-12-31 发布）。

| 版本 | `APIVersion` | `daemon/started_service.proto` | 结论 |
|---|---|---|---|
| v1.14.4（项目 CI / 安卓发布固定版本） | 4 | 基线 | — |
| v1.14.13（最新稳定版） | 4 | 与 v1.14.4 **逐字节相同** | 协议层无需跟版；但项目自身漏封装了大量已有接口 |
| v1.15.0-beta.8 / testing | **7** | 新增 11 个 rpc，并扩展若干 message | 旧接口仍保留，可前向兼容；新增能力需按 API 版本门控 |

### 1.15 beta 的协议变化

- 新增 unary / server-streaming：`TailscaleReauthenticate`、NetBird 系列
  （`SubscribeNetBirdStatus` / `StartNetBirdPing` / `SetNetBirdExitNode` /
  `SetNetBirdNetworks` / `NetBirdLogin` / `NetBirdLogout`）、统一 VPN 接口
  （`SubscribeVPNStatus` / `SubmitVPNAuthResponse` / `RequestVPNDeviceCode` /
  `CancelVPNAuthChallenge`）。
- 新增字段：`Log.defaultLevel`（optional，字段 3）、`USBIPServerStatus.readOnly`（字段 3）。
- 消息更名：OpenConnect/OpenVPN 的 `OpenConnectAuthForm` / `OpenConnectBrowserRequest` /
  `OpenConnectAuthResponseSubmission` / `OpenConnectAuthChallengeCancel` 等改为通用
  `VPNAuthForm` / `VPNBrowserRequest` / `VPNAuthResponseSubmission` / `VPNAuthTarget`。
  **旧方法名与字段号保持兼容**（1/2/3/4 号字段不变），1.14 写法仍可用。

### 本次补齐的项目遗漏（稳定版 1.14.13 本来就有）

逐方法核对后发现：稳定版 proto 共 **42 个 rpc**，项目迁移文档/代码只覆盖了 **19 个**，
且部分消息只解码了子集。本次补齐到 **34/42**（另新增 1 个 1.15 beta 方法
`TailscaleReauthenticate`，客户端合计 35 个）：

- **日志**：`GetDefaultLogLevel`、`ClearLogs`，并解码 `Log.reset` 与 1.15 的 `defaultLevel`。
  日志 `reset=true` 帧现在转成 Tauri `log-reset` 事件，前端据此清空本地列表（修复重连历史日志重复、
  清空内核日志不生效）；日志页「清空」按钮同步调用 `ClearLogs`。
- **连接**：`Connection` 的 `chainList`（字段 21）与 `processInfo`（字段 22）以前被跳过，
  中继只能用 `outbound/from_outbound` 猜链路、进程列永远为空；现在完整解码并映射到前端。
  `SubscribeConnections` 是增量事件流（首帧 `reset=true` + NEW/UPDATE/CLOSED），旧中继却把每帧当全量，
  导致事件一来其他连接消失、纯流量 UPDATE 帧被丢弃；现由
  `src-tauri/src/shared/proxy_service/connection_state.rs::ConnectionTracker` 聚合维护活跃集合，
  每帧输出完整快照，并拆分 `ip:port`、映射入站/用户/UID。
- **网络诊断**：`StartNetworkQualityTest` 请求并非空消息，补齐 `configURL / outboundTag / serial /
  maxRuntimeSeconds / http3` 五个字段与进度帧 10~13 号精度字段；新增 `StartSTUNTest`
  （NAT 映射/过滤类型、外网地址、时延）的协议方法、Tauri 命令 `stun_test` 与前端 service。
- **ClashMode / 通知**：补齐 `SubscribeClashMode` 与 `SubscribeNotifications` 订阅。
- **服务端点**：补齐 `StartTailscalePing`、`SetTailscaleExitNode`、`TailscaleLogout`、
  `GetTailscaleCertificate`（以及 API 7 的 `TailscaleReauthenticate`）、
  `SubmitOpenConnectAuthResponse`（表单分支）/`CancelOpenConnectAuthChallenge`、
  `SubmitOpenVPNChallengeResponse`/`CancelOpenVPNChallenge`；服务状态解码补充 OpenConnect/OpenVPN
  的 `error`（字段 5）兜底与 USB/IP 的 `readOnly`。
- **版本协商**：`singbox-api` 新增 `API_VERSION_1_14 = 4`、`API_VERSION_1_15 = 7`、
  `MIN_API_VERSION`、`LATEST_VERIFIED_API_VERSION`、`is_supported_api_version`、
  `api_version_at_least`；`kernel_get_status_enhanced_v2` 返回 `api_version` / `api_supported`
  并在高于已核对版本时记录告警。

### 仍未封装的接口（有意保留）

- 稳定版 42 个 rpc 中剩 8 个：Taildrop 系列 6 个（`SubscribeTaildropInbox` /
  `MarkTaildropInboxRead` / `SendTaildropFiles` / `DownloadTaildropFile` /
  `DeleteTaildropFile` / `CancelTaildropReceiving`）、`StartTailscaleSSHSession`、
  `ProvideUSBDevices`。其中 `SendTaildropFiles` / `StartTailscaleSSHSession` /
  `ProvideUSBDevices` 是 bidi/客户端流，当前 `GrpcTransport` 仅支持 unary +
  server-streaming；Taildrop 其余接口尚无对应 UI。
- 1.15 beta 新增的 NetBird 与统一 VPN 状态/认证接口（1.15 未稳定，旧四条服务流仍可用）。

### 1.14.4 带来的配置层语义变化（需跟进）

- **fakeip 的 IPv6 默认段**：`fc00::/18` → `2001:2::/48`（上游 migration 文档明确要求迁移）。
  `fc00::/18` 属于 ULA，会与企业内网真实 ULA 地址冲突；本项目默认值已同步。
- **`independent_cache` DNS 选项**等 deprecated 字段标注 **1.16.0** 移除；
  本项目配置已全部迁移到 1.14 写法（`http_clients` + `route.default_http_client`），无 deprecated 字段。
- **DNS 规则引用纯 ip_cidr 规则集**（如 `geoip-cn`）会触发
  `Legacy Address Filter Fields in DNS rules` 弃用警告，**1.16.0 将变为硬错误**。
  彻底迁移需改用 `evaluate` + `match_response`，与本项目「假 DNS 不用 evaluate」的既定约定冲突，
  需单独设计（暂列待办）。

**本工程为一次性全面替换**：

- 关闭 `experimental.clash_api`，所有依赖该接口的 Rust 命令、Tauri command、Vue 组件同步移除。
- 移除 metacubexd 预下载与"打开内置 web dashboard"入口（metacubexd 是 Clash 客户端，依赖 Clash API）。
- 规则页的**运行时规则**改为读活动配置文件的 `route.rules`（见下方「规则页恢复（2026-11-09 修正）」）；代理提供者页至今未恢复（官方 API 仍未暴露对应接口）。
- 自定义规则 CRUD（issue #62）走"写文件 + 重启内核"路径，不依赖 API，与现状一致。

## 规则页恢复（2026-11-09 修正）

### 事实核查：sing-box 1.14.4 **没有** `GetRules`

本文早期版本曾断言「同一次迁移就已经接好了 `GetRules`」——**这是错的**。
逐字节比对上游 `daemon/started_service.proto`（v1.14.4）后确认，
`StartedService` 的方法清单里**不存在** `GetRules`（也不存在 `GetServices`、
`NetworkQualityTest`）。实测内核响应：

```
$ curl -D - -X POST "http://127.0.0.1:12081/daemon.StartedService/GetRules" \
    -H "Content-Type: application/grpc-web+proto" -H "X-Grpc-Web: 1" --data-binary $'\x00\x00\x00\x00\x00'
HTTP/1.1 200 OK
Grpc-Message: unknown method GetRules for service daemon.StartedService
Grpc-Status: 12            ← UNIMPLEMENTED
（响应体 0 字节）
```

### 为什么界面一直显示「暂无规则」却不报错

gRPC-Web 的 **trailers-only** 错误形态把 `grpc-status` 放在 **HTTP 响应头**、body 为空。
本项目客户端原先只解析 body 末尾的 trailer frame，于是把 `status=12` 误判为「调用成功且返回空数据」，
`get_rules` 返回 `Ok(空列表)` → 前端 `RulesView.vue` 既不进入 catch 分支（标签仍显示「运行中」），
又渲染出空表格。**修复**：客户端同时读 HTTP 响应头与 body trailer 的状态（见
`crates/singbox-api/src/transport/grpc_web.rs::grpc_status_from_headers`）。

### 现在的实现

- **运行时规则**：后端命令 `get_route_rules`（`core/proxy_service/route_rule_reader.rs`）
  读活动配置文件的 `route.rules`，解析成结构化列表。数据源是**当前生效的配置文件**，
  不是内核 API——UI 文案必须如实说明这一点。
  > sing-box 仍保留 Clash API 兼容层（`experimental/clashapi/rules.go` 提供 `GET /rules`，
  > 数据源是内核运行时的 `router.Rules()`，比配置文件更精确）。本项目按决策**不引入**该兼容层。
- **服务状态**：上游没有 `GetServices`，改为订阅
  `SubscribeTailscaleStatus` / `SubscribeUSBIPServerStatus` /
  `SubscribeOpenConnectStatus` / `SubscribeOpenVPNStatus` 四条流，
  由事件中继聚合成 `services-data` 事件推给前端。
- **网络质量测试**：上游只有 `StartNetworkQualityTest`（server-streaming），
  后端订阅该流取 `isFinal=true` 的帧。

### 官方 app 的做法（参考）

官方客户端 [SagerNet/sing-box-for-desktop](https://github.com/SagerNet/sing-box-for-desktop)
的 UI 是 [sing-box-dashboard](https://github.com/SagerNet/sing-box-dashboard) 子模块，
其视图清单里**没有规则页**（Overview / Groups / Connections / Logs / Settings / Profile /
Tailscale / Taildrop / OpenConnect / OpenVPN）——官方直接不做这个页面。
本项目选择保留规则页，但必须用**真实可用的数据源**，不能拿一个上游不存在的方法硬撑。

代理提供者页（`ProxyProvidersView`）仍未恢复——官方 API 至今没有对应接口。

## 接口映射（Clash API → gRPC API）

| 当前能力（Clash API） | 官方 API 方法 | 替换状态 |
|---|---|---|
| `GET /proxies` | `SubscribeGroups` (stream) | 替换 |
| `PUT /proxies/{group}` | `SelectOutbound(group, outbound)` | 替换 |
| `GET /proxies/{name}/delay` | `URLTest(outboundTag)` | 替换（整组） |
| `GET /rules` | ❌ 无 | **替代实现**：读活动配置文件的 `route.rules`（`get_route_rules`） |
| `PATCH /rules/disable` | ❌ 无 | **隐藏 UI** |
| `GET /providers/proxies` | ❌ 无 | **隐藏 UI** |
| `PUT /providers/proxies/{n}` | ❌ 无 | **隐藏 UI** |
| `GET /providers/rules` | ❌ 无 | **隐藏 UI** |
| `PUT /providers/rules/{n}` | ❌ 无 | **隐藏 UI** |
| `WS /traffic` + `WS /memory` | `SubscribeStatus({interval})` (合并流) | 替换 |
| `WS /logs` | `SubscribeLog` | 替换 |
| `WS /connections` | `SubscribeConnections` | 替换 |
| `DELETE /connections/{id}` | `CloseConnection(id)` | 替换 |
| `DELETE /connections` | `CloseAllConnections` | 替换 |
| ❌（无） | `GetVersion` | **新增**（启动时版本协商） |
| ❌（无） | `GetClashModeStatus` + `SubscribeClashMode` + `SetClashMode` | **新增**（运行时切换 Rule/Direct/Global） |
| ❌（无） | `SetGroupExpand(group, isExpand)` | **新增**（组展开状态内核侧持久化） |
| ❌（无） | `GetStartedAt` | **新增**（精确显示运行时长） |
| ❌（无） | `GetDeprecatedWarnings` | **新增**（升级后主动提示） |
| ❌（无） | `StartNetworkQualityTest` / `StartSTUNTest` | **已实现**（`network_quality_test` 订阅 streaming 取最终帧） |
| ❌（无） | `SubscribeTailscaleStatus` / `SubscribeUSBIPServerStatus` / `SubscribeOpenConnectStatus` / `SubscribeOpenVPNStatus` | **已实现**（聚合成 `services-data` 事件） |

## 4 阶段执行

### 阶段 1：配置层切换 + UI 隐藏（不涉及新依赖）

- `src-tauri/src/app/singbox/config_generator.rs`：`experimental.clash_api` 块替换为顶层 `services: [{type:"api", listen, listen_port, dashboard}]`。
- `src-tauri/src/app/core/kernel_service/embedded.rs`：删除 `ensure_external_ui()`（metacubexd 预下载）。
- `src-tauri/src/app/system/config_service.rs`：删除 `update_singbox_config_ports` 中 `clash_api` 端口同步；只保留 inbound 端口同步。
- `src-tauri/src/app/constants/core/paths.rs`：删除 metacubexd 路径相关常量（如有）。
- `src-tauri/src/lib.rs`：`invoke_handler` 移除 Clash API 命令（保留 inbound 写入相关命令）。
- 前端路由：将 `ProxiesView` 中的"规则"tab、`ProxyProvidersView` 等路由 meta 标记 `hidden: true`。
- 前端托盘 / 设置：移除"打开内置 web"按钮（`tray-service.ts` / `SettingsView.vue`）。
- 验证：`cargo check` + `pnpm type-check`。

### 阶段 2：gRPC-Web over WebSocket 客户端 + 核心交互替换

- `Cargo.toml`：新增 `tonic` 拒绝；新增 `prost`、`prost-build`、`bytes`、`tokio-tungstenite`（已存在）。
- `src-tauri/src/app/api/`：新建模块。
  - `proto/started_service.proto`：从 sing-box 官方仓库复制（pin 到 1.14）。
  - `build.rs`：prost-build 编译 proto。
  - `mod.rs`：导出 `SingBoxApiClient`。
  - `grpc_client.rs`：手写 gRPC-Web over WebSocket 客户端（参照 dashboard `src/api/websocket.ts:111-140` 帧格式：`[flag:1][length:4 BE][body:N]`，flag `0x80` = metadata）。
  - `manager.rs`：连接生命周期、指数退避重连、单实例管理。
- `src-tauri/src/app/core/proxy_service.rs`：重写。
  - 删除所有 `http_client::get_json` / `client.put/patch/delete` 调用。
  - 新增 Tauri 命令：`kernel_get_groups`（SubscribeGroups 单快照）、`kernel_select_outbound(group, outbound)`、`kernel_url_test(outbound_tag)`、`kernel_get_clash_mode`、`kernel_set_clash_mode(mode)`、`kernel_set_group_expand(group, is_expand)`、`kernel_get_started_at`、`kernel_get_deprecated_warnings`、`kernel_close_connection_v2`、`kernel_close_all_connections_v2`。
  - 保留：`set_system_proxy` / `set_tun_proxy` / `set_manual_proxy`（写 inbound 配置）、`apply_os_proxy`。
- `src-tauri/src/app/core/event_relay.rs`：删除 4 个独立 WebSocket；替换为 3 个 gRPC server-streaming 中继（traffic 走 SubscribeStatus 的 Status、log 走 SubscribeLog 的 Log、connection 走 SubscribeConnections 的 ConnectionEvents）。
- 前端 `services/proxy-service.ts`：删除 Clash API 方法，改调新 Tauri 命令；类型替换为 protobuf 解码后的 Group/GroupItem/Status/Log/Connection。
- 前端 `services/connection-service.ts`：删除，改调 `kernel_close_connection_v2`。
- 前端 `services/rule-service.ts`：删除。
- 前端 `types/controller/`：删除 Clash 类型，新增 protobuf 解码类型（与后端 proto schema 同步）。
- 验证：手动启动内核（带 `type: api`） → 跑 `pnpm tauri dev` → 联调节点选择/测速/连接管理/流量/日志/Clash 模式/组展开。

### 阶段 3：清理旧代码

- 删除 `proxy_service.rs` 中所有 Clash API HTTP 调用代码（`build_controller_url`、`fetch_controller_json`、`put_controller`、`patch_controller_json`、`delete_controller`）。
- 删除 `event_relay.rs` 中的 `EventDirectRelay`（如果不再需要）。
- 删除 `src/services/connection-service.ts`、`src/services/rule-service.ts`。
- 删除 `src/types/controller/` 整个目录。
- `lib.rs` 命令注册同步：移除所有 Clash API 相关 Tauri 命令。
- 验证：`cargo check` + `cargo clippy` + `pnpm type-check` + `pnpm lint`。

### 阶段 4：文档 + 全门禁

- 更新 `AGENTS.md`（根 + `src-tauri/AGENTS.md` + `src-tauri/src/app/AGENTS.md` + `src/AGENTS.md`）：
  - "WHERE TO LOOK" 表更新：`core/proxy_service/` 改用 gRPC；`core/event_relay.rs` 改流式订阅；删除 `core/kernel_service/embedded.rs::ensure_external_ui` 描述；前端 `services/proxy-service.ts` 改 gRPC 调用。
  - "NOTES" 注明：协议从 Clash API 迁移到官方 gRPC API；metacubexd 不再使用；规则页的运行时规则读活动配置文件（上游无 `GetRules`），代理提供者 UI 待官方 API 暴露后启用。
- 更新 `docs/CHANGELOG.md`：加 `Unreleased` 条目记录本迁移。
- 全门禁：`cargo clippy` + `cargo test` + `pnpm lint` + `pnpm type-check`。

## 风险与回退

- **协议细节**：gRPC-Web over WebSocket 帧格式在 dashboard 前端代码里有参考，但官方文档缺失。实施阶段如遇 frame flag / trailers / trailers-only 差异需对照 sing-box 1.14.0 源码确认。
- **API 版本协商**：`GetVersion` 返回 `apiVersion`，与客户端期待的 minimum 比较；1.14 之前内核没有 `type: api`，需在前端 store 提示"内核版本过低"。
- **回退策略**：本工程涉及 4 阶段，每个阶段独立 commit；任意阶段不能回滚的复杂度可控（最坏回到 Clash API：恢复 `experimental.clash_api`、恢复 metacubexd 预下载、关闭 `services[].type=api`）。

## 不在本次范围

- `experimental.cache_file` 等与 API 无关的 experimental 配置：保留。
- 自定义规则 CRUD（issue #62）：保持现有"写文件 + 重启内核"实现，不动。
- `experimental.clash_api` 内部的 `cache_file.store_fakeip` 等：保留。
- 内核下载、版本管理、托盘 UI 等：不动。
