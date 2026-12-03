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
 * 这个测试把三件事钉死：
 * 1. macOS 专属配置存在，且确实是原生 Overlay 标题栏
 * 2. 两份配置的共享字段一致（防漂移）
 * 3. 基础配置仍是无边框（Windows / Linux 外观不变）
 */

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const BASE_CONF = path.join(ROOT, 'src-tauri', 'tauri.conf.json')
const MACOS_CONF = path.join(ROOT, 'src-tauri', 'tauri.macos.conf.json')

/** 两份配置里必须保持一致的字段（macOS 那份是整份重写的） */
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

test('基础配置保持无边框（Windows / Linux 外观不变）', () => {
  const base = mainWindow(readJson(BASE_CONF))

  assert.equal(base.decorations, false, 'Windows / Linux 仍是自绘顶栏的无边框窗口')
  assert.equal(base.titleBarStyle, undefined, '基础配置不应设置 titleBarStyle')
  assert.equal(base.hiddenTitle, undefined, '基础配置不应设置 hiddenTitle')
})
