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
import { stripRetentionRatio, stripRustComments } from './strip-rust-comments.mjs'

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
 * 去掉注释与字面量，避免注释里的路径被当成真实引用。
 *
 * 实现见 `scripts/strip-rust-comments.mjs`——单趟词法扫描器。
 *
 * 这里**不能**靠正则的替换顺序：两种直觉顺序都会静默吞掉整段代码
 * （详见该模块的注释）。被吞掉的代码对基于文本的架构守护是不可见的，
 * 守护会永远绿 —— 而这个守护的价值恰恰在于「永不静默失效」。
 */
const stripComments = stripRustComments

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
const KERNEL_TAB_GUARD = "items.filter((item) => item.key !== 'kernel')"
const WIFI_PROXY_CARD_GUARD = '<SettingsWifiProxyCard v-if="supportsWifiProxySwitch" />'

const ALLOWED_DESKTOP_ONLY_CALLS = [
  {
    file: 'src/views/setting/components/SettingsWifiProxyCard.vue',
    method: 'getWifiProxyConfig',
    reason: '仅由 Windows 专属的 SettingsWifiProxyCard 挂载时调用；移动端按 supportsWifiProxySwitch 隐藏整张卡片',
    guard: {
      file: 'src/views/setting/components/SettingsAdvancedTab.vue',
      text: WIFI_PROXY_CARD_GUARD,
    },
  },
  {
    file: 'src/views/setting/components/SettingsWifiProxyCard.vue',
    method: 'saveWifiProxyConfig',
    reason: '仅由 Windows 专属的 SettingsWifiProxyCard 保存按钮触发；移动端按 supportsWifiProxySwitch 隐藏整张卡片',
    guard: {
      file: 'src/views/setting/components/SettingsAdvancedTab.vue',
      text: WIFI_PROXY_CARD_GUARD,
    },
  },
  {
    file: 'src/views/setting/components/SettingsWifiProxyCard.vue',
    method: 'getWifiStatus',
    reason: '仅由 Windows 专属的 SettingsWifiProxyCard 探测状态时调用；移动端按 supportsWifiProxySwitch 隐藏整张卡片',
    guard: {
      file: 'src/views/setting/components/SettingsAdvancedTab.vue',
      text: WIFI_PROXY_CARD_GUARD,
    },
  },
  {
    file: 'src/views/setting/components/SettingsWifiProxyCard.vue',
    method: 'applyWifiProxyPolicy',
    reason: '仅由 Windows 专属的 SettingsWifiProxyCard 立即应用按钮触发；移动端按 supportsWifiProxySwitch 隐藏整张卡片',
    guard: {
      file: 'src/views/setting/components/SettingsAdvancedTab.vue',
      text: WIFI_PROXY_CARD_GUARD,
    },
  },
  {
    file: 'src/boot/useAppBootstrap.ts',
    method: 'maybeUpdateTunService',
    reason: 'TUN 辅助服务只在桌面端存在，启动时的升级检查包在 if (!isMobile.value) 内',
    guard: {
      file: 'src/boot/useAppBootstrap.ts',
      text: 'if (!isMobile.value) {\n      void systemService.maybeUpdateTunService()',
    },
  },
  {
    file: 'src/views/HomeView.vue',
    method: 'ensureTunService',
    reason:
      'TUN 辅助服务安装只在 ensurePrivilege 回调里触发，唯一入口是 TUN 开关；' +
      '移动端没有 TUN 卡片（按 supportsSystemProxy 隐藏）',
    guard: {
      file: 'src/views/HomeView.vue',
      text: '<div v-if="supportsSystemProxy" class="control-card" :class="{ active: tunProxyEnabled }">',
    },
  },
  {
    file: 'src/views/HomeView.vue',
    method: 'checkAdmin',
    reason: '调用点在 `if (!isMobile.value)` 之后；check_admin 是桌面专属命令',
    guard: { file: 'src/views/HomeView.vue', text: 'if (!isMobile.value) checkAdmin()' },
  },
  {
    file: 'src/views/setting/useKernelDownload.ts',
    method: 'downloadKernel',
    reason: '只由「内核」tab 内的按钮触发；移动端按 supportsKernelManagement 隐藏整个 tab',
    guard: { file: 'src/views/SettingView.vue', text: KERNEL_TAB_GUARD },
  },
  {
    file: 'src/views/SettingView.vue',
    method: 'pickKernelImportFile',
    reason: '在「内核」tab 内，移动端按 supportsKernelManagement 隐藏整个 tab',
    guard: { file: 'src/views/SettingView.vue', text: KERNEL_TAB_GUARD },
  },
  {
    file: 'src/views/SettingView.vue',
    method: 'importKernelExecutable',
    reason: '在「内核」tab 内，移动端按 supportsKernelManagement 隐藏整个 tab',
    guard: { file: 'src/views/SettingView.vue', text: KERNEL_TAB_GUARD },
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

/**
 * 白名单只能「豁免」**仍然存在的守卫**。
 *
 * 没有这条，白名单会变成一个单向的豁免清单：有人删掉 `v-if` / `if (!isMobile)`
 * 之后，调用点在移动端变成活代码，但上面那条测试依旧绿——
 * 因为它只比对「调用点集合」，而调用点并没有变多。
 */
test('白名单里的守卫条件仍然存在', () => {
  for (const entry of ALLOWED_DESKTOP_ONLY_CALLS) {
    assert.ok(
      entry.guard && entry.guard.file && entry.guard.text,
      `白名单条目 ${entry.file} → .${entry.method}() 必须声明 guard{file,text}`,
    )
    const guardPath = path.join(REPO_ROOT, entry.guard.file)
    assert.ok(fs.existsSync(guardPath), `guard 文件不存在: ${entry.guard.file}`)
    const source = fs.readFileSync(guardPath, 'utf8')
    assert.ok(
      source.includes(entry.guard.text),
      `${entry.file} → .${entry.method}() 的守卫已失效：` +
        `${entry.guard.file} 里找不到 ${JSON.stringify(entry.guard.text)}`,
    )
  }
})

test('Android 插件注册的是包名 + 类名，且能对应真实 Kotlin 源码', () => {
  // 回归：`register_android_plugin(name, class)` 内部拼
  // `"{name 里的点换成斜杠}/{class}"`，所以第一个参数必须是**包名**。
  // 曾传全限定类名 → 拼成 `.../vpn/VpnPlugin/VpnPlugin` → 真机启动即
  // `ClassNotFoundException`（模拟器实测）。
  const androidSource = fs.readFileSync(path.join(SRC_TAURI, 'mobile/android.rs'), 'utf8')
  assert.match(
    androidSource,
    /register_android_plugin\(\s*PLUGIN_PACKAGE\s*,\s*PLUGIN_CLASS_NAME\s*\)/,
    '注册插件必须传 (PLUGIN_PACKAGE, PLUGIN_CLASS_NAME)',
  )

  const pkg = androidSource.match(/PLUGIN_PACKAGE: &str = "([^"]+)"/)?.[1]
  const cls = androidSource.match(/PLUGIN_CLASS_NAME: &str = "([^"]+)"/)?.[1]
  assert.ok(pkg && cls, '必须能从 android.rs 解析出插件包名与类名')

  const kotlinFile = path.join(
    REPO_ROOT,
    'src-tauri',
    'mobile/kotlin',
    pkg.replace(/\./g, path.sep),
    `${cls}.kt`,
  )
  assert.ok(
    fs.existsSync(kotlinFile),
    `插件注册路径必须对应真实 Kotlin 源码：${path.relative(REPO_ROOT, kotlinFile)}`,
  )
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

test('stripComments 不会被注释里的引号带偏', () => {
  // 注释里出现**不成对**的双引号时，后面的代码必须原样保留。
  //
  // 「先剥字符串」的顺序在这里会翻车：注释里的那个 `"` 让字符串正则
  // 跨行匹配，把后面整段代码吞掉。
  const source = [
    '// 这行注释里有个孤零零的引号 "',
    'fn f() { crate::mobile::android::boom(); }',
  ].join('\n')

  assert.ok(
    stripComments(source).includes('crate::mobile::android::boom()'),
    '注释里的引号不应导致后续代码被吞',
  )
})

test('语法不完整时扫描器直接抛错，而不是静默吞掉后续代码', () => {
  // 这三种都是**语法非法**的 Rust（未闭合的串 / 原始字符串 / 注释）。
  // 扫描器以前会一直扫到文件尾，输出里只剩前半截——基于文本的守护
  // 于是在一个编辑器还没保存完整的文件上误判为绿。
  const brokenSources = [
    'let a = "oops',
    'let a = r#"oops',
    '/* oops',
    // 注意不要用 `'x` 当「未闭合字符字面量」的例子：Rust 的 `'x`
    // 在文件末尾是合法的生命周期写法，扫描器会（正确地）当成生命周期。
    "let c = '\\",
  ]
  for (const source of brokenSources) {
    assert.throws(
      () => stripComments(source),
      /未闭合/,
      `语法不完整的输入必须直接报错: ${JSON.stringify(source)}`,
    )
  }
})

test('stripComments 正确处理字符字面量与生命周期', () => {
  // `'"'` 是字符字面量，里面的引号不能影响后续解析；
  // `&'static str` 是生命周期标注，不是字面量。
  const source = [
    "let quote = '\"';",
    'let raw = r#"has "quotes" inside"#;',
    "fn f(s: &'static str) { crate::mobile::android::boom(); }",
  ].join('\n')

  const stripped = stripComments(source)
  assert.ok(
    stripped.includes('crate::mobile::android::boom()'),
    '字符字面量 / 原始字符串 / 生命周期都不应导致后续代码被吞',
  )
})

test('剥离不会吞掉文件里的 crate 路径引用', () => {
  // 兜底断言：正则式剥离一旦因引号失衡而跨行吞代码，
  // 文件里的 `crate::` 引用会跟着消失 —— 而这些引用正是本守护要看的东西。
  //
  // 用「`crate::` 出现次数」而不是「行数」作指标：文档注释占比高的
  // `mod.rs` 剥离后行数天然低，用行数会误报；`crate::` 则是稳定的锚点。
  const files = collectRustFiles(SRC_TAURI)
  assert.ok(files.length > 0, '应能收集到 Rust 源文件')

  const suspicious = []
  for (const file of files) {
    const source = fs.readFileSync(file, 'utf8')
    const original = (source.match(/crate::/g) || []).length
    if (original === 0) continue
    const stripped = (stripRustComments(source).match(/crate::/g) || []).length
    // 注释里写的 `crate::` 会被剥掉，所以允许少量减少
    if (stripped < original * 0.8) {
      const relative = path.relative(REPO_ROOT, file).split(path.sep).join('/')
      suspicious.push(`${relative} → 原始 ${original} 处，剥离后剩 ${stripped} 处`)
    }
  }

  assert.deepEqual(
    suspicious,
    [],
    `这些文件的 crate 路径引用在剥离后大量消失，说明剥离吞掉了代码：
${suspicious.join(String.fromCharCode(10))}`,
  )
})

test('剥离结果不得几乎为空', () => {
  // 极端情况兜底：整个文件的代码都被吞掉时保留率会趋近 0。
  const files = collectRustFiles(SRC_TAURI)
  const suspicious = []
  for (const file of files) {
    const source = fs.readFileSync(file, 'utf8')
    const ratio = stripRetentionRatio(source)
    if (ratio < 0.05) {
      const relative = path.relative(REPO_ROOT, file).split(path.sep).join('/')
      suspicious.push(`${relative} → ${(ratio * 100).toFixed(0)}%`)
    }
  }
  assert.deepEqual(
    suspicious,
    [],
    `这些文件剥离后几乎不剩代码：\n${suspicious.join('\n')}`,
  )
})
