# 规则页修复与服务状态改造设计（2026-11-09）

> 背景：排查「规则页为空」发现 sing-box 1.14.4 官方 gRPC API **没有 `GetRules`**，
> 且本项目 gRPC-Web 客户端会把 `Grpc-Status: 12` 静默吞成「空结果」。
> 本文记录修复设计与各模块职责边界。

## 0. 事实基线（实测证据）

| 事实 | 证据 |
| --- | --- |
| sing-box 1.14.4 `daemon.StartedService` **无** `GetRules` / `GetServices` / `NetworkQualityTest` | `daemon/started_service.proto` (v1.14.4) 方法清单 + 实测 `Grpc-Status: 12` |
| 官方 app `sing-box-for-desktop` **没有规则页** | 其 UI = `sing-box-dashboard` 子模块，视图清单无 `RulesView` |
| sing-box 1.14.4 仍保留 Clash API 兼容层，含 `GET /rules`（数据源 `router.Rules()`，运行时真实规则） | `experimental/clashapi/rules.go` |
| 本项目客户端把错误吞成空结果 | `client.rs:parse_response_headers` 只读 body trailer，不读 HTTP 响应头 |

**决策（用户确认）**：
1. 运行时规则卡片 → **读活动配置文件解析 `route.rules`**（不引入 clash_api 兼容层）。
2. 服务状态 → **改为多路 server-streaming 聚合**（对齐上游真实能力）。

## 1. 分层与模块职责

```
singbox_api/            协议层：gRPC-Web 传输 + protobuf 解码
  client.rs             传输 + 方法名（只允许调用上游真实存在的方法）
  proto.rs              手写 protobuf 解码
  types.rs              跨语言类型（ts-rs 导出）

core/proxy_service/     业务层：把协议层数据翻译成前端可用的语义
  route_rule_reader.rs  【新】读活动配置 → 解析 route.rules → RouteRuleList
  custom_rule_crud.rs   自定义规则 CRUD + 注入（文件写盘统一出口）
  grpc_bridge.rs        Tauri 命令暴露

core/kernel_service/    生命周期
  event.rs              gRPC server-streaming → Tauri event 中继

views/RulesView.vue     规则页：路由规则（只读）+ 自定义规则（CRUD）
```

**硬约束**：`client.rs` 里出现的方法名 **必须**能在上游 `daemon/started_service.proto` 找到，
否则视为协议层缺陷（由 `src-tauri/src/app/singbox_api/AGENTS.md` 守护）。

## 2. 修复项

### F1 客户端状态解析（根因）

`parse_response_headers` 增读 HTTP 响应头 `grpc-status` / `grpc-message`：
- trailers-only 错误响应（sing-box 的错误形态）把状态放在响应头、body 为空，
  只读 body trailer 会把 `status=12` 误判为成功。
- 优先级：body trailer 里的 `grpc-status` > HTTP 响应头（body 优先，更精确）。
- 修复后，任何「方法不存在 / 方法名写错」都会以 `Err` 形式冒泡到前端。

### F2 运行时规则改读活动配置

新增 Tauri 命令 `get_route_rules` → `RouteRuleList { rules: RouteRule[] }`：

```rust
pub struct RouteRule {
    pub index: usize,             // 规则序号（sing-box 顺序匹配，序号即优先级）
    pub action: String,           // route / reject / sniff / hijack-dns / resolve ...
    pub outbound: String,         // 出站 tag（action=route 时）
    pub matchers: Vec<RouteMatcher>,
    pub raw: String,              // 原始 JSON（前端 tooltip）
}
pub struct RouteMatcher {
    pub kind: String,             // domain / domain_suffix / rule_set / ip_cidr / clash_mode ...
    pub values: Vec<String>,
}
```

- 匹配字段全集取自上游 `option/rule.go::RawDefaultRule`（含 `inbound`/`network`/`protocol`/
  `domain*`/`geoip`/`geosite`/`ip_cidr`/`port*`/`process_*`/`package_name`/`user*`/
  `clash_mode`/`network_type`/`wifi_*`/`interface_address`/`rule_set`/`invert` 等）。
- 非匹配字段（`strategy`/`method`/`timeout`/`sniffer`/`action`/`outbound`/`server`）单独处理。
- 语义：展示的是「**当前活动配置文件里的路由规则**」，即内核启动时加载的那份；
  卡片文案必须写明来源，不再宣称是「运行时」。
- 错误语义：配置文件不存在 / 不是本程序生成的配置 / JSON 解析失败 → 明确错误文案，
  **不再伪装成空列表**。

### F3 服务状态改多路 streaming 聚合

上游真实能力（无 `GetServices`，只有 4 条流）：

| 流 | 消息 |
| --- | --- |
| `SubscribeTailscaleStatus` | `TailscaleStatusUpdate{ endpoints: [TailscaleEndpointStatus] }` |
| `SubscribeUSBIPServerStatus` | `USBIPServerStatusUpdate{ servers: [USBIPServerStatus{serverTag, devices}] }` |
| `SubscribeOpenConnectStatus` | `OpenConnectStatusUpdate{ endpoints: [OpenConnectEndpointStatus] }` |
| `SubscribeOpenVPNStatus` | `OpenVPNStatusUpdate{ endpoints: [OpenVPNEndpointStatus] }` |

实现：
- `client.rs` 增 4 个 subscribe 方法 + `proto.rs` 增 4 个解码函数。
- `event.rs` 增 1 个 `run_services_relay`，4 条流各自合并成 `ServiceList`，
  emit `services-data` 事件（沿用现有 relay 退避 + `SHOULD_STOP_EVENTS` 模式）。
- 前端 `SettingsDiagnosticsCard.vue` 从「调 `get_services`」改为「订阅 `services-data` 事件」。
- 删除 `get_services` Tauri 命令（上游无此方法，留着就是假能力）。

### F4 测速改用 `StartNetworkQualityTest`

- 上游只有 `StartNetworkQualityTest(NetworkQualityTestRequest) returns (stream NetworkQualityTestProgress)`。
- 后端订阅该流，取 `isFinal=true` 的帧（含 `downloadCapacity`/`uploadCapacity`/`idleLatencyMs`/`elapsedMs`）。
- 删除 `NetworkQualityTest` unary 调用与对应 proto 解码。

### F5 `probe_service_status` 首帧超时

`SubscribeServiceStatus` 不保证立即推首帧 → 现状会阻塞到 15s 客户端超时。
改为：首帧等待上限 3s，超时返回 `Idle` + 说明文案，不让调用方无限等。

### F6 订阅刷新后自定义规则自动重注入（高危缺陷修复）

根因：`inject_custom_rules` 只在 `custom_rule_crud.rs` 被调用；订阅下载走
`subscription_service.rs::generate_config_with_nodes` **整份重写配置文件**，
既不重注入也不读 `.injected` 台账 → 自定义规则被静默丢弃（DB 仍显示 enabled）。

修复：
- 抽出公共函数 `apply_custom_rules_to_file(path, rules, default_outbound) -> Result<usize>`
  （`custom_rule_crud.rs` 内），保持 `.injected` 台账幂等语义不变。
- 在**所有写活动配置文件的出口**之后调用：
  - `subscription_service.rs`（订阅下载 / 切换 / 手动内容）—— 生成路径
  - `settings_patch.rs`（设置变更）—— 补丁路径
  - `inbound_writer.rs`（端口变更）—— 补丁路径
- 统一封装为 `custom_rule_crud::reapply_custom_rules(app_handle)`，
  内部读 DB 规则 + 定位活动配置 + 注入；写盘方在成功写盘后调用。

### F7 uuid v4

`custom_rule_crud.rs::uuid_v4_impl()` 实为纳秒时间戳十六进制（与字段注释「唯一标识（uuid）」不符，
同毫秒并发新增有碰撞风险）→ 改用 `uuid` crate 的 `Uuid::new_v4()`。

## 3. 前端改造

| 位置 | 改造 |
| --- | --- |
| `views/RulesView.vue` | 数据源 `get_rules` → `get_route_rules`；表格列改为 序号/动作/匹配条件/出站；空状态文案区分「无规则」与「无法读取」；卡片说明改写来源语义 |
| `components/rules/CustomRulePanel.vue` | 提示语补充「订阅更新后会自动重新应用」 |
| `views/setting/components/SettingsDiagnosticsCard.vue` | 服务状态改为订阅 `services-data` 事件；测速按钮走新的 streaming 实现 |
| `locales/{zh-CN,en-US,ja-JP,ru-RU}.ts` | 增删 key，4 语言包严格对齐（`pnpm test:i18n` 守护） |

## 4. 门禁

```bash
pnpm lint && pnpm type-check && pnpm format:check && pnpm test:i18n && pnpm test
cd src-tauri && cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test
```

外加端到端验证（浏览器调试桥）：规则页展示真实路由规则；自定义规则 CRUD 全链路；
订阅刷新后规则不丢。

## 5. 文档同步（DOC SYNC GATE）

- `AGENTS.md`（根）/ `src/AGENTS.md` / `src-tauri/AGENTS.md` / `src-tauri/src/app/AGENTS.md`：
  WHERE TO LOOK / CODE MAP / NOTES 更正「`GetRules` 官方已暴露」的错误表述。
- `docs/sing-box-api-migration.md`：更正「规则页恢复」章节。
- `docs/CHANGELOG.md`：`[未发布]` 段落记录本次修复。
