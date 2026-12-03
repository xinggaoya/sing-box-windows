# 跨平台窗口外观（macOS 原生标题栏）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent-driven-development (recommended) or executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 让 macOS 使用系统原生 Overlay 标题栏（内容延伸到标题栏 + 原生红绿灯 + 原生圆角/阴影/缩放动画），Windows 与 Linux 保持现状不动。

**Architecture:** 后端新增 `app/system/window_chrome.rs`，把「平台 → 窗口控制模式」「平台 → 需要执行的原生化步骤」抽成**纯函数**（可在任意主机上单测），执行层用 `#[cfg(target_os = "macos")]` 隔离；后端通过一条 Tauri 命令把模式告诉前端，前端据此决定「渲染自绘窗口按钮」还是「给原生红绿灯留白」。

**Tech Stack:** Tauri 2.11.5（Rust）+ Vue 3.5 + TypeScript + Vitest + Cargo test。

**Spec:** [`docs/window-chrome-design.md`](./window-chrome-design.md)（方案与实测数据来源；本计划只讲怎么做）

---

## Global Constraints

- **只改 macOS**：Windows / Linux 的窗口行为与外观必须**逐像素不变**（已实测二者本就是「系统原生 frame + 内容延伸到标题栏」，见 spec §1.3）。
- **不新增依赖**：后端不加 crate，前端不加 npm 包。
- **macOS 专有代码必须 `#[cfg(target_os = "macos")]` 隔离**，保证 Windows / Ubuntu CI 编译通过。
- **Rust 命令签名**：`Result<T, String>`；本计划新增命令返回 `String`（不做 ts-rs 结构体导出，避免生成物改动）。
- **TS 禁令**：禁止 `as any` / `@ts-ignore` / `@ts-nocheck`；禁止在组件里写 `locale.startsWith('zh') ? … : …`。
- **格式化**：前端 2 空格 / `singleQuote` / 无分号 / `printWidth 100`；Rust 走 `cargo fmt`。
- **i18n**：本次不新增任何文案与语言键（窗口按钮是纯图标），`pnpm test:i18n` 应保持通过。
- **门禁（提交前全绿）**：`pnpm lint`、`pnpm type-check`、`pnpm format:check`、`pnpm test:i18n`、`pnpm test`、`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。
- **文档门禁**：改完必须同步 `docs/CHANGELOG.md` 的 `[未发布]` 段与分层 `AGENTS.md`（见 Task 4）。
- **工作区已有未提交 WIP**：`src-tauri/src/lib.rs`、`src/components/layout/MainLayout.vue`、`src/App.vue`、`src/boot/useAppBootstrap.ts` 等文件在本计划开始前就存在未提交改动（非本计划引入）。提交时**只暂存本计划产生的改动**（`git add -p` 逐块选），或先与用户确认把 WIP 单独提交；**不得**用 `git add <file>` 把无关 WIP 扫进本计划的提交。

---

## Review Focus

以下五类输入/失败模式规格只隐含、任务里的测试没有直接覆盖，是最可能咬人的地方；每条都已落到对应任务的测试里：

1. **平台信息拿不到时（后端命令失败 / 浏览器调试桥页面 / 未知 OS）** → 必须回退到「自绘窗口按钮」，否则用户既没有原生红绿灯、也没有关闭按钮，窗口无法关闭。→ Task 1 / Task 3
2. **macOS 两步顺序颠倒**（先 `set_title_bar_style` 再 `set_decorations`）→ tao 的 `set_decorations` 会把 style mask 重置成 `Titled` 系并丢掉 `FullSizeContentView`，窗口会退化成普通标题栏（内容被压到标题栏下方）。→ Task 2 的顺序断言
3. **macOS 切换中途失败** → 必须回滚成 frameless，否则红绿灯与自绘按钮同时出现。该路径位于 `#[cfg(target_os = "macos")]` 内，**无法在 Windows/Ubuntu CI 单测**，由 Task 2 的代码审查（回滚分支必须存在且 `tracing::warn!` 记录原因）+ Task 4 Step 7 的 macOS 真机验收共同兜底。
4. **macOS 全屏时红绿灯消失** → 左侧 56px 留白会变成空白缺口。前端拿不到「原生绿按钮进入的全屏」状态（`WindowStore.windowState.isFullscreen` 只跟自己的 toggle 走），因此本次**不实现**全屏联动，按 spec §5 记为遗留项：Task 4 Step 7.6 在 macOS 真机上核对，若突兀则记入遗留清单，不阻塞发布。
5. **Windows 回归** → 任何误改 Windows 分支都可能破坏已实测的原生圆角与 DWM 阴影。→ Task 2 的「Windows/Linux 步骤为空」断言 + Task 4 Step 6 的 Windows 真机目视核对

---

## Task 1: 后端 —— 窗口控制模式（纯函数 + 状态 + 命令）

**Files:**
- Create: `src-tauri/src/app/system/window_chrome.rs`
- Create: `src-tauri/src/app/system/window_chrome.tests.rs`
- Modify: `src-tauri/src/app/system/mod.rs`（新增 `pub mod window_chrome;`）
- Modify: `src-tauri/src/lib.rs`（`invoke_handler` 注册命令）

**Interfaces:**
- Consumes: 无（首个任务）。
- Produces:
  ```rust
  // src-tauri/src/app/system/window_chrome.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum WindowControlMode { Native, Custom }

  /// 平台 → 窗口控制模式（纯函数，任意主机可测）
  pub fn window_control_mode(target_os: &str) -> WindowControlMode;

  /// 模式 → 前端协议字符串（纯函数，便于断言）
  pub fn window_control_mode_label(mode: WindowControlMode) -> &'static str; // "native" | "custom"

  /// 供 Tauri command 读取的全局状态
  #[derive(Debug, Clone, Copy)]
  pub struct WindowChromeState { pub mode: WindowControlMode }

  /// Tauri 命令：返回 "native" | "custom"
  #[tauri::command]
  pub fn get_window_control_mode(state: tauri::State<'_, WindowChromeState>) -> String;
  ```

- [ ] **Step 1: 写失败测试**

  `src-tauri/src/app/system/window_chrome.tests.rs`：
  ```rust
  use super::*;

  #[test]
  fn macos_uses_native_window_controls() {
      assert_eq!(window_control_mode("macos"), WindowControlMode::Native);
  }

  #[test]
  fn non_macos_uses_custom_window_controls() {
      for os in ["windows", "linux", "unknown", ""] {
          assert_eq!(window_control_mode(os), WindowControlMode::Custom, "os={os}");
      }
  }

  #[test]
  fn mode_label_is_stable_protocol() {
      assert_eq!(window_control_mode_label(WindowControlMode::Native), "native");
      assert_eq!(window_control_mode_label(WindowControlMode::Custom), "custom");
  }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cd src-tauri && cargo test window_chrome`
  Expected: 编译失败（`use super::*` 找不到 `window_control_mode` / `WindowControlMode`）。

- [ ] **Step 3: 实现纯函数与命令**

  `src-tauri/src/app/system/window_chrome.rs` 顶部写模块级文档注释，说明「macOS 走原生 Overlay，Windows/Linux 维持现状（实测已是系统原生 frame）」。

  实现要点：
  - `window_control_mode(target_os)`：`target_os == "macos"` → `Native`，其余（含未知/空串）→ `Custom`。
  - `window_control_mode_label(mode)`：`Native` → `"native"`，`Custom` → `"custom"`。
  - `WindowChromeState { pub mode: WindowControlMode }`。
  - `get_window_control_mode(state)` → `window_control_mode_label(state.mode).to_string()`。
  - 文件末尾按项目惯例接线测试模块：
    ```rust
    #[cfg(test)]
    #[path = "window_chrome.tests.rs"]
    mod tests;
    ```
    （与 `src-tauri/src/app/system/update_service.rs:33-36` 同款写法）

  `src-tauri/src/app/system/mod.rs` 增加 `pub mod window_chrome;`（放在 `pub mod system_service;` 附近，保持字母序邻近即可）。

  `src-tauri/src/lib.rs` 的 `invoke_handler!` 列表里，在系统服务段附近加一行：
  `crate::app::system::window_chrome::get_window_control_mode,`

- [ ] **Step 4: 运行测试确认通过**

  Run: `cd src-tauri && cargo test window_chrome`
  Expected: 3 个测试全部 PASS。

- [ ] **Step 5: 提交**

  ```bash
  git add src-tauri/src/app/system/window_chrome.rs src-tauri/src/app/system/window_chrome.tests.rs src-tauri/src/app/system/mod.rs src-tauri/src/lib.rs
  git commit -m "feat(window): 新增窗口控制模式命令（macOS 原生 / 其余自绘）"
  ```

---

## Task 2: 后端 —— macOS 原生标题栏切换

**Files:**
- Modify: `src-tauri/src/app/system/window_chrome.rs`
- Modify: `src-tauri/src/app/system/window_chrome.tests.rs`
- Modify: `src-tauri/src/lib.rs`（`setup()` 中调用 + `app.manage(WindowChromeState)`）

**Interfaces:**
- Consumes: Task 1 的 `WindowControlMode`、`WindowChromeState`。
- Produces:
  ```rust
  /// 原生化步骤（顺序敏感，纯函数可测）
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ChromeStep {
      EnableNativeDecorations,
      ApplyOverlayTitleBar,
      HideWindowTitle,
  }

  /// 平台 → 需要执行的步骤（macOS 三步且顺序固定；其余为空）
  pub fn chrome_steps(target_os: &str) -> Vec<ChromeStep>;

  /// 执行当前平台的原生化；返回实际达成的控制模式
  pub fn apply_platform_window_chrome(window: &tauri::WebviewWindow) -> Result<WindowControlMode, String>;
  ```

- [ ] **Step 1: 写失败测试**

  追加到 `src-tauri/src/app/system/window_chrome.tests.rs`：
  ```rust
  #[test]
  fn macos_steps_keep_required_order() {
      assert_eq!(
          chrome_steps("macos"),
          vec![
              ChromeStep::EnableNativeDecorations,
              ChromeStep::ApplyOverlayTitleBar,
              ChromeStep::HideWindowTitle,
          ]
      );
  }

  #[test]
  fn windows_and_linux_keep_current_behavior() {
      assert!(chrome_steps("windows").is_empty());
      assert!(chrome_steps("linux").is_empty());
  }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cd src-tauri && cargo test window_chrome`
  Expected: 编译失败（`chrome_steps` / `ChromeStep` 未定义）。

- [ ] **Step 3: 实现步骤规划与执行层**

  `chrome_steps(target_os)`：`"macos"` → 上述三步（**顺序不可变**）；其余 → `Vec::new()`。

  `apply_platform_window_chrome(window)`：
  ```rust
  pub fn apply_platform_window_chrome(window: &tauri::WebviewWindow) -> Result<WindowControlMode, String> {
      #[cfg(target_os = "macos")]
      {
          // 顺序敏感：set_decorations 会重置 style mask（丢掉 FullSizeContentView），
          // 因此必须先开装饰、再设 Overlay、最后隐藏标题文字。
          if let Err(e) = window.set_decorations(true) {
              return Err(format!("启用原生标题栏失败: {e}"));
          }
          if let Err(e) = window.set_title_bar_style(tauri::TitleBarStyle::Overlay) {
              // 回滚，避免「红绿灯 + 自绘按钮」重复出现
              let _ = window.set_decorations(false);
              return Err(format!("设置 Overlay 标题栏失败: {e}"));
          }
          // 运行时没有 hidden_title API，用空标题等价替代（只隐藏标题文字，红绿灯保留）
          if let Err(e) = window.set_title("") {
              tracing::warn!("隐藏窗口标题失败（不影响红绿灯）: {e}");
          }
          return Ok(WindowControlMode::Native);
      }
      #[cfg(not(target_os = "macos"))]
      {
          let _ = window;
          Ok(WindowControlMode::Custom)
      }
  }
  ```
  注解要求：`ChromeStep` 的 `PartialEq` 派生用于顺序断言；`apply_platform_window_chrome` 在非 macOS 上必须是 no-op（Windows/Linux 路径零行为变化）。

- [ ] **Step 4: 运行测试确认通过**

  Run: `cd src-tauri && cargo test window_chrome`
  Expected: 5 个测试全部 PASS（Windows 主机上 macOS 分支不编译，但纯函数分支照常跑）。

- [ ] **Step 5: 在 `setup()` 中接线**

  `src-tauri/src/lib.rs` 的 `setup(|app| { … })` 中，**放在 `tauri_plugin_web_dev_bridge::start(app)?;` 之后、托盘初始化之前**（尽早完成，避免首帧出现无边框窗口再变有边框的闪烁）：

  ```rust
  // 窗口外观按平台原生化：macOS 切 Overlay 标题栏（红绿灯 + 原生圆角/阴影），
  // Windows / Linux 维持现状（实测已是系统原生 frame + 内容延伸到标题栏）。
  let chrome_mode = match app.get_webview_window("main") {
      Some(window) => {
          match crate::app::system::window_chrome::apply_platform_window_chrome(&window) {
              Ok(mode) => mode,
              Err(e) => {
                  tracing::warn!("窗口原生化失败，回退为自绘窗口按钮: {e}");
                  crate::app::system::window_chrome::WindowControlMode::Custom
              }
          }
      }
      None => {
          tracing::warn!("未找到 main 窗口，跳过窗口原生化");
          crate::app::system::window_chrome::WindowControlMode::Custom
      }
  };
  app.manage(crate::app::system::window_chrome::WindowChromeState { mode: chrome_mode });
  ```

  注意：`app.manage` 必须在任何前端调用 `get_window_control_mode` 之前完成（`setup` 早于前端加载）。

- [ ] **Step 6: 编译与静态检查**

  Run: `cd src-tauri && cargo fmt --all && cargo clippy --all-targets -- -D warnings && cargo test`
  Expected: 无告警、全部测试通过。

- [ ] **Step 7: 提交**

  ```bash
  git add src-tauri/src/app/system/window_chrome.rs src-tauri/src/app/system/window_chrome.tests.rs src-tauri/src/lib.rs
  git commit -m "feat(window): macOS 切换原生 Overlay 标题栏（红绿灯 + 原生圆角阴影）"
  ```

---

## Task 3: 前端 —— 窗口控制模式接入与顶栏适配

**Files:**
- Create: `src/composables/useWindowChrome.ts`
- Create: `src/composables/useWindowChrome.test.ts`
- Create: `src/components/layout/app-header-window-controls.test.ts`
- Modify: `src/services/system-service.ts`（新增 `getWindowControlMode`）
- Modify: `src/components/layout/MainLayout.vue`（加载模式并透传给顶栏）
- Modify: `src/components/layout/AppHeader.vue`（按模式渲染窗口按钮 + 红绿灯留白）

**Interfaces:**
- Consumes: Task 1 的命令 `get_window_control_mode`（返回 `"native" | "custom"`）。
- Produces:
  ```ts
  // src/composables/useWindowChrome.ts
  export type WindowControlMode = 'native' | 'custom'
  /** macOS 原生红绿灯额外需要的左侧留白（px）：红绿灯占 13~67px，基础 padding 16px → 额外 56px */
  export const TRAFFIC_LIGHT_INSET = 56
  /** 模式 → 左侧额外留白；未知模式按 0 处理 */
  export function trafficLightInset(mode: WindowControlMode | null): number
  /** 是否渲染自绘窗口按钮；未知模式不渲染（避免 macOS 闪出与红绿灯重复的按钮） */
  export function shouldRenderCustomControls(mode: WindowControlMode | null): boolean
  export function useWindowChrome(): {
    mode: Ref<WindowControlMode | null>
    load: () => Promise<void>
  }
  ```
  ```ts
  // src/services/system-service.ts
  getWindowControlMode(): Promise<'native' | 'custom'>
  ```
  ```ts
  // AppHeader.vue 新增 prop
  controlMode: WindowControlMode | null
  ```

- [ ] **Step 1: 写失败测试（纯函数）**

  `src/composables/useWindowChrome.test.ts`：
  ```ts
  import { describe, expect, it } from 'vitest'
  import {
    TRAFFIC_LIGHT_INSET,
    shouldRenderCustomControls,
    trafficLightInset,
  } from '@/composables/useWindowChrome'

  describe('trafficLightInset', () => {
    it('原生红绿灯模式留出左侧空间', () => {
      expect(trafficLightInset('native')).toBe(TRAFFIC_LIGHT_INSET)
    })

    it('自绘与未知模式不留白', () => {
      expect(trafficLightInset('custom')).toBe(0)
      expect(trafficLightInset(null)).toBe(0)
    })
  })

  describe('shouldRenderCustomControls', () => {
    it('仅自绘模式渲染窗口按钮', () => {
      expect(shouldRenderCustomControls('custom')).toBe(true)
    })

    it('原生红绿灯与未知模式都不渲染（避免重复按钮）', () => {
      expect(shouldRenderCustomControls('native')).toBe(false)
      expect(shouldRenderCustomControls(null)).toBe(false)
    })
  })
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `pnpm test src/composables/useWindowChrome.test.ts`
  Expected: 失败（模块不存在）。

- [ ] **Step 3: 实现 composable 与服务方法**

  `src/composables/useWindowChrome.ts`：
  - 模块级 `const mode = ref<WindowControlMode | null>(null)`（全应用一次性，重复 `load()` 不重复请求）。
  - `load()`：`if (mode.value !== null) return;` → `await systemService.getWindowControlMode()`；成功且为 `'native'` → `'native'`，其余（`'custom'` / 抛错）→ `'custom'`（**失败必须回退到自绘按钮**，否则用户没有关闭入口）。
  - 导出 `useWindowChrome()` 返回 `{ mode, load }` 以及两个纯函数。

  `src/services/system-service.ts` 追加（沿用文件内既有 `invokeWithAppContext` 写法）：
  ```ts
  getWindowControlMode() {
    return invokeWithAppContext<'native' | 'custom'>('get_window_control_mode', undefined, {
      skipDataRestore: true,
    })
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `pnpm test src/composables/useWindowChrome.test.ts`
  Expected: 5 个断言全部 PASS。

- [ ] **Step 5: 写失败测试（组件行为）**

  `src/components/layout/app-header-window-controls.test.ts`（用 `@vue/test-utils` 的 `mount`，参考 `src/composables/useSortableGroupedList.test.ts:229` 的用法）：
  ```ts
  import { describe, expect, it } from 'vitest'
  import { mount } from '@vue/test-utils'
  import AppHeader from '@/components/layout/AppHeader.vue'

  const baseProps = {
    appName: 'sing-box',
    kernelStatusClass: 'running',
    appStatusLabel: '运行中',
    uploadSpeed: 0,
    downloadSpeed: 0,
    connectionCount: 0,
  }

  it('自绘模式渲染三个窗口按钮', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'custom' } })
    expect(wrapper.findAll('.window-controls button')).toHaveLength(3)
  })

  it('原生红绿灯模式不渲染窗口按钮', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'native' } })
    expect(wrapper.findAll('.window-controls button')).toHaveLength(0)
  })

  it('模式未知时不渲染窗口按钮（等后端确认后再显示）', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: null } })
    expect(wrapper.findAll('.window-controls button')).toHaveLength(0)
  })

  it('原生红绿灯模式给顶栏左侧留出空间', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'native' } })
    expect(wrapper.attributes('style')).toContain('--traffic-light-inset: 56px')
  })
  ```

- [ ] **Step 6: 运行测试确认失败**

  Run: `pnpm test src/components/layout/app-header-window-controls.test.ts`
  Expected: 失败（组件还没有 `controlMode` prop，`.window-controls` 恒为 3 个按钮）。

- [ ] **Step 7: 改造 `AppHeader.vue`**

  - `defineProps` 增加 `controlMode: WindowControlMode | null`。
  - 顶栏根元素绑定内联样式，把留白量交给 CSS 变量：
    ```html
    <header
      class="app-header"
      data-tauri-drag-region
      :style="{ '--traffic-light-inset': `${trafficLightInset(controlMode)}px` }"
    >
    ```
  - 窗口按钮块整体加条件：`v-if="shouldRenderCustomControls(controlMode)"`。
  - 样式里把左内边距改为 `padding-left: calc(var(--space-4) + var(--traffic-light-inset, 0px));`（右内边距保持 `var(--space-4)`）。
  - 从 `@/composables/useWindowChrome` 引入 `trafficLightInset` / `shouldRenderCustomControls` 与 `WindowControlMode` 类型。
  - 现有 `.window-controls` 的 `-webkit-app-region: no-drag` 保持不变（自绘按钮仍不可拖拽）。
  - 顶栏根元素的 `data-tauri-drag-region` **必须保留**（Overlay 下 webview 覆盖标题栏区，拖拽靠它）。
  - 已知遗留：macOS 全屏时红绿灯消失而 56px 留白仍在（见 Review Focus 第 4 条），本次不处理。

- [ ] **Step 8: 在 `MainLayout.vue` 中加载并透传**

  - `import { useWindowChrome } from '@/composables/useWindowChrome'`
  - `const { mode: windowControlMode, load: loadWindowChrome } = useWindowChrome()`
  - `onMounted(() => { void loadWindowChrome() })`（`onMounted` 从 `vue` 导入）。
  - `<AppHeader ... :control-mode="windowControlMode" />`。

- [ ] **Step 9: 运行测试确认通过**

  Run: `pnpm test src/components/layout/app-header-window-controls.test.ts src/composables/useWindowChrome.test.ts`
  Expected: 全部 PASS。

- [ ] **Step 10: 类型与格式检查**

  Run: `pnpm type-check && pnpm lint && pnpm format:check`
  Expected: 全部通过（`pnpm format` 必要时先跑一次再 `--check`）。

- [ ] **Step 11: 提交**

  ```bash
  git add src/composables/useWindowChrome.ts src/composables/useWindowChrome.test.ts src/components/layout/app-header-window-controls.test.ts src/components/layout/AppHeader.vue src/components/layout/MainLayout.vue src/services/system-service.ts
  git commit -m "feat(ui): macOS 顶栏改用原生红绿灯，隐藏自绘窗口按钮"
  ```

---

## Task 4: 文档同步与全量门禁

**Files:**
- Modify: `docs/CHANGELOG.md`（`[未发布]` 段）
- Modify: `src-tauri/AGENTS.md`（窗口装饰相关描述，第 15 行与第 65 行附近）
- Modify: `AGENTS.md`（WHERE TO LOOK 增加「窗口装饰 / 平台原生外观」条目；NOTES 补平台差异）

**Interfaces:**
- Consumes: Task 1~3 的全部产出。
- Produces: 无代码接口。

- [ ] **Step 1: 更新 `docs/CHANGELOG.md` 的 `[未发布]` 段**

  追加一条用户可见变更（措辞与既有条目风格一致，不写实现细节堆砌）：
  - 标题：`feat(window): macOS 改用系统原生标题栏`
  - 要点：内容延伸到标题栏、显示系统红绿灯、恢复原生圆角与阴影；Windows / Linux 窗口外观不变。

- [ ] **Step 2: 更新 `src-tauri/AGENTS.md`**

  - 把「窗口 `decorations: false` 自绘」改为准确描述：基线配置仍为 `decorations: false`（Windows / Linux），**macOS 在 `setup()` 中通过 `app/system/window_chrome.rs` 切到原生 Overlay 标题栏**（红绿灯 + 原生圆角/阴影）。
  - 在 CODE MAP / WHERE TO LOOK 补一行：`窗口原生化 | src-tauri/src/app/system/window_chrome.rs | macOS Overlay 标题栏 / 窗口控制模式命令`。

- [ ] **Step 3: 更新根 `AGENTS.md`**

  - WHERE TO LOOK 增加一行：`窗口装饰 / 平台原生外观 | src-tauri/src/app/system/window_chrome.rs + src/composables/useWindowChrome.ts | macOS 红绿灯；Windows/Linux 已实测为原生 frame`。
  - NOTES 补一条平台差异说明：macOS 用 `titleBarStyle: Overlay` 语义（运行时 `set_decorations(true)` → `set_title_bar_style(Overlay)` → `set_title("")`，**顺序不可颠倒**）；Windows 侧 tao 保留 `WS_CAPTION`，Win11 自动圆角 + DWM 阴影已存在；Linux 的圆角取决于 Wayland 合成器 / X11 的 WM。

- [ ] **Step 4: 跑全量门禁**

  Run:
  ```bash
  pnpm lint && pnpm type-check && pnpm format:check && pnpm test:i18n && pnpm test
  cd src-tauri && cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test
  ```
  Expected: 全部通过。

- [ ] **Step 5: 提交**

  ```bash
  git add AGENTS.md src-tauri/AGENTS.md docs/CHANGELOG.md
  git commit -m "docs: 同步窗口原生化改动（CHANGELOG + 分层 AGENTS）"
  ```

- [ ] **Step 6: 真机验收（Windows，本机可做）**

  1. `pnpm tauri dev` 启动 → 窗口外观与改动前一致（圆角、阴影、内容贴顶、自绘的最小化/最大化/关闭按钮仍在）。
  2. 顶栏右上角仍是**自绘**的三个按钮（Windows 走 `custom` 模式）。
  3. 顶栏左侧**没有**出现 56px 留白。

- [ ] **Step 7: 真机验收（macOS，需在 macOS 机器上执行并记录结果）**

  1. 启动后窗口为系统标题栏窗口：左上角可见**红绿灯**，顶栏内容延伸到窗口最顶部，红绿灯区域不被 logo 压住。
  2. 窗口四角为系统原生圆角，窗口下方有系统投影；拖动、缩放、最小化使用系统动画。
  3. 窗口标题文字不可见。
  4. 点红绿灯关闭 → 走托盘（应用不退出），与改动前自绘关闭按钮行为一致。
  5. 顶栏**右侧不再出现**自绘的最小化/最大化/关闭按钮。
  6. 全屏：红绿灯消失，左侧留白不应形成突兀缺口（若有问题，记录为遗留项，不阻塞本次发布）。
