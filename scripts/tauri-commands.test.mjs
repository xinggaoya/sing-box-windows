import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import { spawnSync } from 'node:child_process'
import { extractCommandNames, extractCommandNamesByPlatform } from './tauri-commands.mjs'

/**
 * Tauri 命令名基线守护
 *
 * ## 为什么需要这个测试
 *
 * 接下来要把 Rust 侧拆成 Cargo workspace（共享 crates），`tauri::generate_handler![...]`
 * 里的命令路径会被来回搬动。搬的过程中最容易出的错是**少搬一条 / 改错一个名字**：
 * Rust 侧照样能编译（命令还在，只是没人调），但前端的 `invoke('xxx')` 会静默失败。
 *
 * 这个测试把「当前注册的命令名集合」钉成一份基线 JSON：
 * 之后任何新增 / 删除 / 改名都会让基线对不上，测试立刻变红。
 *
 * ## 文件拆分
 *
 * 实现放在纯库 `scripts/tauri-commands.mjs` 里，本文件**只注册测试**。
 * 这样后续任务 `import` 那个库时不会连带执行 `node:test` 的注册逻辑、
 * 往 stdout 打印 TAP 块（详见纯库文件顶部的说明）。
 * 这里补一条守护，确认**导入库文件不产生任何输出**。
 */

/** 纯库文件的绝对 URL，用子进程导入并断言 stdout 为空 */
const LIB_URL = new URL('./tauri-commands.mjs', import.meta.url).href

test('注册的 Tauri 命令名与基线一致（桌面端）', () => {
  const libRs = fs.readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  const baseline = JSON.parse(
    fs.readFileSync(new URL('./tauri-commands.baseline.json', import.meta.url), 'utf8')
  )
  const { desktop } = extractCommandNamesByPlatform(libRs)
  assert.deepEqual(desktop.slice().sort(), baseline.desktop)

  // 「桌面端命令集不变」这条硬约束的精确表达：
  // **整合前的 88 条一条不少、一条不多**，允许的差异只能是
  // 基线里显式声明的新增条目。
  //
  // 这样「有人不小心加了一条命令」会被这条断言抓住，
  // 而「有意新增」必须先写进基线文件——变更因此是可见的。
  const added = desktop.slice().sort().filter((name) => !baseline.desktopBeforeIntegration.includes(name))
  const removed = baseline.desktopBeforeIntegration.filter((name) => !desktop.includes(name))
  assert.deepEqual(
    removed,
    [],
    `整合前的桌面命令丢失了：${removed.join(', ')}`
  )
  assert.deepEqual(
    added,
    [
      'clear_logs',
      'ensure_tun_service',
      'get_default_log_level',
      'get_kernel_catalog',
      'get_platform_capabilities',
      'proxy_delay',
      'recover_tun_service',
      'set_active_kernel',
      'stun_test',
      'uninstall_tun_service',
    ],
    `桌面命令集出现了基线之外的新增命令：${added.join(', ')}`
  )
  assert.equal(baseline.desktopBeforeIntegration.length, 88)
})

test('注册的 Tauri 命令名与基线一致（移动端）', () => {
  const libRs = fs.readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  const baseline = JSON.parse(
    fs.readFileSync(new URL('./tauri-commands.baseline.json', import.meta.url), 'utf8')
  )
  const { mobile } = extractCommandNamesByPlatform(libRs)
  assert.deepEqual(mobile.slice().sort(), baseline.mobile)

  // 移动端专属命令必须存在，且桌面专属命令（托盘 / 外置内核 / 原生文件对话框）
  // 不能混进来 —— 否则安卓上会注册一堆根本不能用的命令。
  assert.ok(mobile.includes('mobile_start_kernel'), '移动端必须有启动内核的命令')
  assert.ok(mobile.includes('mobile_stop_kernel'), '移动端必须有停止内核的命令')
  for (const desktopOnly of [
    'tray_sync_state',
    'download_kernel',
    'pick_kernel_import_file',
    'sudo_set_password',
  ]) {
    assert.ok(
      !mobile.includes(desktopOnly),
      `桌面专属命令 ${desktopOnly} 不应注册到移动端`
    )
  }
})

test('全部命令名（不分平台）与基线的并集一致', () => {
  const libRs = fs.readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  const baseline = JSON.parse(
    fs.readFileSync(new URL('./tauri-commands.baseline.json', import.meta.url), 'utf8')
  )
  const all = new Set([...baseline.desktop, ...baseline.mobile])
  // 同名命令可能在 `#[cfg(desktop)]` 与 `#[cfg(not(desktop))]` 两段各注册一次
  //（应用内更新这类两端共用的命令），这里是「命令名集合」，先去重再比。
  assert.deepEqual([...new Set(extractCommandNames(libRs))].sort(), [...all].sort())
})

test('capability 必须显式绑定窗口或 webview', () => {
  // Tauri 的 ACL 匹配要求 capability 的 windows/webviews 列表至少有一个匹配项；
  // 两者都缺省时不会“默认应用到所有窗口”，而是任何窗口都匹配不上 ——
  // 表现为权限配置看起来还在，但运行时 invoke 全部被 ACL 拒绝。
  const capabilitiesDir = new URL('../src-tauri/capabilities/', import.meta.url)
  const files = fs.readdirSync(capabilitiesDir).filter((name) => name.endsWith('.json'))
  assert.ok(files.length > 0, 'src-tauri/capabilities 下应至少有一个 capability 文件')

  for (const file of files) {
    const capability = JSON.parse(fs.readFileSync(new URL(file, capabilitiesDir), 'utf8'))
    const windows = Array.isArray(capability.windows) ? capability.windows : []
    const webviews = Array.isArray(capability.webviews) ? capability.webviews : []
    assert.ok(
      windows.length > 0 || webviews.length > 0,
      `${file}（${capability.identifier}）缺少 windows / webviews 声明，权限将无法生效`
    )
  }
})

test('导入库文件不产生任何输出', () => {
  // 用**普通脚本**（非 `node --test`）导入纯库，捕获 stdout 断言为空字符串。
  // 如果库里混进了 `node:test` 的注册逻辑，这里会打印整段 TAP，测试立刻变红。
  const result = spawnSync(process.execPath, ['-e', `import(${JSON.stringify(LIB_URL)})`], {
    encoding: 'utf8'
  })

  assert.equal(result.status, 0, `导入库文件失败：${result.stderr}`)
  assert.equal(result.stdout, '', '导入 scripts/tauri-commands.mjs 时不应有任何 stdout 输出')
  assert.equal(result.stderr, '', '导入 scripts/tauri-commands.mjs 时不应有任何 stderr 输出')
})
