# 设计方案：跨平台窗口外观（系统原生圆角 / 阴影 + 内容延伸到标题栏）

**编写日期**：2026-12-03
**范围**：窗口装饰（decorations / 标题栏样式）与三平台原生外观，**不改**任何业务逻辑与内核链路。
**状态**：已实施；Linux 圆角方案于 2026-12-16 更新（透明窗口 + 页面 CSS 圆角，见 §7）；2026-12-22 修复窗口状态插件覆盖 macOS 装饰（见 §8）

---

## 0. 结论速览

| 平台 | 现状（实测） | 本次是否改动 | 目标 |
|---|---|---|---|
| Windows 11 | **已经是**「系统原生窗口 + 内容延伸到标题栏」：Win11 原生圆角 ~8px + DWM 阴影 | ❌ 不改 | 保持 |
| macOS | `decorations:false` → `NSWindowStyleMask::Borderless`：**方角、无原生阴影、无红绿灯** | ✅ 改 | 原生 Overlay 标题栏：内容延伸到标题栏 + 红绿灯 + 原生圆角/阴影/缩放动画 |
| Linux | `decorations:false` 无边框：X11 直角；Wayland 圆角取决于合成器/桌面环境 | ✅ 2026-12-16 改为透明窗口 + 页面 CSS 圆角 | 所有 Linux 桌面环境都有一致圆角 |

核心判断：**用户引用的 macOS「方案一」= Tauri 的 `titleBarStyle:"Overlay"` + `hiddenTitle:true`**，语义 1:1 对应；Windows/Linux 不需要「标题栏覆盖内容」的 API，因为它们本来就是「保留系统 frame + 内容顶到最上面」。

---

## 1. 现状事实（已逐条核实，非推测）

### 1.1 项目侧

| 位置 | 事实 |
|---|---|
| `src-tauri/tauri.conf.json:23` | `"decorations": false`；窗口不透明；无 `titleBarStyle` / `hiddenTitle` |
| `src/components/layout/AppHeader.vue` | 自绘顶栏：`data-tauri-drag-region` + 自绘最小化/最大化/关闭按钮（`WindowStore.minimizeWindow` / `toggleMaximize` / `closeToTray`） |
| `src/components/layout/MainLayout.vue` | 顶栏 + 侧栏 + 内容，`app-layout` 铺满 `100vh`，背景 `--bg-base` 不透明 |
| `src/assets/main.css:19` | `#app` 不透明、无 `border-radius` |
| `src-tauri/src/lib.rs` | 窗口**完全由 conf 创建**；Rust 侧无任何窗口装饰/阴影/圆角代码；`platform/` 下亦无 |
| `src-tauri/src/lib.rs:59-71` | `on_window_event` 已拦截 `CloseRequested` → 走托盘策略（原生关闭按钮与自绘按钮行为一致） |
| 前端平台判定 | `@tauri-apps/plugin-os` 已注册（`lib.rs:81`），`useHomeDashboard.ts` 已在用 |

### 1.2 Tauri / tao 侧（源码级）

| 事实 | 位置 |
|---|---|
| `titleBarStyle` / `hiddenTitle` / `trafficLightPosition` **仅 macOS 读取**，其他平台忽略 | `tauri-runtime-wry-2.11.4/src/lib.rs:866-876`（`#[cfg(target_os = "macos")]`） |
| `TitleBarStyle::Overlay` → `titlebarAppearsTransparent(true)` + `NSWindowStyleMask::FullSizeContentView` | 同上 `:1207-1210`；`tao-0.35.3/src/platform_impl/macos/window.rs:243` |
| `hiddenTitle` → `NSWindowTitleVisibility::Hidden`（只隐藏标题**文字**，保留红绿灯） | `tao .../macos/window.rs:269-270` |
| `hiddenTitle` **只有创建期语义**，无运行时 API；`titleBarStyle` 有运行时 API `set_title_bar_style` | `tauri-runtime-wry .../lib.rs:1233`（`with_title_hidden`，创建期）；`:3643-3661`（运行时消息） |
| `decorations:false` 在 macOS → `Borderless|Resizable|Miniaturizable`（**丢掉 Closable**） | `tao .../macos/window.rs:216-226` |
| 运行时 `set_decorations(true)` → mask 重置为 `Closable|Miniaturizable|Resizable|Titled`，**不含 FullSizeContentView** | `tao .../macos/window.rs:1362-1374`（故必须先切 decorations 再切 titleBarStyle） |
| Windows 无边框窗口仍保留 `WS_CAPTION|WS_THICKFRAME|WS_SYSMENU` | `tao .../windows/window_state.rs:244` |
| Windows 无边框+阴影走 `WM_NCCALCSIZE` 扣出 8px 非客户区，DWM 在其中画阴影 | `tao .../windows/event_loop.rs:2164-2172` |
| 平台差异化配置文件 `tauri.macos.conf.json` 受支持，但合并语义是 RFC 7386，**数组整体替换** | `tauri-utils-2.10.4/src/config/parse.rs:180-188`（`json_patch::merge`） |

### 1.3 真机实测（Windows 11 26H2 / build 26300，2026-12-03）

对象：运行中的 `sing-box-windows.exe`（PID 28732，HWND 6032642）。

| 指标 | 实测值 | 含义 |
|---|---|---|
| `GetWindowLong(GWL_STYLE)` | `0x14CF0000`：`WS_CAPTION`=YES `WS_THICKFRAME`=YES `WS_SYSMENU`=YES | tao 保留了系统 frame → DWM 按标准窗口处理 |
| `WindowRect` vs `ClientRect` | 1024×700 vs 1008×691（客户区顶边仅内缩 **1px**，左右/底部各 8px） | 标题栏区已被"抹掉"，**内容顶到窗口最上沿**；8px 是可拖拽边框带，阴影画在里面 |
| 圆角 | 差分图（显示 vs 隐藏窗口）显示左上角为标准圆弧，半径 ≈8-9px | **Win11 原生圆角已存在** |
| 阴影 | 边框带相对背景差分 2~12/255（柔和） | **DWM 阴影存在但很淡** |
| `DWMWA_WINDOW_CORNER_PREFERENCE(33)` | 本窗口 = `0`（DEFAULT，按标准 frame 自动圆角）；对照的普通标题栏窗口 = `2`（ROUND） | 圆角是「白拿的」，不是我们显式设的 |
| `DwmSetWindowAttribute(33, …)` | 本机返回 `0x80070426`（对普通窗口同样失败） | 无法用属性微调圆角；但默认已是圆角 |
| `DwmExtendFrameIntoClientArea` | 调用成功，但像素无变化 | tao 未调用它，阴影带靠 DWM 自身绘制 |

> **结论：Windows 侧不需要任何改动**，现状已符合「保留系统原生窗口行为、仅把内容延伸到标题栏」的目标。改动它反而有回归风险。

### 1.4 Linux 与 Electron 的真相（回应提问）

> 注（2026-12-16）：本节是当时选择 L1 的调研结论。后续确认无边框窗口的圆角依赖桌面环境不可靠，已改为「透明窗口 + 页面 CSS `clip-path` 圆角」，见 §7。

用户观察到「Electron 可以有圆角，Linux 为什么我们不行」——查证结果：

1. **Electron 的 `titleBarOverlay`（原生窗口按钮盖在内容上）在 Linux 上不生效**。它是 Chromium 的 Window Controls Overlay API，**只在 Windows / macOS 实现**；Electron 文档中 `titleBarOverlay` 的 `color` / `symbolColor` / `height` 字段分别标注了 Windows / macOS 徽标。Linux 上 Electron 同样是**自绘按钮**。
2. **Electron 在 Linux 上的圆角与阴影来自桌面环境，不是 Electron**：Wayland 下 GNOME / KDE 合成器为**所有**顶层窗口统一绘制圆角与阴影（连 `frame:false` 的窗口也吃）；X11 下由 WM 的服务端装饰决定，frameless 就没有。
3. **我们的 Tauri（tao / GTK3）走的是同一条路**：Wayland 下同样由合成器画圆角+阴影（与 Electron 表现一致）；X11 下 frameless 即直角无阴影（与 Electron 同样）。

因此 Linux 的现实选项：

| 选项 | 做法 | 代价 |
|---|---|---|
| **L1（默认，零成本）** | 维持 `decorations:false` | Wayland 用户已得圆角+阴影；X11 用户直角（与 Electron 同） |
| L2（可选开关） | Linux 上允许切 `decorations:true` | 得到 WM 原生标题栏/阴影/圆角（按 WM 主题）；代价是内容不延伸到顶部、顶部多一条标题栏 |
| L3（进阶，需真机 spike） | GTK3 CSD：`WebviewWindow::gtk_window()`（Tauri v2 已暴露，Linux only）→ `set_titlebar(Some(&headerbar))` | WM 继续画阴影/圆角、标题栏自绘；但 GTK3 CSD 的 headerbar **占窗口内部高度**，内容会被压下去 |

**本次取 L1**：不为 Linux 引入模拟实现；把「Wayland 合成器给圆角 / X11 取决于 WM」写进文档，另留 L2 作为后续可选偏好项。

---

## 2. 方案选型

### 2.1 macOS 落地方式（最终选定 P2：创建期配置）

| 方案 | 做法 | 评价 |
|---|---|---|
| P1 运行时切换 | conf 保持 `decorations:false`；`setup()` 里依次 `set_decorations(true)` → `set_title_bar_style(Overlay)` → `set_title("")` | ❌ **不可行**（代码评审阶段被推翻）：tao 的 `set_style_mask_async` 走 GCD 主队列**延迟生效**，而随后的 `set_title_bar_style(Overlay)` 读的是**当时**的 style mask 并立即写回 —— 两步之间存在竞态，最终 mask 会丢掉 `FullSizeContentView`，窗口退化成普通标题栏（内容不再延伸到标题栏下）。且 `hiddenTitle` 运行时无对应 API，只能用 `set_title("")` 等价替代 |
| **P2（选定）创建期配置** | 新增 `src-tauri/tauri.macos.conf.json`：`decorations:true` + `titleBarStyle:"Overlay"` + `hiddenTitle:true` | ✅ tao 建窗时**一次成型**（同一个 mask 里写入 `Titled\|Closable\|…\|FullSizeContentView`，并同时设 `titlebarAppearsTransparent` 与隐藏标题文字）→ 无竞态、无首帧闪烁、用上真正的 `hiddenTitle` API。代价：`app.windows` 按 RFC 7386 是**整体替换**，macOS 那份必须整份重写 → 用 `scripts/tauri-window-config.test.mjs` 守护两份配置不漂移 |

> 后端不再在运行时切换窗口样式，改为**探测**：按窗口实际装饰状态（`is_decorated()`）判定按钮由谁提供。万一 macOS 专属配置缺失（窗口建成无边框），会回退成「前端自绘按钮」——自绘按钮在任何平台都可用，绝不会让窗口既没有红绿灯也没有关闭入口。

### 2.2 前端配套

| 项 | 做法 |
|---|---|
| macOS 隐藏自绘窗口按钮 | `AppHeader.vue` 在 macOS 下不渲染 `minimize/maximize/close` 三个按钮（改用原生红绿灯） |
| 红绿灯留白 | macOS 下头部左侧留 `72px`（红绿灯宽约 54px + 边距），避免 logo/文字被压住；用 CSS 变量 `--titlebar-traffic-light-inset` 控制 |
| 拖拽区 | 保留 `data-tauri-drag-region`（Overlay 下 webview 覆盖标题栏区，拖拽照常生效） |
| 关闭语义 | 原生红绿灯关闭 → `WindowEvent::CloseRequested` → `lib.rs` 既有拦截 → 托盘策略，与现在自绘关闭按钮一致，**无需额外改动** |
| 平台判定来源 | 前端**没有** `@tauri-apps/plugin-os` 这个 npm 包（Rust 侧才有）；平台信息走已有的后端命令 `get_platform_info`（`useHomeDashboard.ts` 同款用法），而「窗口按钮由谁提供」直接读后端的 `get_window_control_mode` |

---

## 3. 改动清单

### 后端

| 文件 | 改动 |
|---|---|
| `src-tauri/tauri.macos.conf.json`（新增） | macOS 构建期的窗口配置：`decorations:true` + `titleBarStyle:"Overlay"` + `hiddenTitle:true`（其余字段与基础配置一致） |
| `src-tauri/src/app/system/window_chrome.rs`（新增） | `detect_window_control_mode(window)`：按窗口实际装饰状态判定按钮由谁提供；`window_control_mode_for` / `window_control_mode_label` 为可单测的纯函数 |
| `src-tauri/src/app/mod.rs` | 导出新模块（模块树在内联的 `pub mod system { }` 里声明，**不是** `app/system/mod.rs` ——后者是未被编译的遗留文件） |
| `src-tauri/src/lib.rs` | `setup()` 中探测并 `app.manage(WindowChromeState)`（早于调试桥启动，避免外部浏览器先于状态就绪发起调用） |
| `scripts/tauri-window-config.test.mjs`（新增） | 守护两份窗口配置不漂移，并钉死 macOS 的 Overlay 配置与基础配置的无边框 |

### 前端

| 文件 | 改动 |
|---|---|
| `src/components/layout/AppHeader.vue` | macOS 分支隐藏自绘窗口按钮 + 左侧红绿灯留白；其余平台行为不变 |
| `src/assets/tokens.css` | 新增 `--titlebar-traffic-light-inset` token（macOS 72px / 其他 0） |

### 文档（DOC SYNC GATE）

| 文件 | 改动 |
|---|---|
| `docs/CHANGELOG.md` | `[未发布]` 段补条目（用户可见的窗口外观变化） |
| `src-tauri/AGENTS.md` | 更新「窗口 `decorations:false` 自绘」的描述，补充 macOS Overlay 与三平台差异 |
| 根 `AGENTS.md` | WHERE TO LOOK 增加「窗口装饰 / 平台原生外观」条目 |

---

## 4. 验收标准

1. **macOS**：窗口为原生标题栏窗口 → 可见红绿灯；内容从窗口最顶部开始（顶栏延伸到标题栏下）；左上/右上角为系统原生圆角；窗口有系统投影；缩放/最小化使用系统动画；标题文字不可见；点红绿灯关闭 → 走托盘策略（不退出）。
2. **Windows**：外观与改动前**逐像素一致**（不改任何 Windows 行为；回归重点）。
3. **Linux**：透明窗口 + 页面 CSS `clip-path` 圆角（见 §7）；最大化 / 全屏时无圆角、不露透明角。
4. 门禁全绿：`pnpm lint / type-check / format:check / test:i18n / test`、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。
5. 文档同步：CHANGELOG `[未发布]` + 分层 AGENTS.md 已更新。

## 5. 风险与回退

| 风险 | 缓解 |
|---|---|
| macOS 运行时切 decorations 出现首帧闪烁 | 在 `setup()` 最早阶段（窗口创建后、显示前）调用；若观察到闪烁，改为在 conf 里 `visible:false` + 切换后 `show()` |
| `set_title("")` 影响 macOS 窗口菜单/辅助功能名称 | 如实测有问题，退化为 `set_title(" ")`（占位空格，不绘制文字） |
| macOS 全屏时红绿灯消失但留白仍在 | 全屏态下用 CSS 收掉留白（监听 fullscreen 变化） |
| 回退成本 | 全部改动集中在 1 个新 Rust 模块 + 1 个 Vue 组件分支，删除即回退 |

## 6. 明确不做（Non-goals）

- ❌ Windows / macOS 不做前端模拟的圆角/阴影；Linux 例外：用透明窗口 + 页面 `clip-path` 画窗口圆角与外框（不是用 CSS 模拟系统阴影）。
- ❌ Windows / macOS 不引入 `transparent: true` 透明窗口（Windows 白闪/GPU 开销，且与「系统原生」目标相悖）；Linux 例外，见 §7。
- ❌ 不做 Linux GTK CSD（L3）——需真机 spike 且内容会被压缩，收益不匹配。
- ❌ 不改 Windows 窗口样式（实测已是原生效果）。
- ❌ 不实现 Electron 式「原生窗口按钮覆盖内容」（WCO 在 Linux 不存在，Windows/macOS 由系统原生按钮承担）。

## 7. 2026-12-16 更新：Linux 透明窗口 + 页面圆角

### 7.1 为什么改

`decorations: false` 的 Linux 窗口没有系统装饰，圆角取决于桌面环境：X11 下是直角，Wayland 下也并非所有合成器/窗口都会给无边框窗口裁圆角。为了和 Windows / macOS 保持一致的窗口观感，Linux 改为在**建窗期**打开透明窗口，由页面自己画底色和圆角。

### 7.2 实现

| 位置 | 改动 |
|---|---|
| `src-tauri/tauri.linux.conf.json` | 新增 Linux 平台配置：`decorations: false` + `transparent: true`，其余字段与基础配置一致（Tauri 平台配置的 `app.windows` 是整份替换，靠 `scripts/tauri-window-config.test.mjs` 守护不漂移） |
| `src/composables/usePlatformCapabilities.ts` | 探测到平台后给 `<html>` 挂 `os-<platform>` class（Linux 为 `os-linux`） |
| `src/assets/main.css` | `html.os-linux` 下让 `html/body/#app` 透明（`body` 用 `!important` 覆盖 Naive UI `GlobalStyle` 写的内联底色）；未最大化/未全屏时在 `body` 上 `clip-path: inset(0 round var(--window-radius))` 裁圆角，并绘制 1px 圆角外框；`clip-path` 同时裁掉 Teleport 到 `body` 的弹层 |
| `src/composables/useWindowShape.ts` | 监听 Tauri 窗口 resize / fullscreen 状态，把 `window-maximized` / `window-fullscreen` 写到 `<html>`，CSS 据此去掉 `clip-path`，最大化/全屏时铺满屏幕不露透明角 |
| `src/assets/tokens.css` | 新增 `--window-radius: 12px` |

### 7.3 平台边界

- macOS 仍是 `tauri.macos.conf.json` 的系统原生 Overlay 标题栏（红绿灯 + 原生圆角/阴影），不使用透明页面方案；
- Windows 仍是基础配置的无边框窗口（tao 保留 `WS_CAPTION`，Win11 原生圆角与 DWM 阴影），不打开 `transparent`；
- 安卓使用 `tauri.android.conf.json`，不受影响。

## 8. 2026-12-22 更新：窗口状态插件不再持久化 decorations

### 8.1 现象与根因

macOS 上应用仍呈现 Windows 式外观：右上角出现自绘的最小化 / 最大化 / 关闭按钮，四角直角、无原生阴影、左上角没有红绿灯。构建期配置（`tauri.macos.conf.json` 的 `decorations: true` + `titleBarStyle: "Overlay"` + `hiddenTitle: true`）本身没有问题，根因在 `tauri-plugin-window-state`：

1. 该插件默认 `StateFlags::all()`，包含 `StateFlags::DECORATIONS`；`on_window_ready` 恢复状态时会执行 `window.set_decorations(state.decorated)`；
2. 升级前（macOS 曾是无边框窗口）保存的 `.window-state.json` 里是 `"decorated": false`；
3. 启动时插件把这个旧值还原，`set_decorations(false)` 把建窗期已成型的原生标题栏重置回 `Borderless`（红绿灯/原生圆角/阴影全部丢失），同时后端 `is_decorated()` 变成 false，前端回退成自绘按钮。

### 8.2 修复

| 位置 | 改动 |
|---|---|
| `src-tauri/src/desktop/system/window_chrome.rs` | 新增 `persisted_window_state_flags()`：`StateFlags::all() & !StateFlags::DECORATIONS`；模块注释写明该约束 |
| `src-tauri/src/lib.rs` | 窗口状态插件改为 `.with_state_flags(persisted_window_state_flags())`：装饰不再参与保存与恢复，旧 `.window-state.json` 里的 `decorated` 字段被忽略，用户无需清缓存 |
| `src/assets/main.css` | macOS 全屏（`html.os-macos.window-fullscreen`）时把 `--traffic-light-inset` 归零：红绿灯自动隐藏后顶栏不再留白 |
| `src-tauri/src/desktop/system/window_chrome.tests.rs` + `scripts/tauri-window-config.test.mjs` | 守护 `DECORATIONS` 被排除以及 `lib.rs` 使用该 flags |

### 8.3 为什么不是删 `.window-state.json`

删缓存只能救一台机器，所有已有用户升级后仍会被旧缓存打回原形；而且窗口装饰本来就不是用户可调的窗口状态，应由平台构建期配置独占，所以从插件 flag 层面彻底禁用保存 / 恢复。
