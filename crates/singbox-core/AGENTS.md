# singbox-core —— 与平台无关的 sing-box 配置业务逻辑

> 桌面端与安卓端**共用同一份**模型与配置生成逻辑。

## 职责

| 文件 | 角色 |
| ---- | ---- |
| `model/state_model.rs` | 应用配置模型（`AppConfig`，55 个字段）、订阅、自定义规则 |
| `model/custom_rule.rs` | 自定义规则的 CRUD 数据模型 |
| `model/wifi_proxy.rs` | Windows Wi-Fi 自动切换策略模型与纯规则求值逻辑（`evaluate_wifi_policy`） |
| `model/entity/` | 实体模型（`config_model` / `github_model`），供 ts-rs 导出 |
| `tun_profile.rs` | TUN 适配器参数归一化与 inbound 渲染 |
| `config/config_intent.rs` | `AppConfig` → 配置语义的**唯一映射点**（生成 / 补丁共用） |
| `config/config_render.rs` | 配置渲染共享层（入口 / 假 DNS 等两条路径共用的纯函数） |
| `config/config_rules.rs` | 路由 / DNS 规则的定义与对齐（含 `action: resolve`） |
| `config/config_generator.rs` | 规则 / outbounds / DNS 组装与 1.14 注入 |
| `config/settings_patch.rs` | 按归属打补丁（外来配置只改端口） |
| `config/ownership.rs` | 本程序创建的 tag 清单，判定配置归属 |
| `config/paths.rs` | `GenPaths`：平台相关路径的**注入点** |
| `config/common.rs` | 通用配置片段（DNS server 等） |
| `subscription/parser.rs` | 订阅内容解析（sing-box JSON / Clash YAML / URI 列表 / base64） |

## ⚠️ 硬约束：不得引入 `tauri` / `sqlx` / `reqwest` / `tokio`

本 crate 必须保持「纯逻辑」。一旦沾上桌面运行时依赖，移动端就无法复用同一份实现
——这正是重构要消除的「两处维护」。

平台差异（内核工作目录、rule-set 本地缓存目录等）通过
[`config::GenPaths`] **注入**，不在 crate 内部读全局状态。
桌面端的注入实现在 `src-tauri/src/desktop/gen_paths.rs`。

## ⚠️ 配置生成的黄金样本

`config/testdata/config_golden/*.json` 固化 4 组 `AppConfig` 的生成结果。
**改配置生成逻辑时必须让快照逐字段不变**，否则说明配置语义漂移。

重新生成（仅在**确认语义变更是有意的**时）：

```bash
SINGBOX_BLESS_GOLDEN=1 cargo test --manifest-path src-tauri/Cargo.toml --workspace config_golden
```

门禁用的命令是 `cargo test --manifest-path src-tauri/Cargo.toml --workspace config_golden`
（**必须带 `--workspace`**，否则只测应用 crate，共享核心的用例根本不跑）。

另有一条**结果层面**的门禁：`node scripts/verify-core-tests.mjs`
（CI 里作为独立 step 跑）。它不看 CI 配置怎么写，直接确认本 crate 的测试
**真的执行了、用例数 ≥ 171、failed = 0、ignored = 0**——
所以本 crate 的用例被删、被 `#[ignore]`、或 `[lib] test = false` 都会被抓住。

⚠️ **`SINGBOX_BLESS_GOLDEN` 只能在开发者本机临时设**（确认语义变更是有意的时）。
它会让黄金样本测试**改写快照而不是断言**，门禁会静默失效；
`scripts/verify-core-tests.mjs` 检测到它会直接判红。

## sing-box 1.14 的硬约束（改配置逻辑前必读）

- ⚠️ **路由规则的 IP 匹配必须先 `resolve`**：sing-box 1.11+ 起，`route.rules` 里的
  `ip_cidr` / `geoip-*` 规则集只在目标已经是 IP 时才命中，**域名目标不会隐式解析**。
  没有 `{"action":"resolve"}` 规则时 `geoip-cn` 对域名流量完全不生效。
  规则顺序集中在 `config/config_rules.rs::build_route_rules`，**只改那里**。
- ⚠️ **`dns.rules` 不写 `geoip-cn`**：IP 规则集在 DNS 阶段无法匹配未解析的域名，
  且属 sing-box 1.14 起废弃的 "Legacy Address Filter Fields"（1.16 移除）。
  IP 判定交给 `route.rules`。
- ⚠️ **`dns.final` 默认国内解析器**（`dns_cn`）：未命中任何 DNS 规则的域名由国内解析器
  直连解析，不依赖代理链路——否则代理一挂，全部域名解析失败。
- ⚠️ **`dns.optimistic` 必须带显式陈旧窗口**：裸 `optimistic: true` 隐含 **3 天**陈旧窗口，
  被污染的解析结果会被钉住 3 天。配置里始终写成 `{"enabled":true,"timeout":"..."}`。
- ⚠️ **`urltest.interrupt_exist_connections` 保持 `false`**：改成 `true` 会成批掐断走该分组的
  长连接（"后台跑久了网络就断"），官方默认同样是 `false`。
- ⚠️ **直连 `http_clients` 不能写 `detour`**：sing-box 1.14+ 对「detour 指向空 direct 出站」
  直接 `FATAL`（`detour to an empty direct outbound makes no sense`），冷缓存时内核根本起不来。
  直连要表达成**不写 `detour`**。统一由 `config/config_render.rs::build_http_clients` 渲染。
- ⚠️ **移动端 TUN 协议栈恒为 `gvisor`**：`system` / `mixed` 的 TCP 走「内核
  socketpair + 监听端口转发」，在 Android 上实测全部超时（只有 UDP/QUIC 可用，
  表现为「浏览器能上、微信等 TCP 应用没网」）。覆盖点是
  `PlatformProfile::forced_tun_stack()` → `ConfigIntent::with_platform()`，
  生成、补丁、`force_tun_stack()`（历史/外来配置）三条路径都消费它；
  **不要**在 `AppConfig.tun_stack` 或界面层再“尊重”一次用户选择。桌面端仍按用户配置。

## ts-rs 导出

跨语言类型的唯一事实来源是仓库根的 `src/types/generated/`（git 跟踪），由 ts-rs 导出，
不要手写前端 interface。

⚠️ **本 crate 的 `export_to` 路径基准是 `<包根>/bindings/`**，所以指向仓库根必须是
`../../../src/types/generated/...`（**三级 `..`**）。写成 `../../` 会落到野目录
`crates/src/types/generated/`，而且**不会报错**。

## 依赖禁令速查

| 依赖 | 允许？ |
| ---- | ------ |
| `serde` / `serde_json` / `ts-rs` / `chrono` | ✅ |
| `base64` / `serde_yaml` / `urlencoding` / `url` | ✅（订阅解析用） |
| `tracing` | ✅（结构化日志） |
| `tauri` / `sqlx` / `reqwest` / `tokio` | ❌ **禁止** |
