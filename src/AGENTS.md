# FRONTEND KNOWLEDGE BASE

## OVERVIEW

Vue 3 + TypeScript 前端主域，负责页面、状态、服务层与后端事件消费。

## STRUCTURE

```
src/
├── assets/       # tokens.css（Indigo 设计系统三层 token）与全局样式
├── boot/         # 启动编排（useAppBootstrap）
├── components/   # common/ layout/ system/ + 根级通用件（VirtualList、UpdateModal 等）
├── composables/  # useCleanup、useKernelStatus、usePageTheme、useVirtualization、useWindowChrome
├── constants/    # 仅 events.ts（前后端共享事件名，约 27 个）
├── locales/      # zh-CN(默认)/en-US/ja-JP/ru-RU
├── router/       # 路由与 /blank 托盘态
├── services/     # invoke + event 封装（13 个 service）
├── stores/       # Pinia 领域状态
├── views/        # 页面视图（Home/Proxy/Rules/Connections/Log/Sub/Setting/Blank）
└── types/        # TS 类型（含 ts-rs 生成的 generated/）
```

## WHERE TO LOOK

| Task                        | Location                                                                                                                        | Notes                                                                                                                                                                                            |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 应用启动初始化顺序          | `boot/useAppBootstrap.ts`                                                                                                       | store 初始化、事件桥、清理函数                                                                                                                                                                   |
| 后端命令调用封装            | `services/invoke-client.ts`                                                                                                     | 自动上下文注入（端口等）                                                                                                                                                                         |
| 后端事件监听                | `services/event-service.ts`                                                                                                     | traffic/log/connection 入口                                                                                                                                                                      |
| 内核业务前端编排            | `services/kernel-service.ts`                                                                                                    | 命令调用最集中                                                                                                                                                                                   |
| 内核安装态 / 启动失败归因   | `stores/kernel/KernelStore.ts` + `composables/useKernelDiagnosis.ts` + `components/kernel/KernelDiagnosisCard.vue`              | 「已安装」看文件层（`installState`），「运行中」看 `version`；两者不得混用                                                                                                                       |
| 多内核选择 / 能力矩阵       | `views/setting/components/SettingsKernelTab.vue` + `views/SettingView.vue` + `stores/kernel/KernelStore.ts` + `utils/kernel.ts` | 内核卡片切换（`set_active_kernel`）、按选中内核下载/导入；不支持项与 sing-box 专属配置区按 `activeCapabilities`（含 `config_profile_editor`）隐藏；显示名优先读内核目录，`KERNEL_KINDS` 集中维护 |
| 路由行为（含托盘）          | `router/index.ts`                                                                                                               | `/blank` 逻辑关键                                                                                                                                                                                |
| 节点选择 / 测速             | `services/proxy-service.ts` + `stores/kernel/ProxyStore.ts`                                                                     | 内核数据接口（按活跃内核分派 gRPC / Clash REST；单节点测速仅 Mihomo）                                                                                                                            |
| 规则页（只读 + 自定义规则） | `views/RulesView.vue`                                                                                                           | 运行时路由规则只读（`get_route_rules` 读活动配置文件）+ 自定义规则 CRUD 面板                                                                                                                     |
| 自定义规则前端接线          | `services/custom-rule-service.ts` + `stores/kernel/CustomRuleStore.ts`                                                          | 走文件+重启路径，与运行时规则语义不同，UI 需区分                                                                                                                                                 |
| 出站总览 / 网络诊断         | `views/OutboundsView.vue` + `composables/useOutboundList.ts` + `views/setting/components/SettingsDiagnosticsCard.vue`           | 「出站」独立页（路由 `/outbounds`）与维护页诊断视图；代理页不得挂出站总览 UI                                                                                                                     |
| 设计系统 / 主题             | `assets/tokens.css` + `stores/app/ThemeStore.ts`                                                                                | Indigo 三层 token，主题覆盖 `--primary-*`                                                                                                                                                        |
| 资源清理                    | `composables/useCleanup.ts`                                                                                                     | 组件卸载统一清理监听/定时器                                                                                                                                                                      |
| 高级设置表单                | `views/setting/useAdvancedSettingsForm.ts` + `components/SettingsAdvancedTab.vue`                                               | sing-box 高级选项（DNS / 规则 / 实验性）；文案一律走 locale 语言包                                                                                                                               |
| TUN 切换 / 提权             | `composables/useTunToggle.ts`                                                                                                   | 统一状态机；平台提权经 `ensurePrivilege` 注入，首页与托盘共用 `ensureWindowsTunPrivilege`                                                                                                        |
| 窗口按钮模式                | `composables/useWindowChrome.ts` + `components/layout/AppHeader.vue`                                                            | macOS 用系统红绿灯（顶栏留白、不画自绘按钮）；其余平台自绘；拿不到则回退自绘                                                                                                                     |

## CONVENTIONS (FRONTEND ONLY)

- 页面文件统一 `*View.vue`。
- 组合式函数统一 `useXxx.ts`。
- 通过 `@/*` 别名引入，避免深层相对路径。
- 事件名优先使用 `src/constants/events.ts` 常量，不写裸字符串。
- 服务层负责调用后端；页面/组件尽量不直接 `invoke`。

## ANTI-PATTERNS

- ❌ 在页面组件里直接拼命令名并调用 `invoke`。
- ❌ 绕过 `invoke-client` 造成上下文参数不一致。
- ❌ 新增事件不写到 `constants/events.ts`。
- ❌ 用 `as any` 临时压类型通过检查。
- ❌ 用**运行中**内核的 `version` 判断「内核是否已安装」——内核一停它就是 `null`，会把「已装未运行」误报成「未安装」（issue #70）。已安装态一律看 `installState` / `installedVersion`。
- ❌ 用 `{...state, ...next}` 整体展开合并后端状态：后端回传的 `version: null` 会把**已知**的版本号抹掉（issue #70）。版本类字段必须单独赋值。

## TESTING / VERIFY

- 前端自动化测试已覆盖 267 项（Vitest）；改动后至少执行：

```bash
pnpm lint
pnpm type-check
```

## NOTES

- `main.ts` 仅做壳层初始化；真实业务启动在 `boot/useAppBootstrap.ts`。
- 大文件热点集中在 `views/` 与 `services/kernel-service.ts`，改动前先查现有模式。
- **双内核（sing-box / Mihomo）**：前端命令签名不变，后端 `KernelAdapter` 按 `AppConfig.active_kernel` 分派到 sing-box gRPC 或 Mihomo Clash REST；设置页可安装/切换内核，不支持的服务端点与 STUN 按 `activeCapabilities` 隐藏，网络质量测试在 Mihomo 下由代理带宽回退提供；`config_profile_editor` 为 false 的内核不显示「高级」里的 sing-box 专属配置区（DNS/FakeDNS/TLS 等）。新增内核时前端更新 `src/utils/kernel.ts` 的 `KERNEL_KINDS` 并补文案即可，展示名优先从内核目录（`catalog`）读取。订阅添加/使用/刷新时传入 `autoSelectKernel`，后端会按订阅首选内核自动切换；前端 `useSubscriptionKernelSync` 通过 `AppStore.applySubscriptionSelection` 原子同步配置路径与内核，订阅卡片显示首选内核标签。Mihomo 的内存使用走 `/memory` → `memory-data`；订阅页「查看/编辑当前配置」在 Mihomo 下读取原生 Clash YAML。代理页节点卡片的单节点测速按钮按 `node_delay_test` 能力显示（Mihomo 有，sing-box gRPC 无对应 RPC）。详见 `docs/multi-kernel-architecture.md`。
- **API 协议已切换**：sing-box 侧内核交互从 Clash API（HTTP RESTful）迁移到 sing-box 1.14+ 官方 gRPC API（`type: "api"`）。前端 services 调用新 Tauri 命令（`get_groups`、`get_route_rules`、`select_outbound`、`url_test`、`proxy_delay`、`network_quality_test`、`stun_test`、`clear_logs`、`get_default_log_level`、`close_connection`、`get_clash_mode_status` 等）。**注意：上游 `daemon.StartedService` 没有 `GetRules` / `GetServices` / unary `NetworkQualityTest`**，调用不存在的方法会被客户端吞成「空结果」，详见 `crates/singbox-api/AGENTS.md`。日志流会推送 `log-reset` 事件（首帧基线 / 内核重启 / ClearLogs），`LogStore` 据此清空本地列表并记录 `kernelLogLevel`；连接事件由后端有状态聚合后以完整 `connections-data` 快照推送，前端无需自行处理增量事件。
- **规则页（只读）+ 自定义规则 CRUD**：`RulesView.vue` 上半部调 `get_route_rules`（读**活动配置文件**的 `route.rules`）展示路由规则（只读），下半部是 `components/rules/CustomRulePanel.vue` 的自定义规则 CRUD（走文件+重启，`services/custom-rule-service.ts` + `stores/kernel/CustomRuleStore.ts`）。服务状态（Tailscale/USBIP/OpenConnect/OpenVPN）改为订阅后端 `services-data` 事件。代理提供者管理仍未实现（gRPC API 未暴露），详见 `crates/singbox-api/AGENTS.md`。
- **跨语言类型已统一**：`src/types/generated/` 是 ts-rs 生成的**唯一事实来源**（git 跟踪）；前端不得手写后端结构体对应的 interface，漂移由 `src/types/generated/grpc-types.test.ts` 守护。
- **运行态数据通道**：按活跃内核由 sing-box gRPC 订阅或 Mihomo Clash REST/WS 经后端转成 Tauri event → `event-service.ts`；前端无独立 websocket-service，事件名必须用 `constants/events.ts` 常量。
- **代理页是「定高 + 内部滚动」布局**：`.page-shell`（flex 列）+ `.split-view`（`flex: 1`，节点网格自己内部滚动）构成。**同层不要再放有内容高度的卡片/面板**——flex 分配高度时会把 `.split-view` 压扁（`min-height: 0`），整页主体不可见（2026-10-20 的「出站总览」卡片就是这么把代理页挤废的）。辅助视图一律**独立成页面**（出站总览 → `/outbounds`），并由 `views/proxy-layout.test.ts` 守护这条约定。
- **UI 设计系统**：Indigo（`assets/tokens.css`），新增组件优先复用 `components/common/` 下的 SectionCard/StatCard/PageHeader 等。
- **DNS 相关设置项的默认值有稳定性含义**：`appConfigSchema.ts` 里 `singbox_dns_optimistic_cache`（乐观缓存）默认**关闭**、`singbox_dns_optimistic_timeout`（陈旧窗口）默认 30m、`singbox_dns_final_strategy`（兜底 DNS）默认 `cn`。原因见根 AGENTS.md 的「⚠️ dns.optimistic / dns.final」两条：乐观缓存的**隐含 3 天**窗口会把被污染的解析结果钉死（表现为「后台跑久了网络就坏、只能重启内核」），兜底解析器若指向境外解析器则代理一挂全部域名解析失败。改动这些默认值前先读 `crates/singbox-core/src/config/config_rules.rs` 的模块文档。
