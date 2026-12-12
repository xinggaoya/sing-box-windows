import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import { spawnSync } from 'node:child_process'
import { extractCommandNames } from './tauri-commands.mjs'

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

test('注册的 Tauri 命令名与基线一致', () => {
  const libRs = fs.readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  const baseline = JSON.parse(
    fs.readFileSync(new URL('./tauri-commands.baseline.json', import.meta.url), 'utf8')
  )
  assert.deepEqual(extractCommandNames(libRs).sort(), baseline)
  assert.equal(baseline.length, 88)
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
