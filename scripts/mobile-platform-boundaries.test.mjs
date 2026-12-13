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

import { findDesktopOnlyCallsInMobileScope } from './mobile-desktop-command-usage.mjs'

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

/**
 * 去掉注释与字符串字面量，避免注释里的路径被当成真实引用。
 *
 * **顺序很重要**：必须先剥字符串、再剥注释。
 *
 * 反过来做（先剥行注释）会出事：字符串字面量里的 `//`（本仓库大量存在
 * URL 常量）会被当成行注释，把该行后半截删掉 → 引号数量失衡 →
 * 后续的字符串正则从一个未闭合的 `"` 一直匹配到文件里下一个 `"`
 * → 中间整段代码被吞掉 → 平台边界引用对守护**不可见**。
 */
function stripComments(source) {
  return source
    .replace(/"(?:[^"\\]|\\.)*"/g, '""')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/[^\n]*/g, '')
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

/**
 * 移动端可见范围内对**桌面专属命令**的调用点白名单。
 *
 * 桌面专属命令在移动端**没有注册**，调用了就会报「命令不存在」。
 * 下面每一处都是**已核实不可达**的（调用点被能力开关或平台条件挡住），
 * 写在这里是为了让「新增一处调用」时测试立刻变红，强制评估可达性。
 *
 * 每条都要写清「为什么不可达」——只写文件与方法名等于没写。
 */
const ALLOWED_DESKTOP_ONLY_CALLS = [
  {
    file: 'src/views/HomeView.vue',
    method: 'getStatus',
    reason: 'sudo 状态查询在 ensurePrivilege 回调里，只有切 TUN 时才触发；移动端 TUN 卡片按 supportsSystemProxy 隐藏',
  },
  {
    file: 'src/views/HomeView.vue',
    method: 'restartAsAdmin',
    reason: '按钮条件是 v-if="isWindowsPlatform && !isAdmin"，移动端 isWindowsPlatform 为 false',
  },
  {
    file: 'src/views/SettingView.vue',
    method: 'pickKernelImportFile',
    reason: '在「内核」tab 内，移动端按 supportsKernelManagement 隐藏整个 tab',
  },
  {
    file: 'src/views/SettingView.vue',
    method: 'importKernelExecutable',
    reason: '在「内核」tab 内，移动端按 supportsKernelManagement 隐藏整个 tab',
  },
  {
    file: 'src/views/SettingView.vue',
    method: 'checkUpdate',
    reason: '在「维护」tab 的更新段内，移动端按 supportsUpdateCheck（= !is_mobile）隐藏',
  },
  {
    file: 'src/views/SettingView.vue',
    method: 'downloadAndInstallUpdate',
    reason: '在「维护」tab 的更新段内，移动端按 supportsUpdateCheck（= !is_mobile）隐藏',
  },
  {
    file: 'src/components/layout/MainLayout.vue',
    method: 'downloadAndInstallUpdate',
    reason: '由后端 update-available 事件触发；移动端没有应用内更新流程，不会有该事件',
  },
]

test('移动端可见范围内对桌面专属命令的调用点没有扩大', () => {
  const findings = findDesktopOnlyCallsInMobileScope()

  const actual = findings
    .map((finding) => `${finding.file} → .${finding.method}()`)
    .sort()
  const expected = ALLOWED_DESKTOP_ONLY_CALLS.map(
    (entry) => `${entry.file} → .${entry.method}()`,
  ).sort()

  assert.deepEqual(
    actual,
    expected,
    '移动端可见范围内出现了新的桌面专属命令调用点。' +
      '桌面专属命令在移动端没有注册，调用会报「命令不存在」。' +
      '若新增调用确实可达，请把对应命令下沉到共享层；' +
      '若不可达，请补进白名单并写清为什么不可达。',
  )
})

test('白名单条目都写明了不可达的理由', () => {
  for (const entry of ALLOWED_DESKTOP_ONLY_CALLS) {
    assert.ok(
      typeof entry.reason === 'string' && entry.reason.length >= 10,
      `白名单条目 ${entry.file} → .${entry.method}() 必须写清为什么不可达`,
    )
  }
})

test('stripComments 不会吞掉非注释代码', () => {
  // 自检：字符串里带 `//` 时，其后的真实代码必须原样保留。
  //
  // 这条守护本身的价值高于它测的东西：一旦有人调换剥离顺序，
  // 平台边界检查会**静默失效**（引用对守护不可见 → 永远绿）。
  const source = [
    'const URL: &str = "https://example.com";',
    'fn f() { crate::mobile::android::boom(); }',
    'const OTHER: &str = "y";',
  ].join('\n')

  const stripped = stripComments(source)

  assert.ok(
    stripped.includes('crate::mobile::android::boom()'),
    '字符串里的 // 不应导致后续代码被吞掉',
  )
  assert.ok(stripped.includes('fn f()'), '函数定义应保留')
})

test('注释里的平台引用不算数', () => {
  // 反向验证：注释里写的平台引用确实被剥掉了，
  // 否则注释里写「// 见 crate::mobile::android::xxx」就会误报。
  const source = ['// 参考 crate::mobile::android::info', 'fn g() {}'].join('\n')
  assert.ok(!stripComments(source).includes('crate::mobile::android::'))
})
