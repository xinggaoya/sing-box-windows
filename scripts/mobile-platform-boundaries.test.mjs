/**
 * 移动端平台边界的守护测试。
 *
 * # 为什么需要它
 *
 * 移动端的具体实现是**平台特定**的：安卓走 Tauri 插件 → Kotlin 的
 * `VpnService` + 进程内 libbox；iOS 将来走 Network Extension + Swift。
 *
 * 但共享层（事件中继、代理查询、订阅模式切换）必须**同时**能在两端编译。
 * 一旦共享层里出现 `crate::mobile::android::` 这样的直接引用，
 * iOS target 就会编译失败——iOS 的落点就永远只是文档里的一句话。
 *
 * 本测试把这条边界固化成可执行的门禁：
 *
 * 1. 平台特定模块（`mobile/android`）只能被**按 target_os 分派**的代码引用；
 * 2. `mobile/commands.rs` 门面必须存在，且按 `target_os` 分派到各平台实现；
 * 3. 共享层不得直接引用任何 `mobile::<platform>::` 模块。
 *
 * 注：完整的 iOS 编译需要 macOS 的 Xcode 工具链（C 依赖 `ring` / `objc2`），
 * Windows 主机上无法交叉编译，因此这里用**静态边界检查**代替。
 */

import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import test from 'node:test'

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url))
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..')
const SRC_TAURI = path.join(REPO_ROOT, 'src-tauri', 'src')

/** 递归收集所有 .rs 文件 */
function collectRustFiles(dir) {
  const out = []
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      out.push(...collectRustFiles(full))
    } else if (entry.name.endsWith('.rs')) {
      out.push(full)
    }
  }
  return out
}

const RUST_FILES = collectRustFiles(SRC_TAURI)

/** 去掉注释与字符串字面量，避免注释里的路径被当成真实引用 */
function stripComments(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/[^\n]*/g, '')
    .replace(/"(?:[^"\\]|\\.)*"/g, '""')
}

test('mobile 平台模块只被按 target_os 分派的代码引用', () => {
  const offenders = []

  for (const file of RUST_FILES) {
    const relative = path.relative(REPO_ROOT, file).replace(/\\/g, '/')
    const source = stripComments(fs.readFileSync(file, 'utf8'))

    // 门面本身与平台实现内部当然可以互相引用
    if (
      relative.startsWith('src-tauri/src/mobile/') ||
      relative === 'src-tauri/src/lib.rs'
    ) {
      continue
    }

    const lines = source.split('\n')
    lines.forEach((line, index) => {
      if (!/crate::mobile::(android|ios)::/.test(line)) {
        return
      }
      // 允许的形态：同一行里出现 target_os 分派标记
      const hasDispatch =
        /target_os\s*=\s*"(android|ios)"/.test(line) ||
        /cfg\(not\(target_os/.test(line) ||
        /cfg\(any\(/.test(line)
      if (!hasDispatch) {
        offenders.push(`${relative}:${index + 1}: ${line.trim()}`)
      }
    })
  }

  assert.deepEqual(
    offenders,
    [],
    `共享层不得直接引用平台特定模块（必须经 mobile::commands 门面按 target_os 分派）：\n${offenders.join('\n')}`,
  )
})

test('移动端命令门面存在且按 target_os 分派', () => {
  const facadePath = path.join(SRC_TAURI, 'mobile', 'commands.rs')
  assert.ok(fs.existsSync(facadePath), '应存在移动端命令门面 src-tauri/src/mobile/commands.rs')

  const source = fs.readFileSync(facadePath, 'utf8')

  // 命令名与语义在门面里固定
  for (const command of [
    'mobile_start_kernel',
    'mobile_stop_kernel',
    'mobile_kernel_status',
    'mobile_reload_if_requested',
    'mobile_import_legacy_settings',
  ]) {
    assert.ok(
      source.includes(`pub async fn ${command}`),
      `门面应定义命令 ${command}`,
    )
  }

  // 每个命令都要按 target_os 分派，否则 iOS target 编译不过
  const dispatchCount = (source.match(/target_os\s*=\s*"android"/g) || []).length
  assert.ok(
    dispatchCount >= 5,
    `门面里的每个命令都应按 target_os 分派，实际只看到 ${dispatchCount} 处`,
  )
})

test('移动端命令的注册走门面而不是平台模块', () => {
  const libRs = fs.readFileSync(path.join(SRC_TAURI, 'lib.rs'), 'utf8')
  const source = stripComments(libRs)

  const registered = [...source.matchAll(/crate::mobile::(\w+)::(\w+)/g)].map((m) => ({
    module: m[1],
    name: m[2],
  }))

  const commandRegistrations = registered.filter((entry) =>
    entry.name.startsWith('mobile_'),
  )
  assert.ok(commandRegistrations.length > 0, 'lib.rs 应注册移动端命令')

  for (const entry of commandRegistrations) {
    assert.equal(
      entry.module,
      'commands',
      `移动端命令 ${entry.name} 应经 mobile::commands 门面注册，而不是直接引用 mobile::${entry.module}`,
    )
  }
})

test('共享层不含 crate::desktop 引用', () => {
  const offenders = []
  const sharedDir = path.join(SRC_TAURI, 'shared')

  for (const file of collectRustFiles(sharedDir)) {
    const relative = path.relative(REPO_ROOT, file).replace(/\\/g, '/')
    const source = stripComments(fs.readFileSync(file, 'utf8'))
    source.split('\n').forEach((line, index) => {
      if (/crate::desktop::/.test(line)) {
        offenders.push(`${relative}:${index + 1}: ${line.trim()}`)
      }
    })
  }

  assert.deepEqual(
    offenders,
    [],
    `共享层不得依赖桌面层：\n${offenders.join('\n')}`,
  )
})
