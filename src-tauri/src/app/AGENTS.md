# BACKEND APP LAYER KNOWLEDGE BASE

## OVERVIEW

后端业务分层主域：`core/network/system/storage/singbox/constants`，是命令实际落地位置。

## STRUCTURE

```
src-tauri/src/app/
├── core/          # 内核启停、代理模式、gRPC 查询、事件中继
├── network/       # 订阅下载、解析、模式切换、自动更新
├── system/        # 更新（自研）、权限、系统状态、后台任务、启动恢复、窗口原生外观
├── storage/       # SQLite 服务与状态模型（含 custom_rule）
├── singbox/       # 配置语义与渲染（config_intent / config_render / config_generator / settings_patch / ownership）
├── tray/          # 托盘初始化、状态刷新、动作分发
└── constants/     # 领域常量
```

## WHERE TO LOOK

| Task              | Location                                 | Notes                      |
| ----------------- | ---------------------------------------- | -------------------------- |
| 内核生命周期问题  | `core/kernel_service/`                   | 最复杂热点，启停/健康/版本锁定 |
| 订阅解析异常      | `network/subscription_service/parser.rs` | 体量大、协议分支多         |
| 更新流程          | `system/update_service.rs`               | 自研 GitHub Release 下载，仅 Windows 应用内更新 |
| 存储读写          | `storage/enhanced_storage_service.rs`    | 与前端配置同步关键         |
| sing-box 配置生成 | `singbox/config_generator.rs`            | 规则/outbounds/DNS 组装，1.14 mDNS 注入 |
| 配置语义（唯一来源）| `singbox/config_intent.rs`             | `AppConfig` → 配置语义的纯映射；生成与补丁两条路径共用 |
| 配置渲染共享层     | `singbox/config_render.rs`              | 入口 / 假 DNS server / 规则等两条路径共用的纯函数 |
| 配置补丁（按归属） | `singbox/settings_patch.rs`             | 在已有配置上按 tag 打补丁；外来配置只改端口 |
| 配置归属判定       | `singbox/ownership.rs`                  | 记录本程序创建的 tag；落库 `managed_config_tags:<路径>` |
| gRPC API 交互     | `crates/singbox-api/` + `core/proxy_service/` | 替代 experimental.clash_api |
| 自定义规则 CRUD   | `core/proxy_service/custom_rule_crud.rs` + `storage/custom_rule.rs` | 5 个命令，存 `generic_config` 表 key=`custom_rules`；所有写活动配置的出口都要重注入 |
| 运行时路由规则（只读） | `core/proxy_service/route_rule_reader.rs` | 读活动配置文件 `route.rules`（上游无 `GetRules`） |
| 提权状态判定      | `system/elevation/`                     | `state.rs` 为平台无关合并规则（可跨平台单测），`windows.rs` 读进程 token |
| 窗口原生外观      | `system/window_chrome.rs`               | 判定窗口按钮由系统提供（macOS 红绿灯）还是前端自绘；macOS 的原生标题栏在**建窗期**由 `tauri.macos.conf.json` 决定，**不要**在运行时切 `set_decorations`（GCD 延迟生效会丢 `FullSizeContentView`） |
| TUN 运行态策略    | `core/proxy_service/platform_policy.rs` | 区分「用户意图」与「运行态」，不改写用户设置 |
| TUN inbound 渲染  | `core/tun_profile.rs`                   | **唯一实现**；生成路径与运行时切换路径共用 |
| 事件中继          | `core/kernel_service/event.rs`           | 4 个 gRPC server-streaming（Status/Log/Connections/Groups），指数退避+清理纪元 |
| 日志 ANSI 剥离   | `utils/ansi.rs`                          | 剥离内核日志里的 ANSI 转义码；**只能在接收侧做**（上游 `log.disable_color` 是 `json:"-"`，不参与配置解析） |
| 内核日志滚动      | `core/kernel_service/log_rotation.rs`    | **copytruncate** 语义；Windows 上**不能**用 rename（内核的 Go 句柄不含 `FILE_SHARE_DELETE`） |
| Windows 进程探测  | `platform/windows.rs` + `utils/process_util.rs` | PowerShell 探测必须带 `-NoProfile`；判据是「命中专用标记」而非「stdout 非空」 |
| 托盘              | `tray/`                                  | 启动偏好、关窗后状态刷新、动作分发 |

## CONVENTIONS

- 模块与函数命名 snake_case，结构体/枚举 PascalCase。
- 复杂领域通过子模块拆分（如 kernel_service, subscription_service）。
- 错误信息优先携带上下文，便于前端展示与日志定位。
- 业务分层保持单向：command -> domain service -> utility。
- **平台差异要下沉到可单测的纯函数**：`system/elevation/state.rs` 与 `core/proxy_service/platform_policy.rs` 承载判定逻辑，平台相关的 FFI 只做取值。
- **涉及外部命令的探测，判据必须精确匹配，不能用「输出非空」**：Windows PowerShell 会自动加载用户 profile（主题工具 / conda 初始化等会往 stdout 打印内容），「stdout 非空」会把「没找到」误判成「找到了」（issue #64）。正确做法：加 `-NoProfile` + 命中才打印专用标记 + 整行匹配。
- **Windows 上不要重命名被其它进程打开的文件**：内核用 Go 打开日志（`sharemode` 不含 `FILE_SHARE_DELETE`），重命名会返回 `ERROR_SHARING_VIOLATION`。需要「清空并保留历史」时用 copytruncate（复制 + 原地截断）。

## ANTI-PATTERNS

- ❌ 在 parser/config_generator 中混入无边界的跨域逻辑。
- ❌ command 函数中直接塞长流程，不提炼到子模块。
- ❌ 只改调用层不改常量/模型定义，造成前后语义漂移。

## TESTING

- 当前测试主要分布在 Rust 内联单测（`#[cfg(test)]`）中。
- 关键目录改动后至少执行：

```bash
cd src-tauri && cargo test
cd src-tauri && cargo clippy
```

## NOTES

- `network/subscription_service/` 与 `core/kernel_service/` 是高频联动区，改动其一需回归另一区域。
- ⚠️ **订阅拉取的 User-Agent 策略**：部分机场面板的 sing-box 目标会丢弃 Clash-only 协议（典型如 `anytls`），同一订阅用 Clash UA 请求才能拿到完整节点集。因此「生成自有配置」模式**首选 Clash(Mihomo) UA**（`FetchStrategy::for_mode`），「使用原始配置」模式必须保持默认 UA（该模式直接消费服务端下发的 sing-box JSON，换 UA 会拿到 YAML）。首选 UA 失败或**一个节点都没解析出来**时自动回退默认 UA。代价是订阅节点要过一遍 Clash YAML → sing-box 转换，**转换器必须保持无损**（reality / transport / flow / client-fingerprint / 速率），否则 sing-box 原生 JSON 路径能用的节点会被转换器弄丢。
- ⚠️ **Clash 速率字段（`up` / `down`）统一换算成整数 Mbps**：Mihomo 的写法是 `up: "30 Mbps"` 这种带单位字符串（单位区分 bit 与 Byte，语义见 Mihomo `common/utils/mbps.go`），sing-box 的两个出站字段集又不同——`hysteria` 接受 `up`/`down` 字符串但**不认 `bps` 单位**且速率低于 16 KiB/s 会报 `invalid upload speed`，`hysteria2` **只接受整数** `up_mbps`/`down_mbps`。因此本项目一律换算成整数 Mbps 并夹紧到最小可用值。
- ⚠️ **机场下发的 sing-box JSON 也是「透传」路径**：`extract_nodes_from_subscription` 对 JSON 出站不做字段转换，因此 `server_ports` 单端口、`up` 用内核不认的单位、`shadowsocksr`/`tailscale` 这类内核已不支持的类型都会让内核拒绝**整份**配置。`sanitize_singbox_outbound` 负责兜底规范化，出站类型白名单见 `is_supported_outbound_type`。
- ⚠️ **sing-box 的出站字段约束会毒化整份配置**：一个字段不合法的出站会让内核拒绝**整份**配置（同订阅其它正常节点一起失效）。典型雷区：`hysteria` 出站的 `up`/`down` 缺失 → `missing upload speed`；REALITY 客户端缺 `tls.utls` → `uTLS is required by reality client`；`server_ports` 写成单端口 → `bad port range`；uTLS 指纹 / VMess `security` / SS `plugin` 写了内核不认的值 → `unknown ...`。改 `subscription_service/parser.rs` 的转换逻辑后，**必须用真实内核跑一遍 `sing-box check`**——`parser.tests.rs` 里的 `converted_clash_outbounds_should_pass_sing_box_check` 就是这道门禁（找不到随包内核时自动跳过）。
- `system/background_tasks` 在启动自动运行，新增任务需评估启动时序与资源占用；`lib.rs` setup 后是单任务顺序初始化链（存储 → 启动恢复 → 残留进程清理 → 订阅升级刷新 → 内核自动管理 → 托盘刷新 → 后台任务 → 订阅自动更新），勿乱序。
- `crates/singbox-api/` 客户端实现 gRPC-Web over HTTP/1.1 协议（参照 sing-box-dashboard `src/api/websocket.ts` 的帧格式）；无 prost 依赖，所有 protobuf 解码手写在 `crates/singbox-api/src/proto.rs`，reqwest client 需 `.no_proxy()`。传输层已抽成 `GrpcTransport`/`GrpcStream` trait（`crates/singbox-api/src/transport/`），移动端接入原生 gRPC 时只需另实现一个传输。
- metacubexd 预下载（`core/kernel_service/embedded.rs::ensure_external_ui`）已删除；启动时不再下载 metacubexd UI。
- DNS 1.14：mDNS server 在 `singbox/config_render.rs` 渲染；假 DNS 规则采用官方标准写法（把 A/AAAA 查询**路由**到 `dns_fakeip` server），**不用** `action: evaluate` + `tag`——后者只打标记不做路由，没有配套 `match_response` 规则时不会生效。
- ⚠️ **`http_clients` 的直连客户端不能写 `detour`**：sing-box 1.14+ 的 `common/dialer/detour.go` 对「detour 指向空 direct 出站」直接判定为无意义并让内核**启动失败**（`detour to an empty direct outbound makes no sense`）。直连必须表达成**不写 `detour`**（`http_client` 不写 detour 时走系统 dialer，语义同样是直连）。统一由 `singbox/config_render.rs::build_http_clients` 渲染，生成路径与补丁路径共用；补丁路径还会纠正存量配置里写错的 `detour: "direct"`。改下载出站相关逻辑时务必守住这条。
- **配置双模型已收敛**：`AppConfig` → `ConfigIntent`（`config_intent.rs`）是配置语义的唯一映射点；生成路径（`config_generator::render_skeleton`）与补丁路径（`settings_patch::apply_intent_to_config`）共用 `config_render.rs` 的纯函数，**生成路径不再回调补丁路径**。改动配置语义时两处都要看，回归靠 `singbox/config_golden.tests.rs` 的黄金样本。
- **配置归属（Ownership）**：补丁前先判定"这份配置是不是本程序的"（`singbox/ownership.rs`）。判定依据是 `mixed-in` 入口 / 本程序自定义的 DNS server tag，**不靠通用分组名猜测**；判定为外来配置时只同步端口（`PortsOnly`），不重建入口、不改写路由终点——改坏用户导入的原始配置不会报错，只会表现为"能连但走错线路"。归属记录**只在认领到至少一个 tag 时才落库**（空壳记录会让后续补丁拿空清单过滤，导致 DNS 地址 / 测速 URL 静默不生效）。
- ⚠️ **已知缺口（D7，已部分修复）**：`singbox_dns_use_mdns` / `enable_tailscale_endpoint` 两项设置在**补丁路径上仍不落地**——生成路径会写 `dns_mdns` / `endpoints`，补丁路径对这两处零处理，所以改了设置已有配置不会变。原第三项 `singbox_download_detour` **已修复**：补丁路径新增 `sync_http_clients` + `sync_rule_set_http_client_refs`（见 `settings_patch.rs`），会按当前偏好重写 `http_clients` 并清理悬空的 `http_client` 引用。详见 `docs/gap-analysis-vs-mature-projects.md` 的 D7。
- 自定义规则模型（`CustomRule`/`CustomRuleAction`/`CustomRuleMatchType`）经 ts-rs 导出到仓库根 `src/types/generated/`（唯一事实来源，git 跟踪）；`src-tauri/src/types/generated/` 是 gitignore 的本地中间产物，勿依赖勿修改。改字段后需重新生成并同步前端类型。
- 新增/修改本层命令后，按根 AGENTS.md 的 DOC SYNC GATE 同步文档与 `docs/CHANGELOG.md`。
