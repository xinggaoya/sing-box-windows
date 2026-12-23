import test from 'node:test'
import assert from 'node:assert/strict'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { existsSync, readFileSync } from 'node:fs'

/**
 * 窗口配置的跨平台守护
 *
 * ## 为什么需要这个测试
 *
 * macOS 要拿到「系统原生标题栏」（红绿灯 + 原生圆角/阴影 + 内容延伸到标题栏下），
 * 只能靠**建窗时**就带上 `decorations: true` + `titleBarStyle: "Overlay"` +
 * `hiddenTitle: true` —— 运行时用 `set_decorations` 再切是**切不好的**：
 * tao 的 `set_style_mask_async` 走 GCD 主队列延迟生效，随后
 * `set_title_bar_style(Overlay)` 读到的还是旧 mask，最终窗口会丢掉
 * `FullSizeContentView`、退化成普通标题栏（内容被压到标题栏下方）。
 *
 * Tauri 的平台专属配置（`tauri.macos.conf.json`）按 RFC 7386 合并，
 * **数组是整体替换**的 —— 于是 `app.windows` 在 macOS 那份里必须整份重写。
 * 两份配置因此天然会漂移：改了基础配置的尺寸，忘了同步 macOS 那份，
 * macOS 上的窗口就会和别的平台不一样。
 *
 * 这个测试把几件事钉死：
 * 1. macOS 专属配置存在，且确实是原生 Overlay 标题栏
 * 2. Linux 专属配置存在，且打开透明窗口（页面 CSS 用 clip-path 画圆角）
 * 3. 各份配置的共享字段一致（防漂移）
 * 4. 基础配置仍是无边框（Windows 外观不变）
 */

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const BASE_CONF = path.join(ROOT, 'src-tauri', 'tauri.conf.json')
const MACOS_CONF = path.join(ROOT, 'src-tauri', 'tauri.macos.conf.json')
const LINUX_CONF = path.join(ROOT, 'src-tauri', 'tauri.linux.conf.json')

/** 各平台配置里必须保持一致的字段（平台那份是整份重写的） */
const SHARED_WINDOW_FIELDS = [
  'title',
  'width',
  'height',
  'minWidth',
  'minHeight',
  'resizable',
  'fullscreen',
  'center'
]

const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'))
const mainWindow = (config) => config.app.windows.find((w) => w.label === 'main')

test('macOS 专属配置存在且切到系统原生 Overlay 标题栏', () => {
  assert.ok(
    existsSync(MACOS_CONF),
    '缺少 src-tauri/tauri.macos.conf.json：macOS 会退回无边框窗口，失去红绿灯与原生圆角/阴影'
  )

  const window = mainWindow(readJson(MACOS_CONF))
  assert.ok(window, 'tauri.macos.conf.json 里没有 label 为 main 的窗口')
  assert.equal(window.decorations, true, 'macOS 需要带系统装饰（红绿灯 + 原生圆角）')
  assert.equal(window.titleBarStyle, 'Overlay', 'macOS 需要 Overlay：内容延伸到标题栏下')
  assert.equal(window.hiddenTitle, true, 'macOS 需要隐藏标题文字（保留红绿灯）')
})

test('Linux 专属配置存在且打开透明窗口', () => {
  assert.ok(
    existsSync(LINUX_CONF),
    '缺少 src-tauri/tauri.linux.conf.json：Linux 会退回不透明无边框窗口，页面圆角外会露出窗口底色'
  )

  const window = mainWindow(readJson(LINUX_CONF))
  assert.ok(window, 'tauri.linux.conf.json 里没有 label 为 main 的窗口')
  assert.equal(window.decorations, false, 'Linux 仍用页面内容充当标题栏')
  assert.equal(window.transparent, true, 'Linux 需要透明窗口，页面 CSS 才能裁出圆角')
})

test('macOS 配置与基础配置的共享字段保持一致', () => {
  const base = mainWindow(readJson(BASE_CONF))
  const macos = mainWindow(readJson(MACOS_CONF))

  for (const field of SHARED_WINDOW_FIELDS) {
    assert.deepEqual(
      macos[field],
      base[field],
      `字段 ${field} 在 tauri.conf.json 与 tauri.macos.conf.json 之间不一致`
    )
  }
})

test('Linux 配置与基础配置的共享字段保持一致', () => {
  const base = mainWindow(readJson(BASE_CONF))
  const linux = mainWindow(readJson(LINUX_CONF))

  for (const field of SHARED_WINDOW_FIELDS) {
    assert.deepEqual(
      linux[field],
      base[field],
      `字段 ${field} 在 tauri.conf.json 与 tauri.linux.conf.json 之间不一致`
    )
  }
})

test('窗口状态插件不保存也不恢复 decorations（防旧缓存覆盖 macOS 原生标题栏）', () => {
  const lib = readFileSync(path.join(ROOT, 'src-tauri', 'src', 'lib.rs'), 'utf8')
  const chrome = readFileSync(
    path.join(ROOT, 'src-tauri', 'src', 'desktop', 'system', 'window_chrome.rs'),
    'utf8'
  )

  assert.match(
    lib,
    /\.with_state_flags\(\s*crate::desktop::system::window_chrome::persisted_window_state_flags\(\)\s*,?\s*\)/,
    'lib.rs 的 window-state 插件必须使用 persisted_window_state_flags()：默认的 all() 会把旧缓存里的 decorated:false 还原成 set_decorations(false)，导致 macOS 原生红绿灯与圆角消失'
  )
  assert.doesNotMatch(
    lib,
    /tauri_plugin_window_state::Builder::default\(\)\.build\(\)/,
    'window-state 插件不能退回默认 Builder（默认 flags 包含 StateFlags::DECORATIONS）'
  )
  assert.match(
    chrome,
    /StateFlags::all\(\)\s*&\s*!StateFlags::DECORATIONS/,
    'persisted_window_state_flags() 必须排除 StateFlags::DECORATIONS'
  )
})

test('基础配置保持无边框（Windows 外观不变）', () => {
  const base = mainWindow(readJson(BASE_CONF))

  assert.equal(base.decorations, false, 'Windows 仍是自绘顶栏的无边框窗口')
  assert.equal(base.transparent, undefined, '基础配置不应打开透明窗口（Windows 保持不透明）')
  assert.equal(base.titleBarStyle, undefined, '基础配置不应设置 titleBarStyle')
  assert.equal(base.hiddenTitle, undefined, '基础配置不应设置 hiddenTitle')
})
