# SDD ledger — plan: docs/mobile-unification-implementation-plan.md

Spec: docs/mobile-unification-design.md
Worktree: C:/Users/10322/dev/rust/sing-box-windows-shared-core  (branch refactor/shared-core, from master 7c1207e)

## Rulings

- Ruling: 工作区放在仓库外的同级目录（sing-box-windows-shared-core），而不是默认的 `.worktrees/` — 仓库内 `.worktrees/` 未被 gitignore，建在里面需要在 master 上提交 `.gitignore`，而用户正并行使用 master — 代价：无功能影响，收尾时 `git worktree remove`。
- Ruling: 未等待设计文档的显式批准即开始执行 — 用户原话是「出一个完整实施方案然后推进」，且两次提问对话框均超时未答；全程只在独立分支上做，不合并、不推送、不发版 — 代价：若方向不符，分支上的工作需要返工。
- Ruling: 设计 D8（安卓沿用包名与签名）按推荐项作为默认，但只在子项目④执行；④涉及对外发布，未经确认不执行 — 代价：无（①不触及）。
- Ruling: 子代理工具没有 model 参数，技能里的「按任务选模型」不适用；实现者与评审者都用 general-purpose — 代价：成本偏高。
- Ruling: 设计 D1 的第 6 处耦合点（工作目录 `AppPaths`）随子项目②落地，不进① — 桌面上它不是错，只有安卓需要 — 代价：②开头多一个任务。

## Pre-flight scan

| 任务对 / 任务 | 生产 ↔ 消费 | 结论 |
| --- | --- | --- |
| T0 ↔ T5 | T0 的命令名守护取 `generate_handler!` 路径的末段；T5 改写这些路径的前缀 | 一致：按名字比较 |
| T0 ↔ T6 | 两者都往 `test:scripts` 追加测试文件 | 一致 |
| T2 ↔ T3 | T2 建 workspace 与 crate；T3 往同一 crate 加模块 | 一致 |
| T2 ↔ T4 | T2 把用 ts-rs 的模型移入 core；T4 说「移除只被 singbox_api 使用的依赖」 | 一致：ts-rs 仍被 core 使用，保留 |
| T2 ↔ T5 | T2 放垫片；T5 清垫片 | 一致：T5 Step 4 有清零检查 |
| T4 ↔ T5 | T4 经 `app::singbox_api` 垫片引用；T5 移动 `grpc_bridge.rs` 并清垫片 | 一致：`crate::app::` 清零覆盖 |
| T1 ↔ 其余 | T1 改锁文件；T2 把锁文件移到根 | 顺序正确 |
| T5 ↔ T6 | T5 删 `src/app/AGENTS.md`；T6 重写文档 | 一致 |
| T0 自身 | 测试代码切分 `generate_handler![` 到 `])`，88 项 | 自洽 |
| T2 自身 | 测试断言 `route.rule_set` 与 `log.output`；接口给了 `GenPaths` 路径 | 自洽（已补模块路径） |
| T4 自身 | trait 方法返回 `BoxFuture<'_, …>`，可被 `dyn` 使用；测试用内存假传输 | 自洽 |
| T6 自身 | 守护测试断言 clippy/test 带 `--workspace`、fmt 带 `--all` | 自洽 |

扫描无冲突。

## Baseline (worktree @ 5ab6486 + plan fix)

- JS gates: lint / type-check / format:check / test:i18n / test / test:kernel-targets / test:scripts 全部 exit 0；vitest 20 files / 240 tests。
- cargo test: 393 passed / 0 failed / 3 ignored（另 2 passed 的集成测试），exit 0
- Ruling: 本机 `core.autocrlf=true`，`cargo test` 触发 ts-rs 重写 `src/types/generated/*.ts` 后会有 32 个文件显示为已修改，但内容逐字相同、仅行尾不同 — 计划里「`git status src/types/generated` 为空」的断言改为 `git diff --ignore-cr-at-eol --ignore-space-at-eol --exit-code -- src/types/generated`（退出码 0 即内容不变），并在提交前 `git checkout -- src/types/generated` 还原，禁止把纯行尾改动带进提交 — 代价：若真有内容漂移，该命令会非零退出，不会被掩盖。

## Progress

- Task 0: Ruling: 计划 Task 0 Step 3 给的 `extractCommandNames` 示例代码有缺陷——按逗号切分会把紧跟 `//` 注释行的命令粘进注释分段而被过滤（只得 74 条，实际 88 条）。采纳实现者的修正：先剥掉行注释再切分；接口、断言与基线 88 不变 — 依据：计划的意图是守护 88 条命令，示例代码只是手段 — 代价：计划文档的示例代码需同步更正（已改）。
- Task 0: 评审 Approved（1 Important + 3 Minor）。Ruling: Important「测试文件兼任库、导入会打 TAP 到 stdout」是计划缺陷，采纳评审建议——拆出纯库 `scripts/tauri-commands.mjs`，测试文件只注册测试；接口与断言不变 — 依据：后续任务要复用该函数，而污染 stdout 会破坏后续脚本的机器可读输出 — 代价：多一个文件。
- Task 0: Ruling: Minor「写死 crate:: 前缀」与 Minor「只支持单个 handler 块」纳入同一轮修复（改动同文件同处）— 依据：前者让子项目⑤的路径搬迁产生难懂的失败信息，后者会在子项目②按平台拆分命令表时静默漏掉第二个块 — 代价：无。
- Task 0: minor (deferred): 基线文件与 `baseline.length === 88` 字面量在新增命令时必须同步改——这是计划的刻意设计（子项目①内命令数不变），子项目②新增 VPN 相关命令时需一并更新基线与断言。
- Task 0: fix round 1/5 (3 addressed, 0 open — Important 拆出纯库；Minor 不写死前缀；Minor 支持多 handler 块; commits 4a32702..e0429e3)
- Task 0: complete (commits a877722..e0429e3, review clean after 1 fix round)
- Task 0: minor (deferred): handler 块终止符用启发式 `])`，写成 `let h = tauri::generate_handler![...]` 形式会误判（失败安全：响亮报错，不会静默通过）。子项目②拆分命令表时复查。
- Task 0: minor (deferred): 前缀无关的过滤会接受 handler 块内任何含 `::` 的片段，且不剥块注释（块注释会变成多余名字 → 基线不匹配响亮报错，非静默通过）。
- Task 1: 副作用记录：桌面冒烟启动的实例因单实例机制让用户已安装的那份退出，并替换了用户正在运行的 sing-box 内核进程（37292 → 17388）。核查后用户侧状态健康（app PID 39684 在跑，内核 PID 17388 正常监听 12080）。后续任务的冒烟测试必须先确认目标端口/进程归属，避免影响用户正在运行的实例。
- Task 1: Ruling: 采用定向 `cargo update -p <tauri crates>`（120 个包）而非全量 `cargo update`（328 个包）— 依据：本任务是版本升级，不应顺带升级 serde/tokio/reqwest/sqlx 等无关直接依赖；锁文件一致性已由 `cargo metadata --locked` 与 `pnpm install --frozen-lockfile` 验证 — 代价：个别传递依赖仍有两个版本（如 windows crate 0.61.3 + 0.62.2），属后续可清理项。
- Task 1: complete (commits d79cf42..d7cae03, review clean, no fix round)
- Task 1: minor (deferred): `src-tauri/Cargo.toml:75` 关于 `windows` crate 版本的注释在本次升级后已失实（锁文件现为直接 0.61.3 + 传递 0.62.2）。Task 2 是纯搬迁任务，不夹带无关改动；该项与其它 Cargo.toml 清理项一并留给最终整分支评审统一处理。
- Task 1: minor (deferred): `windows` crate 双版本共存（0.61.3 直接 + 0.62.2 传递）。唯一使用者 `app/system/elevation/windows.rs` 自成一体，无类型混用风险；后续清理需改代码。
- Task 1: minor (deferred): tauri 子树带进了 base64 0.23 / sha2 0.11 / rand 0.10 / tokio-tungstenite 0.30 的并行副本，与应用自身依赖并存（与既有的 reqwest 0.12/0.13、dirs 双版本同类）。
- Task 1: minor (deferred): `interprocess` 版本约束已成死代码——single-instance 2.5.5 改用 zbus，且 `src-tauri/src` 中零引用 `interprocess`。
- Task 1: minor (deferred): npm 侧 `@tauri-apps/plugin-updater` 前端零引用、后端也无对应 Rust 插件（应用更新由 `update_service.rs` 自研），是无用依赖。
- Task 2: Ruling: 计划里的 ts-rs 导出路径 `../../` 有误（ts-rs 基准是 `<包根>/bindings/`，核心 crate 需 `../../../`）；采纳实现者的修正并已用「只跑核心 crate 的 export 测试 → 仓库根 9 个文件被重写、无 `crates/src/`」实证 — 依据：写 `../../` 会落到野目录 `crates/src/types/generated/`，且不会报错 — 代价：无（计划文本已更正）。
- Task 2: Ruling: 计划里的黄金样本门禁命令 `cargo test config_golden` 是假门禁——测试模块原名 `golden_tests`，命令匹配 0 个测试即假性通过；实现者改名为 `config_golden` 后匹配 3 个真实用例 — 依据：门禁必须真的跑到用例 — 代价：无（计划文本已标注该陷阱）。
- Task 2: Ruling: 提交切分与任务书不同（接缝必须在提交一，否则核心 crate 拿不到桌面路径、提交一编译不过）— 依据：两个提交各自可编译且门禁全绿，比字面切分更重要 — 代价：接缝与搬迁在同一提交。
- Task 2: minor (deferred): `src-tauri/src/app/storage/mod.rs` 的 glob 再导出把 `DEFAULT_BYPASS_LIST` 带进了 `app::storage` 命名空间，应用 crate 公开面多了一个名字。
- Task 2: minor (deferred): `docs/release-playbook.md` 多处 `src-tauri/Cargo.lock` 路径已失效（锁文件移到仓库根），发布手册需同步。
- Task 2: observation: `src-tauri/src/app/core/mod.rs` 是死文件（`app/mod.rs` 的内联 `pub mod core {}` 遮蔽了它），Task 5 重排时删掉。
- Task 2: fix round 1/5 (5 addressed, 0 open — CI 补 --workspace、rustdoc 链接 ×2、测试断言去恒真、config_service 直取路径; commits 41d5c67..3aba6d3)
- Task 2: fix round 2/5: 复评发现 `ci.yml` 的 `pull_request.paths` 过滤未含 `crates/**` 与根 workspace 清单 —— 只改核心 crate 的 PR 不会触发 CI，使上一轮修复形同虚设。派第二轮修复。
- Task 2: fix round 2/5 (1 addressed, 0 open — ci.yml pull_request.paths 补 crates/** 与根 workspace 清单; commits 3aba6d3..ffcfdce)
- Task 2: complete (commits d7cae03..ffcfdce, review clean after 2 fix rounds)
- Task 3: Ruling: 解析器迁出后，依赖随包内核二进制的 `converted_outbounds_should_pass_sing_box_check` 不能进核心 crate（核心 crate 的 `CARGO_MANIFEST_DIR` 下没有 `resources/kernel/`）—— 保留在应用 crate 的 `parser_kernel_check.tests.rs` — 依据：核心 crate 必须与「内核二进制随包发布」这一桌面发行形态解耦，否则 CI 里该门禁会 panic — 代价：门禁用例的物理位置与应用 crate 分离。
- Task 3: complete (commit ccd8f14, 自行实现 + 全门禁通过)
- Task 4: Ruling: 传输层抽 trait 而非条件编译 —— 新增 `GrpcTransport` / `GrpcStream` 两个 trait，`ApiClientHandle` 持有 `Arc<dyn GrpcTransport>`，订阅循环泛型化为 `S: GrpcStream + Send + 'static` — 依据：设计文档 D4「内核控制只一份实现、差异只在传输层」；条件编译会让移动端 fork 出第二份协议实现 — 代价：多一层间接，`client.rs` 里 gRPC-Web 帧解析仍依赖 reqwest 类型（帧解析是 gRPC-Web 协议本身，属协议层）。
- Task 4: Ruling: ts-rs `export_to` 路径 `../../` → `../../../`（同 Task 2，crate 深度变化）— 依据：ts-rs 基准是 `<包根>/bindings/`。
- Task 4: Ruling: 桌面端兼容路径用 `app/mod.rs` 的 `pub use singbox_api;` 保持 `crate::app::singbox_api::...` 不变 — 依据：Task 5 才做 `src-tauri` 的 shared/desktop 分层，此处不必提前改动大量调用点。
- Task 4: 门禁: cargo test 399 passed / 0 failed；clippy / fmt / doc 零警告；JS 门禁全绿；`src/types/generated` 内容零变化（仅行尾）。
- Task 4: 修复: `grpc-types.test.ts` 守护测试硬编码旧路径 `src-tauri/src/app/singbox_api/types.rs` → 改为 `crates/singbox-api/src/types.rs`（否则前端测试全红）。
- Task 4: fix round 1/5 (4 Important + 10 Minor addressed — 补 transport/tests.rs；HTTP 语义搬进 transport/grpc_web.rs；reqwest 改 optional + grpc-web feature 门控且不指定 TLS 后端；encode_request_frame 恢复 pub；模块文档分层口径；帧截断错误变体沿用 Http；GrpcFrames 语义统一为取最后一个；read_frame 加 checked_add；删 HttpStreamHandle；补 crate root 再导出；计划文档 export_to 路径更正; commits 2aeef63..cb4a5bb)
- Task 4: 复评结论 Approved with minor notes — I1–I4 全部「已解决」，无 Critical/Important 遗留。
- Task 4: complete (commits 2aeef63..cb4a5bb, review clean after 1 fix round)
- Task 5: Ruling: Step 2/3 的提交切分保留（shared 与 desktop 分两次提交，各自可编译）；`app/core/mod.rs` 是死文件，直接删；`app/storage/mod.rs` 的 glob 再导出改为显式模块路径（收窄公开面，顺带清掉 Task 2 记的 deferred minor）；`PROCESS_MANAGER` 可见性从 pub(super) 放宽到 pub(crate)（共享层要判断内核是否托管）— 依据：共享层不得依赖桌面专属能力，但「内核是否由本程序托管」是两端都需要的事实 — 代价：无。
- Task 5: Ruling: `backup_existing_config` 从订阅层移到 `utils/file_util.rs`（Task 5 Step 1）— 依据：校验器反向依赖订阅层会形成 shared 层内循环依赖。
- Task 5: Ruling: `app/singbox/gen_paths.rs` 归 desktop 层（不是 shared）— 依据：它按桌面运行时状态构造路径注入（内核工作目录 + rule-set 缓存目录），安卓端的路径来源不同。
- Task 5: complete (commits 94fc2ae..19a7069, 3 commits)
- Task 6: 新增 scripts/ci-workspace.test.mjs 守护 CI 的 cargo 门禁必须带 --workspace（src-tauri 是 workspace 默认成员，不带 --workspace 时共享核心的 171 个测试与 3 个黄金样本在 CI 里一次都不跑而 CI 仍绿）；接入 test:scripts（23 tests）。
- Task 6: 文档同步：根/src-tauri AGENTS.md 模块树与 WHERE TO LOOK/CODE MAP 路径；新增 crates/singbox-core/AGENTS.md；docs/development.md 后端分层与 cargo 命令；docs/release-playbook.md 的 Cargo.lock 路径失效修正；CHANGELOG [未发布] 一条内部条目；设计文档状态更新。
- Task 6: 桌面冒烟: 未启动 Tauri 应用（避免顶掉用户正在运行的实例），改为在独立工作目录起一份带 `services: [{type:"api"}]` 的 1.14.4 内核，用 examples/grpc_smoke 连它实跑 —— GetVersion / GetGroups / GetClashModeStatus / SetClashMode / GetStartedAt / SubscribeStatus / SubscribeLog / SubscribeConnections 全部通过；用完即清理，用户的内核（PID 22808，端口 12080）未受影响。
- Task 6: complete (commit c08919a)
- 整分支终审: 结论 Approved with follow-ups（无 Critical）。5 个 Important + 约 20 个 Minor。
  - 终审实测确认：88 命令名/签名零变化（master==HEAD==baseline）；黄金样本逐字节不变；
    生成类型逐字节不变；测试函数名集合「master 有而 HEAD 没有」= 0；
    两个 crate 的依赖边界干净（core 无 tauri/sqlx/reqwest/tokio，api 的 reqwest 只在 transport/）。
  - 终审实测确认移动端可接入性：仓库外独立 crate 只依赖 crates/singbox-core +
    crates/singbox-api（default-features=false）实现自己的 GrpcTransport，编译 + 运行通过。
  - 终审指出 shared/ → desktop/ 仍有 18 处依赖（路径注入 / 内核进程状态 / 应用内更新），
    shared 不是平台中立的 —— 属②的前置解耦点，不是①的漏做（搬迁表本身如此）。
- 终审修复轮 1/5 (5 Important + Minor 批量 addressed, commit cd7499e):
  - I-1 ts-rs 再生成命令双重损坏（cd src-tauri + 路径不解析 + ts_rs 匹配 0 个测试的假门禁）
    → 改为 --workspace export_bindings（实测匹配 32 个用例，ts_rs 仍匹配 0 个）；
  - I-2 export_to 基准说明改为 ts-rs 真实基准 <包根>/bindings/；
  - I-3 shared/mod.rs 的「不得依赖 desktop」改为事实描述 + ②前置解耦清单，设计文档 D1 同步补记；
  - I-4 CI 守护测试加固：新增 workspace members 断言 + 禁止 --exclude/--no-run/--skip/--ignored
    + 逐条检查所有 cargo 命令 —— 上轮实测可行的两条绕过已复现并堵住；
  - I-5 根 AGENTS.md STRUCTURE 块（6 个已不存在的目录）改为三层结构。
- 终审复评 1: 结论 Approved with follow-ups（无 Critical）。I-1/I-2/I-3/I-5 真闭环；
  I-4 只闭环一半 —— 守护测试自身可被绕过（评审实测）：
  (a) members 里去掉 singbox-core → 断言用 startsWith('crates/') 启发式，只要求任意 crates/ 成员；
  (b) exclude = ["crates/singbox-core"] → 断言从不解析 exclude（cargo 的 exclude 对 glob 成员生效）；
  (c) 命令挪进 run: | 多行块 → 守护只解析单行 run:，命令完全隐身。
- 终审修复轮 2/5 (commit ebb7719):
  - IMP-1 成员断言改用 `cargo metadata --no-deps` 的 workspace_members（经 packages 映射回包名）
    —— cargo 自己应用 glob + exclude，字符串启发式绕不过。实测：共享核心被完全移出
    workspace（members 与 src-tauri 的 path 依赖都去掉）时变红；
    注：仅改 members 不足以移除成员 —— path 依赖会自动纳入 workspace（cargo 行为）。
  - IMP-2 命令采集支持 YAML 块标量（run: | / |- / > / >-），块内多行拼成一条命令。
  - MIN-10 补门禁开关校验：fmt 必须带 -- --check、clippy 必须带 -D warnings、
    cargo 命令不得用管道、CI 不得出现 continue-on-error: true。
  - 实测 7 条绕过路径全部变红（原先能过的 3 条现已抓住）。
  - MIN-11 解耦清单补全为逐文件表（此前只覆盖 10/18 处）。
- 终审复评 2: 结论 Changes requested（无 Critical）。8 个 Important 全在守护测试自身：
  上一轮的成员断言可被 3 种写法绕过（改 members / exclude / 多行 exclude）；
  命令采集看不见 `run: |` 多行块；另有 if: false、开关写进注释、shell 包装、
  --doc target 过滤器、[lib] test=false、#[ignore] 等 8 类真实漏网。
  → 评审明确指出：守护 CI「配置」的路线有天然上限，每修一种绕过就冒出下一种。
- 终审修复轮 3/5 (commit a697275) —— 换思路：两条腿走路
  1) 新增 scripts/verify-core-tests.mjs —— **结果层面**的守护。
     不看 CI 配置怎么写，独立跑一次 `cargo test -p singbox-core` 并断言
     「执行用例数 ≥ 171 / failed = 0 / ignored = 0」。
     实测：[lib] test=false → 0 个用例 → 红；黄金样本加 #[ignore] → ignored=3 → 红。
     CI 里作为独立 step；scripts/verify-core-tests.test.mjs 接入 test:scripts（25 tests）。
  2) ci-workspace.test.mjs 继续加固：禁 `if:` 条件、剥 shell 行尾注释后再判开关、
     命令分类不再只看行首、forbidden 增加 --doc/--examples、禁 shell 变量与 GH 表达式传参、
     continue-on-error 大小写不敏感 + 识别 ${{ }}、块标量支持 |2/|+/>2- 等形态、
     clippy 的 -D warnings 正则放宽（合法写法 -Dwarnings 不误伤）。
     实测 12 条绕过全部变红，合法写法不误伤。
- 终审复评 3: 结论 Approved with follow-ups（无 Critical）。2 个 Important + 7 个 Minor：
  - I-1 SINGBOX_BLESS_GOLDEN 环境变量会让黄金样本测试改写快照而不是断言，
    用例照样「通过」但门禁空转，而结果验证看不出来（评审在 /tmp 实测复现）；
  - I-2 结果验证层自身无人看守（删 ci.yml 的 verify step + package.json 的
    test:scripts 项 → 整层静默消失）；
  - 另有 3 处误报（注释里的 continue-on-error / if:、sh -c 包装的引号词边界）。
- 终审修复轮 4/5 (commit 745c183):
  - I-1 verify-core-tests.mjs 检测到 SINGBOX_BLESS_GOLDEN 直接判红 + 给子进程清掉它；
  - I-2 ci-workspace.test.mjs 新增两条断言守住结果验证层的两个落点；
  - M-1/M-2 误报修复（逐行扫描 + 剥行尾注释）；
  - M-3 词边界放宽到引号/右括号；M-4 docstring 更正；M-5 带上 stdout；
  - M-6 基线常量改为 export；M-7 根 AGENTS.md 与 crates/singbox-core/AGENTS.md 同步。
  - 实测：2 个 Important 均变红；3 条误报放行；真实削弱仍变红。
- 终审复评 4（最终）: 结论 **Approved with follow-ups** —— **无 Critical、无 Important**。
  评审实测：守护脚本 21 条变异用例中 9/9 真实削弱全部变红、9/9 合法写法全部放行；
  基线 171 与实际完全一致；88 命令名与签名三方一致（master == HEAD == baseline）；
  黄金样本与生成类型逐字节不变；两个 crate 依赖边界干净；模块三层结构符合设计。
  剩余 8 条均为 Minor。
- 终审修复轮 5/5 (commit 5f9bb40): 修 M-1（禁 && / ; 串联）、M-2（文案）、
  M-7（文档数字：87→88 命令、102→171 测试、53→54 配置字段）。
  核实：crates/singbox-core/AGENTS.md 的「AppConfig 55 个字段」正确（Rust struct
  55 个 pub 字段，与生成类型一一对应），评审的「47」是它自己正则数错，未改。
- 子项目①完成。分支 refactor/shared-core 共 31 个提交，基线 7c1207e (master)。


---

## 子项目②（安卓打通）进度

### 已完成

| 任务 | commit | 内容 |
| --- | --- | --- |
| A1 PlatformProfile | `152eb68` | `crates/singbox-core/src/platform.rs`：`Platform` / `AppPaths` / `PlatformProfile`；配置生成与补丁路径尊重平台开关；移动端不写 `services:[api]`；桌面输出逐字段不变 |
| A3 原生 gRPC | `940e2e2` | `crates/singbox-api/src/transport/grpc_native.rs`：`Endpoint`（Unix/TCP）+ h2 直连原生 gRPC；6 个守护测试跑真实 HTTP/2 服务端，跨平台可执行 |
| A2 共享层解耦 | `b8863c8` | `shared/` → `desktop/` 的 18 处依赖全部解耦：`grep -rn 'crate::desktop::' src-tauri/src/shared/` → **0 处** |

### A2 解耦路径（供②参考）

1. **纯判定逻辑下沉**：`gen_paths` / `configure_std_command` / `kernel_health` / `kernel_installation` / `kernel_state` / `kernel_version` / `proxy_runtime` → `shared/`
2. **trait 注入**：`KernelRuntime`（内核怎么跑）+ `OsProxyController`（系统代理怎么开关），平台壳在 setup 里 `app.manage` 注册
3. **整块移到桌面层**：`background_tasks`（应用内更新安卓走应用商店）

### A2 后的门禁基线

- `cargo test --workspace`：195（tauri）+ 34（api）+ 181（core）+ 2（doctest）= **412 passed / 0 failed**
- `cargo clippy --workspace --all-targets -- -D warnings`：0 警告
- `cargo fmt --all -- --check`：通过
- `pnpm lint` / `type-check` / `test`：240 passed
- `src/types/generated` 内容零变化

### 待办

- A4-1 Tauri Android 工程初始化
- A4-2 libbox AAR 集成
- A4-3 Kotlin VPN 层插件
- A4-4 移动端命令分流与事件中继
- A4-5 APK 构建与冒烟验证
- B 移动端界面 / C 发布与切换


### A4（安卓打通）进度

| 任务 | 状态 | 内容 |
| --- | --- | --- |
| A4-1 Tauri Android 工程 | ✅ | `tauri.android.conf.json`（identifier `cn.moncn.singbox`）+ `src-tauri/gen/android/`；`scripts/setup-android-project.mjs` 固化 Gradle 补丁（init 可重复执行） |
| A4-2 libbox AAR | ✅ | `scripts/build-android-libbox.sh`（从源码构建，输出到 `gen/android/app/libs/`，不入库）；Gradle 引入 + `abiFilters` 限定 arm64-v8a/x86_64 |
| A4-3 Kotlin VPN 层 | ✅ | 迁移 `vpn/` 10 个文件 + 新增 `SingBoxEngine` / `VpnPlugin`（Tauri 插件）/ `VpnConfigProvider`；**旧项目约 400 行的 Kotlin gRPC 客户端整体删除** |
| A4-4 命令分流 | ✅ | `desktop` 模块整体 `#[cfg(desktop)]`；命令注册按平台打 cfg；新增 4 个移动端命令；gRPC 桥接按平台选传输 |
| A4-5 APK 构建 | 🔄 | `pnpm tauri android build --debug --target aarch64` |

#### 关键决策与踩坑

- **Tauri identifier 不允许下划线**：`cn.moncn.sing_box_windows` 被拒。改为
  - `identifier` / `namespace` = `cn.moncn.singbox`（源码包名，Kotlin 包路径跟随）
  - `applicationId` = `cn.moncn.sing_box_windows`（**保持旧包名**，覆盖升级 + 旧数据原地保留）
  - 两者不同是 Android 允许的
- **openssl 在 Android 上无法编译**：`native-tls` → `openssl-sys` 在 NDK 下失败。
  移动端改用 `rustls-tls` + `default-features = false`（Cargo 对同名依赖取 features 并集，
  不关掉 default 就会把 openssl 拉回来）；`sqlx` 去掉 `runtime-tokio-native-tls`；
  `tokio-tungstenite` / `rfd` / 桌面插件移到 `cfg(not(android))` 段
- **Kotlin → Rust 没有反向消息通道**：Tauri 安卓插件只有 `run_mobile_plugin` 单向调用。
  内核请求重载配置改用「标记 + Rust 轮询」（`VpnConfigProvider` / `consumeReloadRequest`）
- **移动端工作目录**：`dirs::cache_dir()` 在 Android 上不可持久化 →
  `app_util::set_work_dir_override` + `app.path().app_data_dir()` 注入
- **移动端日志**：不落文件，走 logcat（`create_log_sink` 在 mobile 下返回 None）

#### A4 后的门禁基线

- `cargo check --workspace`（桌面）：0 错误 0 警告
- `cargo ndk -t arm64-v8a check --workspace`（安卓）：0 错误 0 警告
- `cargo test --workspace`：412 passed / 0 failed（桌面行为未变）


### A4-5 APK 构建：✅ 成功

```
pnpm tauri android build --debug --target aarch64
→ src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
```

验证：
- 包名 `cn.moncn.sing_box_windows`（**旧包名**，可覆盖升级、旧数据原地保留）
- 内含 `lib/arm64-v8a/libapp_lib.so`（Rust/Tauri）+ `lib/arm64-v8a/libbox.so`（进程内内核）
- debug 包 423 MB（未 strip + 含 x86_64 的 libbox）；release 需重新验证体积

### 最终门禁（全部在最终树上实跑）

| 项 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | ✅ |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ 0 警告 |
| `cargo test --workspace` | ✅ **412 passed / 0 failed** |
| `cargo ndk -t arm64-v8a check --workspace` | ✅ 0 错误 0 警告 |
| `pnpm lint` / `type-check` / `format:check` | ✅ |
| `pnpm test:i18n` | ✅ 566 keys |
| `pnpm test` | ✅ 240 passed / 20 files |
| `pnpm test:scripts` | ✅ 28 passed（新增平台分组基线） |
| `pnpm test:kernel-targets` | ✅ 3 passed |
| `node scripts/verify-core-tests.mjs` | ✅ 181 用例（基线 171），无 ignored |
| `git diff --ignore-cr-at-eol -- src/types/generated` | ✅ 退出 0（内容零变化） |
| 命令名 | desktop **88**（与整合前完全一致）/ mobile 52 |

### 提交（子项目②）

```
152eb68 feat(core): 引入 PlatformProfile 参数化平台差异
940e2e2 feat(api): 新增原生 gRPC 传输（移动端 Unix socket）
b8863c8 refactor(tauri): 解耦 shared 层对 desktop 层的 18 处依赖
7f1818d feat(android): 打通 Tauri 安卓目标（进程内 libbox + 原生 gRPC）
135e3b2 style: cargo fmt 修正移动端改动
249e129 test(scripts): 命令名基线改为按平台分组
07fbc7b docs: 同步安卓端并入后的结构、命令与构建说明
```

### 剩余待办

**子项目②收尾**
- [x] 事件中继共享化：`desktop/kernel_service/event.rs` → `shared/proxy_service/event_relay.rs`，
      `start_event_relay(app, handle)` 由调用方建 handle（桌面 gRPC-Web / 移动原生 gRPC），
      移动端在 `mobile_start_kernel` 里启动 —— 四路推送与桌面端完全一致
- [ ] 真机验证：安装 APK → 导入订阅 → 连接 VPN → 验证流量与状态页
- [ ] release 构建：签名（沿用旧 `release.jks`）、体积、16KB 页对齐（libbox.so 是 Go 编译，
      需确认是否满足 Android 15 的 16KB 要求）
- [x] 移动端「订阅更新后重载内核」的完整链路（commit `4567c45`）：
      `MobileKernelRuntime::auto_manage` 不再是空实现——内核没跑就启动、跑着就重载；
      `mobile_reload_if_requested` 消费内核的重载标记并真正执行重载；
      前端在状态轮询里顺带消费

**子项目③（移动端界面）**
- [ ] `MobileShell` 布局、窄屏适配、移动端专属页面、四语言文案

**子项目④（发布与切换）**
- [ ] 签名配置、旧数据迁移、APK 发布流程、iOS 落点文档


### 提交（事件中继共享化）

```
e095c58 refactor(tauri): 事件中继归入共享层，移动端接入
```

**为什么**：gRPC 订阅 → Tauri event 的中继只依赖协议层，与「内核怎么连」无关。
原先它在 `desktop/kernel_service/event.rs`（因为桌面端先有），搬进共享层后
移动端直接复用 —— 移动端因此**不需要任何 Kotlin 侧的事件转发代码**。


---

## 子项目③（移动端界面）完成

| 任务 | commit | 内容 |
| --- | --- | --- |
| B1 平台能力开关（后端） | `a81c3c9` | `shared/system/platform_info.rs`：平台标识 + 7 项能力开关；`get_platform_info` 从 `desktop::update_service` 移到共享层（原先移动端压根问不到平台） |
| B2 平台能力开关（前端） | `a81c3c9` | `usePlatformCapabilities`：模块级单例，并发只发一次请求，失败按最保守兜底 |
| B3 移动端布局 | `a81c3c9` | `MobileTabBar`（6 个高频页面）+ MainLayout 移动端隐藏侧栏 |
| B4 首页移动端主操作 | `a81c3c9` | 主按钮 = 连接/断开 VPN（`mobile_start_kernel` / `mobile_stop_kernel`）；隐藏系统代理与 TUN 卡片 |
| B5 设置页按能力显隐 | `a81c3c9` | 移动端隐藏「下载/导入内核」tab、开机自启与托盘行为、应用内更新 |
| B6 i18n | `a81c3c9` | 4 语言包新增 `connectSuccess` / `disconnectSuccess` / `connectFailed` / `disconnectFailed` |

**测试**：能力开关 5 项 + 布局接线 5 项 = 10 项新守护测试。

---

## 子项目④（发布与切换）完成

| 任务 | commit | 内容 |
| --- | --- | --- |
| C1 旧数据迁移 | `d2a8a4b` | `mobile/legacy_migration.rs`：`singbox.json` / `subscriptions.json` / SharedPreferences → 新存储；4 个单元测试 |
| C2 发布签名 | `d2a8a4b` | `build.gradle.kts` 从 `keystore.properties` 读签名（密钥口令不入库）；补丁固化在 `setup-android-project.mjs` |
| C3 16KB 页对齐 | `d2a8a4b` | `build.rs` 加 `-Wl,-z,max-page-size=16384`；实测 `libapp_lib.so` LOAD 对齐 0x1000 → 0x4000 |
| C4 iOS 落点文档 | `d2a8a4b` | `docs/mobile-platform-extension.md`：复用边界、iOS 三个特有约束、五个待解问题 |

### 关键实现说明

**包名与签名的两段式**：Tauri 的 `identifier` 不允许下划线，
因此 `identifier`/`namespace` = `cn.moncn.singbox`（源码包名），
`applicationId` = `cn.moncn.sing_box_windows`（旧包名，保证覆盖升级）。
签名沿用旧应用的 `release.jks`。

**工作目录取 `filesDir` 根**：不是 `app_data_dir()`（= `filesDir/{identifier}`）。
旧应用把数据直接放在 `filesDir/` 根（`singbox.json`、`subscriptions.json`），
取根目录后旧数据原地可见，迁移只需「读旧文件 → 写新存储」。
顺带与 libbox 的 `basePath` 同一棵树。

**迁移逻辑在所有平台编译**：只依赖 std + 共享存储，不依赖 Android API，
因此它的单元测试能在桌面 CI 上跑到，不会变成「只在 Android target 编译」的死代码。

### 门禁（子项目③④后）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **418 passed**（新增 6 项：平台能力 2 + 迁移 4） |
| `cargo ndk -t arm64-v8a check` | ✅ |
| `pnpm lint` / `type-check` / `format` / `i18n` | ✅（i18n 573 keys） |
| `pnpm test` | ✅ 250 passed / 22 files |
| `src/types/generated` | ✅ 内容零变化 |
| 命令名 | desktop 88 / mobile 52 |

### 剩余待办

- [ ] **release APK 构建验证**（进行中）：确认签名生效、产物体积、16KB 对齐在 APK 内
      （已修三个 Kotlin DSL 坑：Properties().apply 返回 Unit、android{} 块内 java.util 解析成
      Gradle 扩展、storeFile 相对 app 模块解析成 app/app/... —— 都固化进 setup-android-project.mjs）
- [ ] **真机验证**：安装 APK → 导入订阅 → 连接 VPN → 验证流量与状态页（需要设备）
- [x] 移动端「订阅更新后重载内核」的完整链路（commit `4567c45`）：
      `MobileKernelRuntime::auto_manage` 不再是空实现——内核没跑就启动、跑着就重载；
      `mobile_reload_if_requested` 消费内核的重载标记并真正执行重载；
      前端在状态轮询里顺带消费
- [ ] 子代理独立评审（每阶段一次）


---

## 独立评审与修复（第一轮）

评审范围：`5f9bb40..4567c45`（12 个提交），只读评审，**结论 Changes requested**。

### Critical（4 条，全部已修）

| 编号 | 问题 | 影响 | 修复 |
| --- | --- | --- | --- |
| C1 | Rust 发 `config_path`、Kotlin 收 `configPath`；Tauri 安卓侧 Jackson **无命名策略** | 参数被静默丢弃 → 安卓内核**永远启不动** | 统一 snake_case；新增跨语言契约守护测试 |
| C2 | `VpnInfo` 无 camelCase 转换且每字段带 `#[serde(default)]` | 字段名对不上**静默取默认值** → socket 恒空、`kernel_running` 恒 false | 去掉 `serde(default)`，字段名对不上立刻报错 |
| C3 | `core:window:allow-unmaximize` 被换成 `allow-unminimize` | 桌面端「还原窗口」被 ACL 拒绝，且窗口状态不再回写数据库 | 还原为基线值 |
| C4 | 命令基线过期（desktop 88→89 / mobile 52→55） | `pnpm test:scripts` 直接红 | 基线记录「整合前的 88 条」+ 显式登记的新增 |

### Important（11 条，全部已修）

I1 移动端仍写 `services:[api]`（无鉴权控制端口）· I2 旧订阅选中项按 id 匹配 ·
I3 迁移标记只在全部成功时写 · I4 旧设置读取类型修正并接入启动流程 ·
I5 读失败不再用默认值覆盖用户配置 · I6 停止 VPN 不再吞异常 ·
I7 `isRunning` 拆成 `isServiceRunning` / `isCoreRunning` ·
I8 内核生命周期走单线程串行队列（断连重连竞态） ·
I9 原生 gRPC 超时覆盖整个请求（含 body） ·
I10 CI 增加 grpc-native 测试步骤 + 补 0x80 body trailer 帧用例 ·
I11 拆出 `supports_update_check`，macOS/Linux 桌面端恢复更新入口。

### Minor（处理 5 条）

M4 libbox 16 KB 对齐自动断言 · M5 abiFilters（见下）· M6 同义反复测试重写 ·
M7 布局守护测试重写（绑定到具体元素）· M8 探测失败时不渲染平台导航 ·
M12 缺签名时 release 构建 fail-fast。

### 顺带发现并修复的结构问题

- **Kotlin 源码移出 `gen/android`**：`tauri android init` 会重建整个工程，
  放在 `gen/` 下会被无声覆盖。现由 `setup-android-project.mjs` 注入，
  事实来源在 `src-tauri/mobile/kotlin/` 与 `src-tauri/mobile/AndroidManifest.xml`。
- **新增跨平台命令门面 `mobile/commands.rs`**：命令名与语义固定，
  平台实现按 `target_os` 分派 → iOS target 不再被安卓专属代码挡住
  （新增 `scripts/mobile-platform-boundaries.test.mjs` 守护这条边界）。

### 门禁（评审修复后）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **427 passed** |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed**（CI 新增此步骤） |
| `cargo ndk -t arm64-v8a check` | ✅ 0 错误 0 警告 |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **251 passed** / 22 files |
| `pnpm test:scripts` | ✅ 32 passed（新增 mobile-platform-boundaries 4 项） |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |
| 命令集 | desktop **89**（整合前 88 + 显式登记 1）/ mobile **55** |

### 延后处理（与本次整合无关的既有技术债，不动以免引入桌面端回归）

- `cargo` 的 `unused_dependencies` 警告：`aes-gcm` / `interprocess` / `rand` / `tokio-tungstenite`
- `windows` crate 的版本注释失实
- tauri 子树的并行副本
- `@tauri-apps/plugin-updater` 零引用
- `glob` 的再导出扩大了公开面


---

## 发布产物验证（release APK / AAB）

构建命令（需要 NDK + JDK 21 + Android SDK 35-37）：

```bash
export ANDROID_HOME=C:/Users/10322/AppData/Local/Android/Sdk
export ANDROID_SDK_ROOT=$ANDROID_HOME
export NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018
export JAVA_HOME="C:/Users/10322/AppData/Local/mise/installs/java/21.0.13+9.0.LTS"
pnpm tauri android build --target aarch64 x86_64
```

| 产物 | 路径 | 大小 |
| --- | --- | --- |
| APK | `src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk` | 220 MB |
| AAB | `src-tauri/gen/android/app/build/outputs/bundle/universalRelease/app-universal-release.aab` | 77 MB |

### 验证结果

| 项 | 结果 |
| --- | --- |
| 包名 | `cn.moncn.sing_box_windows`（旧包名 → 可覆盖升级） |
| 签名 | `CN=SingBox Windows Android, OU=Mobile, O=Moncn`；SHA-256 `c5ff7448…847d4` |
| 密钥一致性 | `release.jks` 与旧安卓仓库的 MD5 相同（`c5170ae95eb5de05eda6637d07f3f925`）→ **同密钥，覆盖升级可行** |
| ABI 覆盖 | `lib/arm64-v8a/{libapp_lib.so, libbox.so}` + `lib/x86_64/{libapp_lib.so, libbox.so}`（两个 ABI 都有 Rust 库） |
| 16 KB 页对齐 | `libapp_lib.so` 的 LOAD 段对齐 **0x4000**（`build.rs` 的 `-Wl,-z,max-page-size=16384` 生效）；`libbox.so` 本来就是 0x4000 |
| APK 内 zip 对齐 | `zipalign -c -P 16 -v 4` → **Verification successful** |
| apksigner | `verify` 通过 |

### 期间修掉的构建阻塞

1. **Kotlin DSL 的 `Properties().apply { }`** —— `apply` 的返回值是 `Unit`，
   赋值后 `keystoreProperties` 被推断成 `Unit` → 后续 `.getProperty` 全部编译失败。
2. **`android { }` 块内的 `java.util.Properties()`** —— `java` 被解析成 Gradle 的
   `java` 扩展 → 改用文件顶部已有的 `import java.util.Properties`。
3. **`storeFile = file(...)`** —— 相对 **app 模块**解析，得到 `app/app/signing/...`
   → 改用 `rootProject.file(...)`（相对 `gen/android/`）。
4. **签名配置缺失时静默产出未签名 APK** → release 任务且无 `keystore.properties`
   时直接抛 `GradleException`，给出可操作的提示。

以上四点都固化进 `scripts/setup-android-project.mjs`（幂等补丁器），
`tauri android init` 后重跑 `pnpm android:setup` 即可复现同样的工程。

### 仍需真机验证（当前环境无设备）

- 安装 APK（覆盖旧应用）→ 导入订阅 → 连接 VPN → 验证流量与状态页
- 「订阅更新后重载内核」在真机上的完整链路
- Android 15 的 16 KB 页设备上的实际加载


---

## 收尾批次：启动链按能力裁剪 + 两个跨平台命令下沉

### 补齐子项目③ 的 B5

「启动链按能力裁剪」此前没做，移动端启动会调用桌面专属命令：

| 问题 | 修复 |
| --- | --- |
| `trayStore.initTray()` 无条件调用，`tray_*` 在移动端未注册 | 按 `supportsTray` 裁剪 |
| `get_window_control_mode` 是桌面专属命令 | 移动端短路为 `native` 模式 |

**关键坑**：能力**探测失败 ≠ 不支持**。探测失败时能力开关是保守兜底值（全 false），
若据此判定「移动端」，Windows / Linux 桌面端会丢掉自绘的窗口按钮，用户关不掉窗口。
因此判定必须**同时**要求「探测成功」（`capabilitiesLoaded && !supportsWindowControls`）。

### 下沉两个本来就跨平台的命令

排查「移动端可见页面里调用了哪些桌面专属命令」时发现两个命令的实现本就是跨平台的，
只是注册在桌面层：

- `get_detailed_platform_info`（纯信息查询）→ `shared::system::platform_info`
- `toggle_ip_version`（实现就是共享层的 `update_dns_strategy`）→ `shared::system::proxy_runtime`

移动端命令集因此从 55 增至 57。

### 新增守护

`scripts/mobile-desktop-command-usage.mjs` + 2 条守护测试：

- 移动端可见范围内对桌面专属命令的调用点**没有扩大**（白名单制，
  每条都必须写清为什么不可达，否则测试变红）；
- 当前 7 处白名单逐条核实为不可达（被能力开关或平台条件挡住）。

### 文档同步

- `docs/mobile-unification-implementation-plan-2.md` 新增「实施结果对照」一节，
  逐条记录 A/B/C 各项的落地状态与**三处实质差异**
  （C1 沿用旧口令而非换新口令、C3 发布流水线未做、B3 未做视觉窄屏重排）；
- 台账从工具目录复制到 `docs/mobile-unification-progress.md` 入库。

### 门禁（收尾）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **427 passed** |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed** |
| `cargo ndk -t arm64-v8a check` | ✅ |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **253 passed** / 22 files |
| `pnpm test:scripts` | ✅ **34 passed** |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |
| 命令集 | desktop **89** / mobile **57** |
| release APK | ✅ 210 MB，双 ABI，已签名（与旧应用同密钥），`zipalign -P 16` 通过 |


---

## 第二轮复评（独立评审代理）

复评范围：`4567c45..7311390`（6 个提交），结论 **Changes requested**。

判定：第一轮 4 个 Critical 中 **3 个已彻底修复、1 个只修了一半**；
11 个 Important 中 **8 个已修、3 个部分修复**。

### 第二轮发现的问题（全部已修）

| 编号 | 严重度 | 问题 | 修复 |
| --- | --- | --- | --- |
| C-1 | 🔴 Critical | **订阅更新路径仍写 `services:[api]`** —— `generate_config_with_nodes` 没带 profile。安卓用户在「订阅」页点更新 → 活动配置被整份重写并写入无鉴权的 `127.0.0.1:12081` → 设备上任意应用可切出站 / 断连接 / 改模式。且 `ensure_api_service` 在移动端只 early-return，**清不掉**历史脏配置 | 生成函数加 `&PlatformProfile` 形参，订阅与手动导入两条路径都传 `platform_profile()`；`ensure_api_service` 在 `!write_api_service` 时**主动移除**已有的 `type:"api"` 条目；补 2 条守护用例（订阅路径不产生 services / 移动端补丁清除历史条目） |
| I-1 | 🟠 Important | `plugin_contract.rs` 的 Rust 侧字段列表**硬编码在测试里** → 给 `VpnInfo` 加字段时测试不会红，但真机上 `missing field` 会让 `info` 命令整体失败 | `VpnInfo` / `LegacySettings` 派生 `Serialize`，测试用 `serde_json::to_value` 从结构体本身导出字段名 |
| I-2 | 🟠 Important | `stripComments` 先剥行注释再剥字符串 → 字符串里的 `//`（本仓库大量 URL 常量）被当行注释 → 引号失衡 → 整段代码被吞 → 平台边界引用对守护**不可见** | 调换顺序（先剥字符串），并补 2 条自检用例（剥离不得吞掉非注释代码 / 注释里的平台引用不算数） |
| I-3 | 🟠 Important | `SingBoxEngine.reload()` 不在单线程生命周期队列内 → 可与 stop / release 并发，拿到**已释放的 native 句柄**（`runCatching` 拦不住 native 崩溃） | `VpnPlugin.reload` 改走 `submitAsync` 队列；新增 `serverClosed` 标记，`reload` 遇到已释放的句柄直接失败而非崩溃 |
| I-4 | 🟠 Important | `onDestroy` 的 `release()` 入队时刻由线程池决定，可能晚于新实例的 `start()` → 队列变成 `[start, release]` → 刚起来并显示「已连接」的内核被整个拆掉，全程无报错 | `SingBoxEngine` 引入**代次（epoch）**；服务实例在 `onCreate` 领一个代次，`releaseIfEpoch` 只在代次仍是当前值时才释放 |
| I-5 | 🟠 Important | 「连接中 → 立刻断开」时序下，`start()` 结束后的回调无条件写 `CONNECTED` → `state=connected` 而 `kernel_running=false`，自相矛盾 | 回调里比对代次，实例已更替则丢弃过期的 `CONNECTED` |
| M-1 | Minor | `mobile_kernel_status` 注册但前端无调用点 | 注释写明是「预留」：顶栏状态走事件链，这条命令留给后续的移动端诊断页 |
| M-2 | Minor | `toggleMobileVpn` 裸 `catch` 吞掉后端的具体原因 | 改用现成的 `extractKernelErrorMessage`，把「用户未授予 VPN 权限」「当前平台暂不支持」透出来 |
| M-3 | Minor | setup 脚本的 Kotlin 注入不清陈旧文件 → 源目录删掉的 `.kt` 会留在 `gen/` 里继续编译 | 拷贝前先清掉目标目录里的旧 `.kt` 与 `vpn/`（Tauri 生成的 `generated/` 不在拷贝目标内，不受影响） |
| M-4 | Minor | 台账里「移动端不写 services」的结论与当时现状不符 | 修完 C-1 后该结论成立，并在本节记录 C-1 的来龙去脉 |

### 第二轮复评确认已修好的（复评代理逐条核实）

- **C1**：Tauri 安卓侧 Jackson 确无命名策略（`PluginManager.kt:74-75` 只关了
  `FAIL_ON_UNKNOWN_PROPERTIES`）；两侧字段名已统一 snake_case；
  契约测试的提取器在「类/函数不存在」时会 panic 而非假绿。
- **C2**：契约结构体上已无 `#[serde(default)]`；`consumeReloadRequest` 走
  `resolveObject` → `serde_json::from_str("true")` → `from_value::<bool>` → 类型完全对得上。
- **C3**：与整合前基线 `4a32702` 逐行对比，`allow-unmaximize` 已还原；
  `autostart` / `opener` / `websocket` 三条权限是**搬家**到 `desktop.json`
  （`autostart:default` 的内容与原来的三条完全等价），不是丢失。
- **C4**：复评代理把 `4a32702` 的 lib.rs 喂给仓库自己的提取器，
  确认 `desktopBeforeIntegration` 与真实基线**逐条一致**；
  并推演了「加一条命令」「删一条命令」「把命令挪到移动端」三种情况，
  守护测试**都会变红**。
- **I11**：macOS/Linux 桌面端恢复「检查更新」与「打开发布页」；
  移动端整个更新板块仍隐藏，且 `check_update` 是 `#[cfg(desktop)]` 不会被误调。
- **Kotlin 注入完整性**：`git ls-files src-tauri/mobile/kotlin` = 14 个文件，
  `gen/android` 下已无手写源码与 Manifest 残留；注入的 Manifest 与
  `7f1818d`（已验证构建成功的那个提交）**完全一致**。

### 门禁（第二轮修复后）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **430 passed**（新增 3 项守护） |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed** |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **253 passed** / 22 files |
| `pnpm test:scripts` | ✅ **36 passed**（新增 2 条 stripComments 自检） |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |


---

## 第三轮复评（独立评审代理）

复评范围：`7311390..6eb3b08`，结论 **Changes requested**。

判定：上一轮的 C-1 **主路径**已修好，但「启动恢复」路径没覆盖 → Critical 的
**危害本身**仍然活着（受影响用户升级后端口仍开着）；I-5 的 CONNECTED 守卫
**没覆盖它声称的场景**；I-2 的顺序调换**引入了另一种静默失效**。

### 本轮修复

| 编号 | 严重度 | 问题 | 修复 |
| --- | --- | --- | --- |
| C-1 残留 | 🔴 Critical | **启动恢复路径不清洗历史脏配置** —— `ensure_singbox_config` 在「配置已存在且合法」时直接返回，整条补丁链都不跑；从 `.bak` 恢复也是逐字复制。对上一轮 build 写出过 `services:[api]` 的用户：升级后若订阅刷新失败（离线 / 无活动订阅），**无鉴权的 127.0.0.1:12081 控制端口仍然开着** | 启动时（配置已存在 / 从 .bak 恢复后）做平台感知的清洗；「只改端口」补丁路径同样清洗（第三方配置里就可能带着）；`remove_api_service_entry` 提到 crate 公开 API；补 2 条守护用例 |
| I-5 残留 | 🟠 Important | CONNECTED 守卫用的是**服务实例代次**，而它只在 `onCreate` 变化 →「同一实例内连接中→断开→再连」时代次不变，过期回调照样写 CONNECTED → `state=connected` 而 `kernel_running=false` | 引入**启动代次**（`startTunnel` 递增、`stopTunnel` 作废进行中的启动），与实例代次双判据 |
| Important-2 | 🟠 Important | 剥离顺序调换引入新的静默失效：注释 / char 字面量 / 原始字符串里**一个不成对的引号**会让字符串正则跨行吞代码。实测本仓库已有 2 个文件踩中（`update_service.rs` 44%→11%，238 行被吞） | 改成**单趟词法扫描器**（`scripts/strip-rust-comments.mjs`）：按词法跳过行注释、块注释（可嵌套）、普通字符串、原始字符串、字符字面量，并区分生命周期标注；守护补 6 条（含「剥离不会吞掉 `crate::` 引用」的兜底） |
| Important-3 | 🟠 Important | `submit` 重构成走 `submitAsync` 后异常被 `completeExceptionally` 吞掉且没人 `get()` → 生命周期动作失败时日志里什么都没有 | 用 `whenComplete` 显式打日志 |
| Important-4 | 🟠 Important | Rust 侧 `run_mobile_plugin` 内部是**无超时**的阻塞等待 → Kotlin 卡住就永久挂住并占住一个 tokio worker | 改用 `run_mobile_plugin_async` + Rust 侧超时（35s > Kotlin 侧重载的 30s） |
| Minor-1 | Minor | setup 脚本 `readdirSync` 早于 `mkdirSync` → 半初始化状态 ENOENT 崩 | 调整顺序 |
| Minor-2 | Minor | 注释称 Tauri 的 `generated/`「不在拷贝目标内」——**与事实不符**（它在 `cn/moncn/singbox/generated`，**在**目标目录内） | 清理改用**白名单**（只删 `vpn/` 与顶层 `*.kt`），明确排除 `generated/` |
| Minor-3 | Minor | epoch 注释说「启动也推进」，实际只有创建实例与成功释放推进 | 修正注释，并注明代次**不覆盖**「同实例重连」（那是启动代次的职责） |
| Minor-4 | Minor | `SingBoxEngine.start()` 复用分支失败时 native 句柄泄漏（catch 只关局部 instance，此分支为 null） | 复用分支失败时也关掉老的 CommandServer |
| Minor-5 | Minor | `apply_app_settings_to_config` 是无 profile 的公开 API（footgun） | 改为必须显式传 `&PlatformProfile` |

### 复评确认已修好的

- **C-1 主路径**：`generate_config_with_nodes` 的 profile 是**必填形参**，
  编译器强制 4 个调用点全部传；`ensure_api_service` 的调用点在
  `if ownership.managed` **之外** → 外来配置也会被清理。
- **守护用例有效性**：复评推演了「`services: []` 空数组」的情形——
  `services_of` 返回 `Some(&[])` → `is_none()` 为 false → 断言**变红**，
  即断言比预期更严；桌面端正向对照让「生成器整体不写 services」会 panic，
  不可能恒真。
- **I-1 契约字段派生**：结构体加字段 → 字面量编译错误 + 集合不等，**双向漂移都抓住**。
- **epoch 守卫不泄漏**：命令服务是全局单例，新实例会复用它 →
  「常驻复用避免 Go 堆增长」的设计意图反而被保住了。
- **桌面端零行为变化**：黄金样本 + `desktop_profile_output_matches_legacy_default` 全绿；
  `src/types/generated` numstat 全 0/0。

### 门禁（第三轮修复后）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **431 passed** |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed** |
| `cargo test -p singbox-core` | ✅ **184 passed**（含 4 条黄金样本守护） |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **253 passed** / 22 files |
| `pnpm test:scripts` | ✅ **40 passed** |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |


---

## 第四轮：门禁缺口（自己发现，非评审提出）

改完第三轮修复后跑 Android 构建，**直接编译失败**——插件调用异步化后漏了 await。

根因是**门禁缺口**而非代码错误：移动端专属的 Rust 代码**只在 Android target
下编译**，桌面 CI 跑 `--workspace` 时 `cfg(not(desktop))` 分支根本不参与编译。
桌面测试全绿 → 漏掉了移动端专属的编译错误。

修法：

1. CI 增加「Rust check (Android target)」步骤
   （`cargo ndk -t arm64-v8a check --workspace`，只 check 不出 APK）；
2. 新增 2 条 CI 守护测试，确保这条步骤**存在**且**带 `--workspace`**
   ——防止它被悄悄删掉或改成只查一个 crate；
3. 补上漏掉的 await（`info` / `start` / `stop` / `consume_reload_request`
   异步化后的所有调用点，含 `mobile::commands::native_transport` 门面）；
4. AGENTS.md 的安卓门禁段标注「改任何 Rust 代码后都必须跑这条」。

**教训**：移动端代码路径在桌面 CI 上是**零覆盖**的。之前三轮评审都没发现这一点，
是因为评审代理也被禁止运行 `cargo ndk`（太慢）——但它本来就应该被 CI 覆盖，
而不是靠评审代理手动跑。

### 最终门禁（全部通过）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **431 passed / 0 failed** |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed** |
| `cargo test -p singbox-core` | ✅ **184 passed**（含 4 组黄金样本守护） |
| `cargo ndk -t arm64-v8a check` | ✅ **0 错误 0 警告** |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **253 passed** / 22 files |
| `pnpm test:scripts` | ✅ **42 passed** |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |
| 命令集 | desktop **89**（整合前 88 + 显式登记 1）/ mobile **57** |
| `shared/` 层 `crate::desktop::` 真实引用 | ✅ **0**（2 处均为约束说明的文档注释） |
| release APK | ✅ 211 MB，双 ABI，已签名（与旧应用同密钥），`zipalign -P 16` 通过 |


---

## 第五轮：窄屏实测（390px）与功能可达性

用浏览器在 **390×844** 视口逐页核对（首页 / 订阅 / 代理 / 连接 / 日志 / 设置）。

### 实测结论：窄屏基础设施本就完备

| 页面 | 窄屏表现 | 依据 |
| --- | --- | --- |
| 连接 | 宽表横向滚动 | `.connection-table-wrap { overflow-x: auto }` + `min-width: 1200px` |
| 日志 | 宽表横向滚动 | `.log-table-wrap { overflow-x: auto }` + `min-width: 860px` |
| 代理 | 分栏变纵排 | `@media (max-width: 960px) { .split-view { flex-direction: column } }` |
| 页面骨架 | 两级断点 | `@media (max-width: 768px / 600px)` |
| 底部导航 | 触控目标 56px | 满足 44px 最小触控尺寸 |

因此 B3 计划的「宽表转卡片」**不做**：收益只是观感（横向滚动已能让内容可达），
而成本是**在无真机的情况下盲改视觉**（浏览器只能连到桌面后端，
返回桌面端能力，无法真实复现移动端布局）。风险大于收益。

### 发现并修复：功能可达性

移动端底部 Tab 只有 6 个高频页面，「出站」与「规则」**没有任何入口**
→ 这两个页面在移动端**功能不可达**。

修法：从代理页工具栏进入（它们本就是「代理」的子概念），桌面端侧栏保持原样。
新增守护测试锁住这两个入口。

### 发现并修复：能力探测的语义

`usePlatformCapabilities` 里 `loaded` 在探测**失败**时也会置 true，
于是「探测成功才渲染导航」的条件形同虚设（M8 的修复实际没生效）。

拆成两个状态：
- `loaded`：探测**结束**（用于「别再重复请求」）
- `probed`：探测**成功**（能力开关是后端给的真实值，不是兜底值）

导航改回按 `isMobile` 切，不依赖探测是否成功 —— 探测失败实际只发生在
「浏览器直连调试但桌面应用没启动」这类场景，那时保持导航可用比切换到
错误的导航更重要；反过来若加 `probed &&`，桌面端探测失败时会连侧栏都没有，
用户无法在页面间导航 —— 那是更严重的功能不可达。

能力类 UI（系统代理卡片、TUN 卡片、更新板块）仍按 `supports_*` 显隐，
探测失败时全为 false → 隐藏，符合「不知道就不显示」。

### 门禁（本轮后）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **431 passed** |
| `cargo test -p singbox-core` | ✅ **184 passed** |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed** |
| `cargo ndk -t arm64-v8a check` | ✅ |
| `pnpm lint` / `type-check` / `format` | ✅ |
| `pnpm test` | ✅ **254 passed** / 22 files |
| `pnpm test:scripts` | ✅ **42 passed** |
| `pnpm test:i18n` | ✅ 573 keys |
| `src/types/generated` | ✅ 内容零变化 |
| 工作区 | ✅ clean |

---

## 第六轮：并发复评（两条窄口径）与 4 个 Critical 修复

上一轮的长跑复评中途失联，改为拆成两条互斥范围并行：
前端/脚本一条、Rust/Kotlin 一条。两条都返回了实质结论。

### 前端/脚本复评

| 级别 | 问题 | 处理 |
| --- | --- | --- |
| **Critical** | `MainLayout.onMounted` 先调 `loadWindowChrome()` 再「发起」能力探测，而子组件 onMounted 早于 `App.onMounted` 的 bootstrap → 判断时能力还没到，移动端每次启动都会调桌面专属的 `get_window_control_mode`，失败后模式被粘成 `custom`，顶栏出现点不动的窗口按钮 | ✅ `useWindowChrome.load()` 内部先 `await` 探测；`MainLayout.onMounted` 也改成顺序 await |
| Important | 启动链读 `supportsTray` 时探测尚未完成（竞态）；探测失败时桌面端会丢托盘/内核/更新入口 | ✅ `initialize()` 开头 `await` 探测；兜底改为「按桌面端处理」（桌面是主平台，探测失败只可能是 IPC 异常） |
| Important | 守护脚本写错文件名（`LogsView.vue`）且 `existsSync` 静默跳过 → 整个日志页从没被扫过；正则要求方法名前有 `.` → 解构后的 `checkAdmin()` 看不见 | ✅ 路径不存在直接抛错；扫描范围改为 `views/` + `components/` 目录递归；正则同时覆盖 `obj.method()` 与裸调用 |
| Important | 白名单只比对调用点集合，无法发现「守卫被删、白名单还在」 | ✅ 每条白名单增加机器可判定的 `guard{file,text}`，并新增「守卫仍然存在」测试 |
| Minor | 扫描器遇到未闭合的串/注释会静默吞掉后续代码 | ✅ 三种情况改为直接抛错，并补 4 条自检用例 |

### Rust/Kotlin 复评

| 级别 | 问题 | 处理 |
| --- | --- | --- |
| **Critical** | **安卓端 VPN 不接管任何流量**：配置里没有 `tun` inbound（默认关闭 + 移动端 UI 隐藏开关）→ libbox 不回调 `openTun` → `VpnService` 从不 `establish()` | ✅ `PlatformProfile::requires_tun()` + `ConfigIntent::with_platform()` 强制 TUN；`ensure_tun_inbound` 覆盖外来订阅配置；`normalize_mobile_config` 覆盖启动清洗与 `.bak` 恢复；4 条测试守护 |
| **Critical** | `reload` 在 Android 主线程上 `future.get(30s)` → ANR；超时不取消任务 → 前端报失败但内核随后真的重载 | ✅ 改为回调式（`whenComplete` + 回主线程 resolve），超时只由 Rust 侧负责；`start` 单独给 10 分钟（等 VPN 授权），`reload` 90 秒 |
| **Critical** | `startTunnel` 的守卫在 `startForeground()` 之前 → 重复点击连接时漏掉 FGS 调用，Android 12+ 直接杀进程 | ✅ `startForeground()` 提到所有守卫之前 |
| **Critical** | 「连接中 → 立刻断开」：迟到的启动在断开之后才建 TUN，`stopTunnel` 当时看到的是空句柄 → TUN fd 泄漏 / 无人读取的隧道 | ✅ 代次不匹配且状态为 IDLE 时回滚（关 TUN + 停内核）；`openTunForCore` 在 IDLE 时拒绝建立；`onDestroy` 兜底关闭 |
| Important | 排在 stop 之后的 reload 会把内核重新拉起，撤销用户的「断开」 | ✅ `reload()` 在内核已停时直接返回失败 |
| Important | 服务实例被系统重建后复用旧 CommandServer → `openTun` 打到已销毁的旧 Service | ✅ 记录 `boundPlatform`，身份不同则重建；启动守卫容忍「内核属于旧实例」 |
| Important | 内核崩溃后没有自愈路径，用户必须手动断开再连 | ✅ 复用失败时彻底释放并**重建一次**再试；`reload` 失败时回写 `coreRunning=false`，让 `info` 报「内核未运行」，下一次管理动作就会走 start 并触发重建 |
| Important | `START_STICKY` + null intent 重启 → 空壳服务，状态停在「已连接」 | ✅ 改 `START_NOT_STICKY`；null intent 直接 `stopSelf()` |
| Important | 首次 VPN 授权弹窗可能超过 35s → 前端报超时，用户授权后却真的连上了 | ✅ `start` 使用独立的长超时（10 分钟） |
| Minor | 用户从系统设置撤销 VPN 后状态不更新 | ✅ 补 `onRevoke()` |
| Minor | `read_legacy_settings` 用同步无超时调用，会永久占住 tokio worker | ✅ 改异步 + 超时 |

### 复评确认无问题的部分

- **跨语言字段契约**：Rust `StartArgs{config_path}` / `ReloadArgs{config_json}` /
  `VpnInfo{state,last_error,files_dir,command_socket,kernel_running}` /
  `LegacySettings` 与 Kotlin 字段逐字一致；把字段改名后守护测试确实会红。
- **桌面端零变化**：4 份黄金样本逐字节未变；`PlatformProfile::desktop()` 输出与
  引入平台抽象前逐字段相同；`shared/` 下没有真实的 `crate::desktop::` 引用。
- **cfg 分派**：桌面命令与移动命令各自 `#[cfg]` 注册，无缺口、无重复。
- **扫描器**：对合法 Rust（原始字符串、字节串、生命周期、嵌套块注释、注释里
  不成对引号、字符串里的 `//`）均不吞代码。

### 门禁（本轮后）

| 项 | 结果 |
| --- | --- |
| `cargo fmt` / `clippy -D warnings` | ✅ |
| `cargo test --workspace` | ✅ **435 passed** |
| `cargo test -p singbox-core` | ✅ **188 passed**（含 4 组黄金样本 + 4 条 TUN 守护） |
| `cargo test -p singbox-api --features grpc-native` | ✅ **42 passed** |
| `cargo ndk -t arm64-v8a check` | ✅ 0 错误 0 警告 |
| Kotlin `:app:compileUniversalDebugKotlin` | ✅ BUILD SUCCESSFUL |
| `pnpm lint` / `type-check` / `format:check` | ✅ |
| `pnpm test` | ✅ **255 passed** / 22 files |
| `pnpm test:scripts` | ✅ **44 passed**（新增 2 条） |
| `pnpm test:i18n` | ✅ |
| `src/types/generated` | ✅ 内容零变化 |

### 仍需真机确认（本机无设备，如实记录）

1. `command.sock` 的实际文件名。Rust 侧按 `filesDir/command.sock` 连接，
   libbox 侧由 `basePath=filesDir` + `commandServerListenPort=0` 生成。
   仓库文档一致这么写，但无法从 AAR 侧核对。装到设备后 `ls filesDir` 确认一次。
2. 真实代理链路：导入订阅 → 连接 → 访问站点，确认流量确实经过 TUN。
3. 首次 VPN 授权弹窗 + 长时间等待的交互（本轮只改了超时策略，未能在设备上验证）。

### 产物复验（第六轮修复后重建）

| 项 | 结果 |
| --- | --- |
| 构建 | `pnpm tauri android build --target aarch64 x86_64` ✅ |
| APK | `app-universal-release.apk`（211 MB） |
| AAB | `app-universal-release.aab`（74 MB） |
| 包名 | `cn.moncn.sing_box_windows`（可覆盖升级旧应用） |
| 签名 | `CN=SingBox Windows Android, OU=Mobile, O=Moncn`，SHA-256 `c5ff7448…847d4`（与旧键盘一致） |
| native 库 | `lib/{arm64-v8a,x86_64}/{libapp_lib.so,libbox.so}` |
| 16 KB 页对齐 | `zipalign -c -P 16` → Verification successful，四个 `.so` 均 OK |

---

## 第七轮：模拟器真机验证（Android 17 / x86_64）

本机没有物理设备，但有 Android SDK 的 AVD（`Medium_Phone_API_37.0`，
Android 17 / x86_64）。用无头模拟器 + `adb` 走完了「安装 → 启动 → 授权 →
连接 → 停止」全链路。**这一轮发现的 3 个 Critical 全部是只在设备上才会暴露的**，
CI 的桌面测试与安卓 target 编译都覆盖不到。

### 发现并修复

| 级别 | 现象 | 根因 | 修复 |
| --- | --- | --- | --- |
| **Critical** | 安装后一打开就闪退 | `register_android_plugin(全限定类名, 类名)` → Tauri 拼成 `.../vpn/VpnPlugin/VpnPlugin` → `ClassNotFoundException` | 第一个参数改传**包名**；新增「拼接路径必须对应真实 Kotlin 源码 + 调用点必须传 PLUGIN_PACKAGE」守护 |
| **Critical** | 配置写不进磁盘，内核起不来 | `app_data_dir()` 在 Android 上是 `<dataDir>`（`/data/user/0/<包名>`），代码取了 `parent()` = `/data/user/0`（不可写） | 改用 `<dataDir>/files` |
| **Critical** | 新装后旧应用数据迁移会漏 | `files/` 由系统惰性创建，首次启动时不存在 → `is_dir()` 为 false → 回落到 `<dataDir>`，旧数据在 `files/` 根下看不见 | 主动 `create_dir_all`，建不出来才退回 |
| Minor | 插件零日志，排查时无法区分「回调没触发 / 服务没起 / 服务退了」 | — | 补 `Log.i`：start / 授权结果 / launchService / onCreate / onStartCommand / 守卫命中 / openTun |

### 验证证据（修复后）

```
移动端工作目录已注入: /data/user/0/cn.moncn.sing_box_windows/files
VpnPlugin: start: config_path=.../files/sing-box/config.json
VpnPlugin: start: VPN 权限未授予，弹出系统授权对话框
VpnPlugin: onVpnPermissionResult: resultCode=-1        # RESULT_OK
VpnPlugin: launchService: 拉起 AppVpnService
AppVpnService: onCreate
AppVpnService: onStartCommand: action=...ACTION_START, startId=1
AppVpnService: openTunForCore: mtu=1500, state=CONNECTING
[STATUS_V2_BUILD] gRPC GetVersion OK -> 1.14.4
```

设备侧状态：

| 检查项 | 结果 |
| --- | --- |
| 进程 / Activity | 存活，`MainActivity` 前台，无 FATAL |
| 界面 | 底部 6 项 Tab、无侧栏、**不是 `/blank`** |
| VPN 网络 | `VpnNetworkProvider` 的 `tun0`，`172.19.0.1/30`，DNS `172.19.0.2` |
| 前台服务 | `isForeground=true`，`foregroundId=2001` |
| 内核 gRPC | `GetVersion OK -> 1.14.4`（原生 gRPC over `command.sock`） |
| 流量 | `/proc/net/dev` 的 `tun0` 计数在 ping 后从 RX 4724 → 5204 增长 |
| 停止 | `AppVpnService` 记录归零、`tun0` 消失、状态回到「已停止」 |
| 覆盖升级 | release 签名 SHA-256 `c5ff7448…847d4`，与旧应用一致 |

### 仍然无法验证

- **模拟器到公网的 ICMP 不通**（停掉 VPN 后 `ping 8.8.8.8` 同样 100% 丢包，
  属于 AVD 网络环境限制），因此「能打开网页」这类端到端代理效果
  只能确认到「流量进入 tun0」这一层。
- **订阅导入 → 选节点 → 代理生效**：需要真实订阅与公网，模拟器环境不具备。
- **长时间稳定性 / 系统回收后重连**：需要长时间跑机。

### 顺带观察（未改）

- 首次启动时 `auto_manage` 会直接拉起 VPN 并弹授权框，与桌面端
  「启动即管理内核」的语义一致，但对移动端用户而言偏主动。
  是否改成「记住上次连接状态」属于产品决策，未擅自调整。
- 前台服务类型用的是 `dataSync`（沿用旧应用）。Android 14+ 对
  `dataSync` 有每日时长限制，VPN 更合适的类型是 `systemExempted`/`specialUse`，
  但后者需要在清单里补 `PROPERTY_SPECIAL_USE_FGS_SUBTYPE` 并说明用途，
  属于发布前需要产品确认的事项。

### 最终产物（第七轮修复后重建，通用包）

| 项 | 结果 |
| --- | --- |
| APK | `app-universal-release.apk`，211 MB |
| AAB | `app-universal-release.aab`，74 MB |
| 包名 | `cn.moncn.sing_box_windows` |
| 签名 | SHA-256 `c5ff7448…847d4`（与旧应用一致，可覆盖升级） |
| native 库 | 4 个（arm64-v8a / x86_64 × libapp_lib / libbox） |
| 16 KB 页对齐 | `zipalign -c -P 16` → Verification successful |
| 模拟器安装 | `install -r` 成功，启动无 FATAL，`gRPC GetVersion OK -> 1.14.4` |

---

## 第八轮：移动端界面深度适配（实机反馈驱动）

用户装上真机后指出三类问题：图标仍是 Tauri 默认、顶栏压进状态栏、
底部导航缺一小块。逐项定位后发现根因都是**桌面语义直接搬到移动端**。

### 一、安全区（状态栏 / 手势导航）

| 现象 | 根因 | 修复 |
| --- | --- | --- |
| 顶栏内容被状态栏压住 | `index.html` 的 viewport 缺 `viewport-fit=cover` → `env(safe-area-inset-*)` 恒为 0 | 补上该属性 |
| 底部 Tab 文字只剩一半 | 全局 `box-sizing: border-box`，`height: 56px` + `padding-bottom: env(...)` 让 padding 吃掉内容区 | 高度改为 `calc(56px + env(safe-area-inset-bottom))` |
| 内容区底部被裁 | `100vh` 在移动端包含工具栏 | `#app` / `.app-layout` 改用 `100dvh`（保留 vh 兜底） |
| 横屏刘海遮挡 | 只处理了上下 | 顶栏与 Tab 同时补 `safe-area-inset-left/right` |

### 二、图标

`gen/android` 的 mipmap 是 `tauri android init` 生成的 **Tauri 默认图标**
（黄蓝双环）。现由 `pnpm tauri icon src/assets/icon.png` 生成后固化到
`src-tauri/mobile/android-res/`，`setup-android-project.mjs` 每次注入，
并删除 Tauri 遗留的两份默认矢量图（adaptive icon 与 legacy 图标混用时，
部分 ROM 会优先解析残留的矢量图）。模拟器实测启动器图标已为树形。

### 三、桌面交互方式 → 触屏

| 位置 | 桌面做法 | 移动端问题 | 修复 |
| --- | --- | --- | --- |
| 订阅卡片「更多」 | `trigger="hover"` | 触屏无 hover，菜单点不开（编辑/删除/设为活跃全在里面） | 移动端改 `click` |
| 连接页 | 9 列宽表，`min-width: 1200px` | 要横滚才能读完一行 | 卡片列表：目标 + 速率 + 链路 |
| 日志页 | 4 列宽表，`min-width: 860px` | 同上 | 卡片列表：级别 + 时间 + 内容（最多 4 行） |
| 设置页 | 左标签 + 右控件横排 | 标题被压成三四行 | 纵向堆叠；Tab 恢复文字（此前只剩图标） |
| 页面标题区 | 标题 + 副标题 + 操作按钮 | 副标题 + 换行按钮吃掉半屏 | 隐藏副标题；操作按钮保持一行可横滑 |
| 筛选工具栏 | `flex-wrap: wrap` | 堆成 3~4 行 | 保持一行横向滚动 |
| 代理页节点工具栏 | 一行塞搜索 + 排序 + 收藏 + 显示 | 后两个控件被挤出屏幕 | 搜索独占一行，其余第二行 |
| 出站页 | `1fr / 140px / 100px` | 名称列只剩 ~110px | 收窄固定列 |
| 规则表 | `n-data-table` 无 `scroll-x` | 列被压缩 | 补 `scroll-x` |
| 顶栏名称 | `Sing-Box Windows` | 手机上「Windows」无意义且占宽 | 移动端 `Sing-Box` |
| 底部 Tab | 完整词 | 英文 `Subscription` / `Connections` 被截成省略号 | 各语言新增短标签 |

### 四、验证

- 模拟器（Android 17 / x86_64）逐页截图核对：
  首页、订阅、代理、连接、日志、设置全部正常；
  状态栏与手势条不再遮挡；启动器图标为树形。
- 前端门禁：`pnpm lint` / `type-check` / `format:check` 通过，
  `pnpm test` 256 项，`pnpm test:scripts` 45 项，i18n 774 → 引用 580 key 对齐。
- 桌面端不受影响：改动全部落在 `max-width: 720/768/960px` 媒体查询内，
  或用 `isMobile` 分支渲染。

### 五、遗留

- 移动端筛选器目前是「一行横滑」，进一步收敛为可折叠抽屉需要改
  ToolbarBar 的交互契约（会影响代理页的操作按钮区），留待下一轮。
- 深色模式下状态栏图标颜色仍由系统决定；若要跟随应用主题，
  需要 Kotlin 侧按主题同步 `WindowInsetsController` 外观。

---

## 第九轮：托盘死锁、图标安全区、安卓应用内更新与发布流水线

### 一、桌面端托盘：点击无反应（Critical）

现象：轻量模式关闭主窗口后，托盘只剩图标，左键不恢复窗口、右键无菜单。

根因：重建主窗口走 `std::thread::spawn(...).join()`，而
`WebviewWindowBuilder::build()` 只能在事件循环线程执行 —— 新线程等主线程、
主线程等 join，双向死锁。主线程被卡住后不再处理 `Shell_NotifyIcon` 消息，
托盘整体失效（实测进程 `Responding=False`，但 tokio 后台日志仍在写，
只看日志会误判）。

修复：`run()` 记录主线程 id，`show_main_window` 按线程分派 ——
主线程直接建窗，其他线程用 `run_on_main_thread` 调度整段流程。

验证：关闭主窗口后向 `tray_icon_app` 发送 `WM_USER+2/WM_LBUTTONUP`，
主窗口重建为 `Tauri Window | sing-box-windows | 1024x700`，进程恢复响应。

### 二、移动端图标被裁

`tauri icon` 生成的 adaptive 前景占满 108dp 画布，系统只保留中心 61%
安全区，树的上下被切。CLI 的 `android_fg_scale` 本版本不生效，
改为 `scripts/gen-android-icons.py` 自行重采样（前景 58%、legacy 70%）。
模拟器实测树完整居中。

### 三、安卓应用内更新

- `update_service` 从 `desktop/` 下沉到 `shared/`，两端共用检查逻辑；
- `PackageKind` 增加 `Apk`，按 `.apk` + `arm64` 选包；
- 下载复用 `download_with_fallback`：先 `gh-proxy` 加速、失败回退直连；
- 安装：Rust 下载到 `<filesDir>/update.apk` → 移动端门面 →
  Kotlin `FileProvider` → 系统安装器（不能静默自装）；
- Manifest 增加 `REQUEST_INSTALL_PACKAGES` 与 `queries`；
  `file_paths.xml` 增加 `<files-path>`；
- 能力开关：`supports_in_app_update` 增加 android，
  `supports_update_check` 两端都为 true。

守护：`InstallApkArgs` 的 Rust↔Kotlin 字段名比对；命令基线移动端 +2。

### 四、发布流水线

`release.yml` 新增 `build-android`（Ubuntu + JDK 21 + NDK 27）：
init 工程 → 注入 Kotlin/Manifest/图标 → 准备 libbox.aar →
从 secrets 还原签名 → 构建 arm64 APK → 命名
`sing-box-windows_<版本>_arm64.apk` → 随预发布上传。

签名 secrets 与「必须沿用旧密钥」写入 `docs/release-playbook.md`。

### 门禁

| 项 | 结果 |
| --- | --- |
| `cargo test --workspace` | ✅ **436 passed** |
| `cargo clippy -D warnings` | ✅ |
| `cargo ndk -t arm64-v8a check` | ✅ |
| `pnpm test` | ✅ **256** |
| `pnpm test:scripts` | ✅ **45** |
| 命令集 | desktop **89** / mobile **59** |
| `src/types/generated` | ✅ 内容零变化 |

## 第十轮：CI 安卓构建打通（2026-12-14）

预发布 `v2.6.0` 的 `build-android` job 连续失败 8 次，逐层定位并修复：

| # | 现象 | 根因 | 修复 |
| --- | --- | --- | --- |
| 1 | `Failed to find package 'tools'` | 新版 cmdline-tools 已无该包 | `packages: 'platform-tools'` |
| 2 | 退出码 74 | runner 默认选出 NDK 30，上游不认 | 固定 NDK 28.0.13004108 |
| 3 | `无法从 GitHub API 获取最新 tag` | 共享 IP 匿名限额 403 | 固定 `--version v1.14.4`，不在 CI 查 API |
| 4 | 32 位 c-shared 链接失败 | NDK 27/Go 1.26 组合 | Go 1.27.0 + 只构建 `android/arm64` |
| 5 | 主 AAR 已生成但退出 74 | 上游无条件再建 legacy AAR 失败 | 主 AAR 可解析即继续 |
| 6 | `align` 为空 | `awk` 提前 exit 使管道非 0，`set -e` 退出 | `|| true` 保留输出 |
| 7 | `tmp: unbound variable` | `trap ... RETURN` 在 local 出作用域后执行 | 函数末尾显式 `rm -rf` |

最终 `Build (android-arm64)` 成功，预发布含
`sing-box-windows_2.6.0_arm64.apk`（约 105 MB）与全部桌面产物。
