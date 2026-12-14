# 共享核心抽取（子项目①）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent-driven-development (recommended) or executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把桌面端的纯业务逻辑抽成 Cargo workspace 里的 `singbox-core` 与 `singbox-api` 两个 crate，并把 `src-tauri` 整理成 `shared / desktop` 两层，桌面行为零变化。

**Architecture:** 仓库根变为 Cargo workspace（`crates/*` + `src-tauri`）。订阅解析、配置生成、模型、TUN profile 进入 `singbox-core`（零 IO 依赖，路径由调用方经 `GenPaths` 注入）；daemon gRPC 的协议与客户端进入 `singbox-api`，并抽出 `GrpcTransport` trait，为子项目②的安卓传输留好接缝。`src-tauri` 只保留需要 Tauri / 进程 / 文件系统的代码。

**Tech Stack:** Rust 2021、Cargo workspace、Tauri 2.13、ts-rs 11、Node 脚本测试（`node --test`）。

**Spec:** `docs/mobile-unification-design.md`（本计划落实其中的 D1、D4 的接缝部分、D10、D11 的①）

**子项目范围说明：** 设计里的四个子项目各自能独立产出可验证的软件，因此拆成四份计划。本文件是①；②「安卓打通」、③「移动端界面」、④「发布与切换」在①完成后依次各出一份——它们的细节依赖①的落地结果和真机验证结论，现在写死会返工。各份计划的入口见文末。

## Global Constraints

- **桌面行为零变化**：4 份黄金样本逐字段不变；88 个命令的名字与签名不变；除新增的守护测试外不改 `src/`。
- **搬迁提交不含逻辑修改**。文件移动、路径修正、行为改动分开提交；每个任务结束都能独立通过全部门禁。
- `singbox-core` 的 `[dependencies]` 不得出现 `tauri`、`sqlx`、`reqwest`、`tokio`；`singbox-api` 不得出现 `tauri`、`sqlx`。
- ts-rs 导出目录仍是仓库根的 `src/types/generated/`，文件名不变，不手改生成文件。
- Rust 最低版本 `rust-version = "1.94"`（Tauri 2.13 与官方插件的当前要求）。
- TS 禁止 `as any`、`@ts-ignore`、`@ts-nocheck`；i18n 四语言 key 对齐。
- **每个任务结束前跑全部门禁**（在仓库根执行）：
  - `pnpm lint && pnpm type-check && pnpm format:check && pnpm test:i18n && pnpm test && pnpm test:kernel-targets && pnpm test:scripts`
  - `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`
  - `cargo clippy --manifest-path src-tauri/Cargo.toml --workspace --all-targets -- -D warnings`
  - `cargo test --manifest-path src-tauri/Cargo.toml --workspace`
- 提交信息用 Conventional Commits，中文描述。全程在独立分支上进行，不推送、不合并、不发版。

## Review Focus

1. **缓存目录未注入**时生成的 rule-set 不能带 `initial_path`；注入后必须是 `<dir>/<tag>.srs`。→ Task 2 的测试。
2. **工作目录未注入**时生成配置不能有 `log.output`；注入后必须是 `<dir>/sing-box.log`。→ Task 2 的测试。
3. **垫片残留**：三层重排完成后旧路径 `crate::app::` 必须为 0 处，否则留下两套入口。→ Task 5 的扫描步骤。
4. **CI 漏测新 crate**：`cd src-tauri && cargo test` 不带 `--workspace` 只测应用 crate。→ Task 6 的守护测试。
5. **ts-rs 导出路径漂移**：crate 根变化后 `export_to` 若没改对，类型会生成到错误目录而不报错。→ Task 2、Task 4 的「生成文件逐字节不变」断言。

---

### Task 0: 分支、基线与命令名守护

**Files:**
- Create: `scripts/tauri-commands.mjs`（纯库：只导出 `extractCommandNames`，不注册任何测试，导入时无任何输出）
- Create: `scripts/tauri-commands.test.mjs`（只注册测试，从上面的库文件导入）
- Create: `scripts/tauri-commands.baseline.json`
- Modify: `package.json`（`test:scripts` 追加新测试文件）

**Interfaces:**
- Produces: `scripts/tauri-commands.mjs` 导出 `extractCommandNames(libRs: string, markers?: string[]): string[]`（从 `tauri::generate_handler![` 的**全部出现位置**取每条路径的最后一段；`markers` 默认 `['tauri::generate_handler![']`；遇到空块或不存在的标记时抛错而不是返回空数组）；供后续任务复用。

- [ ] **Step 1: 按 `using-git-worktrees` 技能建隔离工作区，分支名 `refactor/shared-core`**

- [ ] **Step 2: 记录基线数字**：`cargo test --manifest-path src-tauri/Cargo.toml` 的通过数、`pnpm test` 的通过数、`cargo test ... config_golden` 通过。写进本任务提交信息正文。

- [ ] **Step 3: 写失败的守护测试**

```js
// scripts/tauri-commands.mjs —— 纯库，导入时不得产生任何输出
const DEFAULT_MARKERS = ['tauri::generate_handler![']

export function extractCommandNames(libRs, markers = DEFAULT_MARKERS) {
  const names = []
  for (const marker of markers) {
    let searchFrom = 0
    let found = 0
    for (;;) {
      const start = libRs.indexOf(marker, searchFrom)
      if (start === -1) break
      const bodyStart = start + marker.length
      const end = libRs.indexOf('])', bodyStart)
      if (end === -1) throw new Error(`找不到 ${marker} 对应 handler 块的结束标记 "])"`)
      const paths = libRs
        .slice(bodyStart, end)
        // 先剥掉行注释：handler 列表里注释与命令之间是换行而非逗号，
        // 不剥注释直接按逗号切分会把紧跟注释的命令粘进注释分段而被丢掉（88 条只剩 74 条）。
        .replace(/\/\/[^\n]*/g, '')
        .split(',')
        .map((item) => item.trim())
        // 不写死 `crate::` 前缀：搬迁会改写模块路径，写死后会静默取到 0 条。
        .filter((item) => item.length > 0 && item.includes('::'))
      if (paths.length === 0) {
        throw new Error(`${marker} 对应的 handler 块是空的，没有取到任何命令`)
      }
      names.push(...paths.map((item) => item.split('::').pop()))
      searchFrom = end + 2
      found += 1
    }
    if (found === 0) throw new Error(`在源码里找不到 ${marker}，无法提取 Tauri 命令名`)
  }
  return names
}
```

```js
// scripts/tauri-commands.test.mjs —— 只注册测试
import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import { extractCommandNames } from './tauri-commands.mjs'

test('注册的 Tauri 命令名与基线一致', () => {
  const libRs = fs.readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  const baseline = JSON.parse(
    fs.readFileSync(new URL('./tauri-commands.baseline.json', import.meta.url), 'utf8')
  )
  assert.deepEqual(extractCommandNames(libRs).sort(), baseline)
  assert.equal(baseline.length, 88)
})
```

- [ ] **Step 4: 运行确认失败**：`node --test scripts/tauri-commands.test.mjs` → 因基线文件不存在而失败。

- [ ] **Step 5: 生成基线**：用 `extractCommandNames` 对当前 `lib.rs` 取名、排序，写入 `scripts/tauri-commands.baseline.json`（88 项）。

- [ ] **Step 6: 把新文件加进 `package.json` 的 `test:scripts`**，运行 `pnpm test:scripts` → PASS。

- [ ] **Step 7: Commit** `test(tauri): 增加命令名基线守护`

---

### Task 1: Tauri 升级到 2.13

**Files:**
- Modify: `src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`package.json`、`pnpm-lock.yaml`

**Interfaces:** 无新增。命令、事件、配置文件均不变。

- [ ] **Step 1: Rust 侧改版本要求**：`rust-version = "1.94"`；`tauri = "2.13"`、`tauri-build = "2.8"`、`tauri-plugin-autostart = "2.7"`、`tauri-plugin-opener = "2.7"`、`tauri-plugin-os = "2.4"`、`tauri-plugin-single-instance = "2.5"`、`tauri-plugin-window-state = "2.5"`、`tauri-plugin-websocket = "2.5"`（features 保持原样）。

- [ ] **Step 2: JS 侧同步升级**：`@tauri-apps/api@^2.13.0`、`@tauri-apps/cli@^2.13.0`（dev）、`@tauri-apps/plugin-autostart@^2.7.0`、`@tauri-apps/plugin-opener@^2.7.3`、`@tauri-apps/plugin-websocket@^2.5.1`、`@tauri-apps/plugin-window-state@^2.5.1`、`@tauri-apps/plugin-updater@^2.14.1`。用 pnpm 升级并更新 lockfile。

- [ ] **Step 3: 更新锁文件并编译**：`cargo update`（在 `src-tauri`），然后 `cargo check --manifest-path src-tauri/Cargo.toml`。若 `tauri-plugin-web-dev-bridge`（git 依赖）与 2.13 不兼容，先在本地确认其上游是否有兼容提交，并把结论写进提交信息；不要顺手改它的代码。

- [ ] **Step 4: 跑全部门禁**（见 Global Constraints），另加 `pnpm test:scripts` 里的 `tauri-window-config.test.mjs` 通过（它守护两份窗口配置不漂移）。

- [ ] **Step 5: 桌面冒烟**：`pnpm kernel:fetch` 确认内核在位 → `pnpm tauri build --debug --no-bundle` → 启动产物 exe，等 20 秒，确认日志出现「增强存储服务初始化成功」且无 panic，主窗口与托盘正常，然后结束进程。

- [ ] **Step 6: Commit** `build(deps): Tauri 升级到 2.13，MSRV 提到 1.94`

---

### Task 2: 建立 workspace 与 `singbox-core`：模型、TUN profile、配置生成

本任务同时建立 workspace 根（workspace 只有在第一个 crate 出现时才有意义，不单独成任务）。

**Files:**
- Create: `Cargo.toml`（仓库根）、`.cargo/config.toml`（仓库根）
- Create: `crates/singbox-core/Cargo.toml`、`crates/singbox-core/src/lib.rs`
- Move（`git mv`，保留历史）:
  - `src-tauri/src/app/storage/state_model.rs` → `crates/singbox-core/src/model/state_model.rs`
  - `src-tauri/src/entity/`（整目录）→ `crates/singbox-core/src/model/entity/`
  - `src-tauri/src/app/storage/custom_rule.rs` → `crates/singbox-core/src/model/custom_rule.rs`
  - `src-tauri/src/app/core/tun_profile.rs` → `crates/singbox-core/src/tun_profile.rs`
  - `src-tauri/src/app/singbox/` 下除 `config_validator.rs` 之外的全部 `.rs`（含 `*.tests.rs`、`config_golden.tests.rs`）→ `crates/singbox-core/src/config/`
  - `src-tauri/src/app/singbox/testdata/` → `crates/singbox-core/src/config/testdata/`
- Modify: `src-tauri/src/app/storage/mod.rs`、`src-tauri/src/app/singbox/mod.rs`、`src-tauri/src/app/core/mod.rs`、`src-tauri/src/lib.rs`（模块声明）、`.gitignore`、`src/types/generated/grpc-types.test.ts`
- Test: `crates/singbox-core/src/config/paths.tests.rs`

**Interfaces:**
- Produces（`singbox_core`）：
  - `singbox_core::model::{AppConfig, Subscription, ThemeConfig, LocaleConfig, WindowConfig, UpdateConfig, StartupPreferences, CustomRule}` 及 `singbox_core::model::entity::*`
  - `singbox_core::tun_profile::*`（原 `app::core::tun_profile` 全部公开项，名字不变）
  - `singbox_core::config::{common, config_generator, config_intent, config_render, config_rules, ownership, settings_patch}`（模块名与公开项不变）
  - `pub struct GenPaths { pub kernel_work_dir: Option<PathBuf>, pub rule_set_cache_dir: Option<PathBuf> }`（派生 `Debug, Clone, Default`；定义在 `singbox_core::config::paths`，并由 `singbox_core::config` 再导出）
  - `singbox_core::model::state_model::DEFAULT_BYPASS_LIST: &str`（从桌面 `utils/proxy_util.rs` 随迁；桌面侧改为从核心引用）
  - `config_generator::generate_base_config(app_config: &AppConfig, paths: &GenPaths) -> Value`
  - `common::kernel_log_output_path(kernel_work_dir: &Path) -> String`
- Consumes: 无（本 crate 不依赖其他 crate 的内部项）。

- [ ] **Step 1: 建 workspace 根**

```toml
# Cargo.toml（仓库根）
[workspace]
resolver = "2"
members = ["crates/*", "src-tauri"]

[workspace.package]
edition = "2021"
rust-version = "1.94"
```

```toml
# .cargo/config.toml（仓库根）
[build]
# 产物目录保持原位：Tauri CLI 与 CI 的路径都不用改
target-dir = "src-tauri/target"
```

`git mv src-tauri/Cargo.lock Cargo.lock`。`src-tauri/Cargo.toml` 里保留 `[package]` 自己的 `name` / `version` / `edition` / `rust-version`（或改成 `edition.workspace = true`、`rust-version.workspace = true`）。

- [ ] **Step 2: 写失败的路径注入测试**（放在 `crates/singbox-core/src/config/paths.tests.rs`，由 `config_generator.tests.rs` 同级方式挂载）

```rust
#[test]
fn generate_base_config_without_paths_omits_log_output_and_initial_path() {
    let config = generate_base_config(&AppConfig::default(), &GenPaths::default());
    let log = config.get("log").and_then(Value::as_object);
    assert!(log.map(|o| !o.contains_key("output")).unwrap_or(true));
    for rs in config["route"]["rule_set"].as_array().unwrap() {
        assert!(rs.get("initial_path").is_none());
    }
}

#[test]
fn generate_base_config_with_paths_writes_log_output_and_initial_path() {
    let paths = GenPaths {
        kernel_work_dir: Some(PathBuf::from("/tmp/kernel-dir")),
        rule_set_cache_dir: Some(PathBuf::from("/tmp/rs-cache")),
    };
    let config = generate_base_config(&AppConfig::default(), &paths);
    assert_eq!(config["log"]["output"], "/tmp/kernel-dir/sing-box.log");
    let rs = &config["route"]["rule_set"].as_array().unwrap()[0];
    let tag = rs["tag"].as_str().unwrap();
    assert_eq!(rs["initial_path"], format!("/tmp/rs-cache/{}.srs", tag));
}
```

注意：Windows 上路径分隔符是 `\`，断言用 `Path::new(...).join(...)` 的结果做期望值，不要写死 `/`。

- [ ] **Step 3: 移动文件并改 `GenPaths` 接缝**

  - `common.rs`：`kernel_log_output_path` 改为接收 `kernel_work_dir: &Path`；`ensure_kernel_log_output` 等内部调用者改为接收 `Option<&Path>`（`None` 时不写 `output`）。
  - `config_generator.rs`：`generate_base_config` 增加 `paths: &GenPaths`；`log.output` 取 `paths.kernel_work_dir`，`initial_path` 取 `paths.rule_set_cache_dir`（`None` 时保持现有「不写 initial_path」行为）。
  - `config_golden.tests.rs::snapshot_dir()`：按新位置定位 `testdata`。
  - 黄金样本测试传 `GenPaths { kernel_work_dir: Some(PathBuf::from("<LOG_DIR>")), rule_set_cache_dir: None }`——与搬迁前的实际取值一致，保证快照逐字段不变。
  - `DEFAULT_BYPASS_LIST`：定义移到 `crates/singbox-core/src/model/state_model.rs`（与 `AppConfig` 同处），`src-tauri/src/utils/proxy_util.rs` 改为从核心引用（保留 `proxy_util::DEFAULT_BYPASS_LIST` 这个路径对既有调用方可用）。核心 crate 内不得出现对 `src-tauri` 的任何引用。
  - 搬迁前先确认 `state_model.rs` 是否派生了 `sqlx::FromRow` 或用到 tauri 类型。若有，把那些行结构体留在 `src-tauri`（新建 `src-tauri/src/app/storage/rows.rs`），不进核心。

- [ ] **Step 4: 在 `src-tauri` 放再导出垫片**，让旧路径继续可用（本任务不改任何调用方的 import）

  - `app/storage/mod.rs`：`pub use singbox_core::model::state_model::*; pub use singbox_core::model::custom_rule;`（删除对应 `pub mod`）
  - `app/singbox/mod.rs`：`pub use singbox_core::config::{common, config_generator, config_intent, config_render, config_rules, ownership, settings_patch};`，保留 `pub mod config_validator;`
  - `app/core/mod.rs`：`pub use singbox_core::tun_profile;`
  - `src/lib.rs`：`pub use singbox_core::model::entity;` 替代 `pub mod entity;`
  - `src-tauri/Cargo.toml`：`singbox-core = { path = "../crates/singbox-core" }`

- [ ] **Step 5: 修正 ts-rs 导出路径**：被移动文件里的 `export_to = "../src/types/generated/X.ts"` 全部改为 `"../../../src/types/generated/X.ts"`。**注意：ts-rs 的相对基准是 `<包根>/bindings/`，不是包根**——核心 crate 在 `crates/singbox-core/`，到仓库根要退三層（`../../../`）。写成 `../../` 会落到野目录 `crates/src/types/generated/`。在 `src/types/generated/grpc-types.test.ts` 里把断言改为：`crates/` 下所有 `.rs` 的 `export_to` 都以 `../../../src/types/generated/` 开头。

- [ ] **Step 6: 重新生成类型并比对**：`cargo test --manifest-path src-tauri/Cargo.toml --workspace ts_rs`，然后 `git status src/types/generated` 必须为空（生成文件逐字节不变）。

- [ ] **Step 7: 跑全部门禁 + 黄金样本**：`cargo test --manifest-path Cargo.toml --workspace config_golden` → PASS，无 bless。

> ⚠️ 假门禁提醒：黄金测试的模块名若不含 `config_golden`（原为 `golden_tests`），`cargo test config_golden` 会匹配到 **0 个测试** 并假性通过。改完必须确认输出里有 `3 passed`，而不是只看退出码。

- [ ] **Step 8: Commit**（两个提交：先 `git mv` + 垫片 + 路径修正，再 `GenPaths` 接缝与测试）`refactor(core): 抽出 singbox-core（模型 / TUN profile / 配置生成）`

---

### Task 3: 订阅解析器迁入 `singbox-core`

**Files:**
- Create: `crates/singbox-core/src/subscription/mod.rs`
- Move: `src-tauri/src/app/network/subscription_service/parser.rs`、`parser.tests.rs` → `crates/singbox-core/src/subscription/`
- Modify: `src-tauri/src/app/network/subscription_service.rs`（`pub mod parser;` 改为再导出）

**Interfaces:**
- Produces: `singbox_core::subscription::parser::{extract_nodes_from_subscription, collect_unconvertible_clash_proxy_types, …}`（公开项与名字不变）。

- [ ] **Step 1: `git mv` 两个文件**；`subscription_service.rs` 里的 `pub mod parser;` 改为 `pub use singbox_core::subscription::parser;`。

- [ ] **Step 2: 处理依赖内核二进制的用例**：`parser.tests.rs` 里若有用例通过 `std::process::Command` 调真实 `sing-box` 做校验，把该用例留在 `src-tauri`（新建 `src-tauri/src/app/network/subscription_service/parser_kernel_check.tests.rs`），其余全部进核心。核心内不得出现 `std::process`。

- [ ] **Step 3: 验证**：`cargo test --manifest-path src-tauri/Cargo.toml -p singbox-core` → 解析器用例数与搬迁前一致。

- [ ] **Step 4: 跑全部门禁，Commit** `refactor(core): 订阅解析器迁入 singbox-core`

---

### Task 4: `singbox-api` 搬迁并抽出 `GrpcTransport`

**Files:**
- Create: `crates/singbox-api/Cargo.toml`、`crates/singbox-api/src/lib.rs`、`crates/singbox-api/src/transport/mod.rs`、`crates/singbox-api/src/transport/grpc_web.rs`
- Move: `src-tauri/src/app/singbox_api/{client,proto,types}.rs` → `crates/singbox-api/src/`
- Modify: `src-tauri/src/app/mod.rs`（再导出）、`src/types/generated/grpc-types.test.ts`
- Test: `crates/singbox-api/src/transport/tests.rs`

**Interfaces:**
- Produces（`singbox_api`）：
  - `pub trait GrpcStream: Send { fn next(&mut self) -> BoxFuture<'_, ApiResult<Option<Vec<u8>>>>; }`
  - `pub trait GrpcTransport: Send + Sync { fn unary(&self, method: &str, body: Vec<u8>, timeout: Option<Duration>) -> BoxFuture<'_, ApiResult<Vec<u8>>>; fn open_stream(&self, method: &str, body: Vec<u8>) -> BoxFuture<'_, ApiResult<Box<dyn GrpcStream>>>; }`
  - `pub struct GrpcWebTransport`（实现 `GrpcTransport`；承载现有 `build_http` / `build_request` / `build_streaming_request` 与响应头解析）
  - `ApiClientHandle::with_transport(config: ApiClientConfig, transport: Arc<dyn GrpcTransport>) -> ApiResult<Self>`；`ApiClientHandle::new(config)` 等价于 `with_transport(config, Arc::new(GrpcWebTransport::new(config.clone())?))`
  - 其余公开项（`unary`、`unary_with_timeout`、各 `subscribe_*`、各 `*Subscription`、`proto`、`types`）名字与签名不变。

- [ ] **Step 1: 纯搬迁提交**：`git mv` 三个文件；`src-tauri/src/app/mod.rs` 改为 `pub use singbox_api as singbox_api;`；`types.rs` 的 `export_to` 改为 `../../../src/types/generated/`；`src-tauri/Cargo.toml` 加 `singbox-api = { path = "../crates/singbox-api" }` 并移除只被它使用的依赖（`ts-rs`、`futures` 等若仍有其他使用方则保留）。`git status src/types/generated` 为空。Commit `refactor(api): singbox_api 独立成 crate`。

- [ ] **Step 2: 写失败的传输无关性测试**（`transport/tests.rs`）：用一个内存 `FakeTransport`（`unary` 返回预置字节；`open_stream` 返回一个按序吐出预置帧的 `FakeStream`）驱动 `ApiClientHandle::with_transport`：

```rust
#[tokio::test]
async fn handle_is_transport_agnostic_for_unary() { /* unary("GetVersion", ..) 返回 FakeTransport 预置的字节 */ }

#[tokio::test]
async fn handle_is_transport_agnostic_for_streaming() { /* subscribe_status(1) 从 FakeStream 解出 Status；流结束后 next() 返回 Ok(None) */ }
```

帧内容用现有 `encode_field_tag` / `encode_varint` 构造一条合法的 `StatusMessage`。`tokio` 作为 dev-dependency（仅测试用）。

- [ ] **Step 3: 实现 trait 与 `GrpcWebTransport`**：`ApiClientHandle` 持有 `Arc<dyn GrpcTransport>`；`unary_with_timeout` 委托 `transport.unary`；各 `subscribe_*` 改为 `transport.open_stream(...)`，`spawn_*_loop` 改成对 `S: GrpcStream + Send + 'static` 泛型；现有 `HttpStream` 实现 `GrpcStream`。**帧解析、trailer 处理、每条流独立 reqwest client 的隔离策略原样保留**，不重写。

- [ ] **Step 4: 测试通过**：`cargo test --manifest-path src-tauri/Cargo.toml -p singbox-api` → 新旧用例全过。

- [ ] **Step 5: 桌面冒烟**（流式链路被改过，必须实跑）：`pnpm tauri dev` 起应用，导入订阅并启动内核，确认首页速率在刷新、代理页分组可见、日志页有输出；或按 `docs/automation.md` 用浏览器调试桥做一次端到端。结束后关闭。

- [ ] **Step 6: 跑全部门禁，Commit** `refactor(api): 抽出 GrpcTransport，客户端与传输解耦`

---

### Task 5: `src-tauri` 分成 `shared / desktop` 两层

`mobile/` 层在子项目②才出现，这里只整理现有代码。移动是机械的，归属如下：

| 现位置 | 去向 |
| --- | --- |
| `app/storage/{database,database.tests,enhanced_storage_service,enhanced_storage_service.tests,error}.rs` | `src/shared/storage/` |
| `app/network/subscription_service.rs`、`subscription_service/{helpers,mode,auto_update}.rs` | `src/shared/subscription/` |
| `app/singbox/config_validator.rs` | `src/shared/config_validator.rs` |
| `app/core/proxy_service/{grpc_bridge,status,custom_rule_crud,route_rule_reader,platform_policy}` 及测试 | `src/shared/proxy_service/` |
| `app/system/{background_tasks,backup_service,config_service,rule_set_cache_service,startup_refresh_service,startup_restore_service}` 及测试 | `src/shared/system/` |
| `utils/{ansi,config_util,file_util,http_client,log_util,app_util}.rs` | `src/shared/utils/` |
| `app/core/kernel_service/`（整目录）、`app/core/kernel_auto_manage.rs` | `src/desktop/` |
| `app/core/proxy_service/inbound_writer.rs` | `src/desktop/inbound_writer.rs` |
| `app/system/{elevation/、sudo_service.rs、system_service.rs、window_chrome.rs、update_service.rs、update_service.tests.rs}` | `src/desktop/system/` |
| `app/tray/`（整目录）、`platform/`（整目录）、`process/`（整目录） | `src/desktop/` |
| `utils/{process_util,proxy_util}.rs` | `src/desktop/utils/` |
| `app/constants/` | `src/constants/` |

**Interfaces:** 不新增接口。模块路径前缀变化：`crate::app::storage::X` → `crate::shared::storage::X`，`crate::app::tray::X` → `crate::desktop::tray::X`，其余按上表类推。

- [ ] **Step 1: 解开校验器的反向依赖**：`subscription_service/helpers.rs::backup_existing_config` 移到 `shared/utils/file_util.rs`，`config_validator.rs` 与 `subscription_service.rs` 都从那里引用。单独提交 `refactor(storage): backup_existing_config 归位到文件工具`。

- [ ] **Step 2: 搬 shared**：按表 `git mv`；新建 `src/shared/mod.rs`（声明各子模块，并保留 `app/mod.rs` 现有的那些 `pub use` 再导出）；`lib.rs` 加 `mod shared;`。全仓把 `crate::app::storage`、`crate::app::network`、`crate::app::singbox`、`crate::app::proxy_service`、`crate::app::system::{共享项}` 改写为新路径（用编译错误驱动，逐个核对，不要盲替）。门禁通过后 Commit `refactor(tauri): 两端共用代码归入 shared 层`。

- [ ] **Step 3: 搬 desktop**：同法处理上表下半部分；新建 `src/desktop/mod.rs`。Commit `refactor(tauri): 桌面专属代码归入 desktop 层`。

- [ ] **Step 4: 拆掉 `app/` 与垫片**：删除 `src/app/`（含 `AGENTS.md`，文档在 Task 6 重写）；`grep -rn "crate::app::" src-tauri/src` 必须无输出；`grep -rn "pub use singbox_core::config" src-tauri/src` 必须无输出（调用方直接引用 `singbox_core::…`）。Commit `refactor(tauri): 移除 app 模块与过渡垫片`。

- [ ] **Step 5: 跑全部门禁 + `node --test scripts/tauri-commands.test.mjs`**（命令名基线仍为 88）。

---

### Task 6: CI 覆盖新 crate、文档同步

**Files:**
- Modify: `.github/workflows/ci.yml`、`package.json`（如需）
- Create: `scripts/ci-workspace.test.mjs`
- Modify: `AGENTS.md`（根）、`src-tauri/AGENTS.md`、`src/AGENTS.md`、`docs/development.md`、`docs/CHANGELOG.md`、`docs/mobile-unification-design.md`（状态）
- Create: `crates/singbox-core/AGENTS.md`、`crates/singbox-api/AGENTS.md`（承接原 `src-tauri/src/app/AGENTS.md` 里关于这些模块的内容）

**Interfaces:** 无代码接口。

- [ ] **Step 1: 写守护测试** `scripts/ci-workspace.test.mjs`：读取 `.github/workflows/ci.yml`，断言三件事：
  1. `cargo clippy` 与 `cargo test` 两行都包含 `--workspace`，`cargo fmt` 那行包含 `--all`；
  2. `pull_request.paths` 里含 `crates/**`、`Cargo.toml`、`Cargo.lock`、`.cargo/config.toml`（这四条由 Task 2 的修复轮加入；漏掉任何一条，只改核心 crate 的 PR 就不会触发 CI）；
  3. `pull_request` 的 `paths` 过滤存在时，`.github/workflows/` 下其它 workflow 不得有更窄的 paths 过滤漏掉 `crates/**`。
  加进 `test:scripts`。

  > 注：`ci.yml` 的 `--workspace` 已由 Task 2 的修复轮提前落地（引入 workspace 后 `--manifest-path src-tauri/Cargo.toml` 只会选中应用 crate，核心 crate 的 171 个测试（含 3 个黄金样本守护）在 CI 里不再执行）。因此本步的守护测试**写完即为绿**（这是预期的，回归守护价值仍在）；Step 2 变成核对而非改动。**不要把 `--workspace` 删回去。**

- [ ] **Step 3: 文档同步**（对照根 `AGENTS.md` 的 DOC SYNC GATE）
  - 根 `AGENTS.md`：STRUCTURE 加 `crates/`；WHERE TO LOOK 把订阅解析、配置生成、gRPC 客户端的路径改到 `crates/`；COMMANDS 的 cargo 三条改为带 `--workspace`（`AGENTS.md:152-154` 现在是 `cd src-tauri && cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` / `cargo test`——`src-tauri` 已是 workspace 成员且默认成员只有 `sing-box-windows`，这三条现在只测应用 crate，核心 crate 的 171 个测试（含 3 个黄金样本守护）不跑）；NOTES 补一句「`cd src-tauri && cargo test` 只测应用 crate，要测全 workspace 用 `--workspace`」。
  - `src-tauri/AGENTS.md`：模块树改为 `shared / desktop / constants`，命令注册位置不变；`src-tauri/AGENTS.md:53-54` 的 `cd src-tauri && cargo clippy` / `cargo test` 同样要加 `--workspace`。
  - `docs/development.md`：ts-rs 重新生成的命令改为 `cargo test --workspace ts_rs`；`:231-235` 与 `:537` 的 cargo 命令加 `--workspace`。
  - `docs/release-playbook.md`：多处 `src-tauri/Cargo.lock` 路径已失效（锁文件移到仓库根），`git add src-tauri/Cargo.lock` 会失败，需改为 `Cargo.lock`。
  - `docs/CHANGELOG.md` `[未发布]`：一条「内部：抽出共享核心 crate，为安卓端铺路（无用户可见变化）」。
  - 设计文档状态行改为「①已实施」。

- [ ] **Step 4: 跑全部门禁 + 桌面冒烟（同 Task 1 Step 5），Commit** `docs: 同步共享核心抽取后的结构与命令`

---

## 子项目①完成后的入口

| 子项目 | 计划文件 | 开始条件 |
| --- | --- | --- |
| ② 安卓打通 | `docs/mobile-android-bringup-plan.md` | ①全部门禁通过、冒烟通过 |
| ③ 移动端界面 | `docs/mobile-ui-plan.md` | ②的最小闭环在模拟器/真机跑通 |
| ④ 发布与切换 | `docs/mobile-release-plan.md` | ③完成；且维护者已确认 D8（包名与签名）——④涉及对外发布，未经确认不执行 |

②的第一批任务在设计里已经定死，届时直接落成计划：`AppPaths` 注入（设计 D1 的第 6 处耦合点）、依赖按平台拆分、`tauri android init`、Kotlin VPN 插件、`command.sock` 传输、命令通道验证（②的第一个里程碑）。
