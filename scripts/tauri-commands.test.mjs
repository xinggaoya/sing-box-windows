import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'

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
 * ## 关于 `extractCommandNames`
 *
 * 注意：handler 块里每条命令上方都带注释行，而注释与命令之间是**换行**而不是逗号。
 * 所以不能直接按 `,` 切分 —— 紧跟注释的那条命令会和注释粘在同一段里，
 * 因为不以 `crate::` 开头而被过滤掉（实测会少 14 条，只剩 74 条）。
 * 这里先剥掉行注释再切分，保证取到的是**全部**注册命令。
 */
export function extractCommandNames(libRs) {
  const marker = 'tauri::generate_handler!['
  const start = libRs.indexOf(marker)
  if (start < 0) {
    throw new Error('src-tauri/src/lib.rs 里找不到 tauri::generate_handler![...]')
  }
  const end = libRs.indexOf('])', start)
  if (end < 0) {
    throw new Error('src-tauri/src/lib.rs 里的 tauri::generate_handler![...] 没有闭合')
  }
  return libRs
    .slice(start + marker.length, end)
    .replace(/\/\/.*$/gm, '')
    .split(',')
    .map((item) => item.trim())
    .filter((item) => item.startsWith('crate::'))
    .map((item) => item.split('::').pop())
}

test('注册的 Tauri 命令名与基线一致', () => {
  const libRs = fs.readFileSync(new URL('../src-tauri/src/lib.rs', import.meta.url), 'utf8')
  const baseline = JSON.parse(
    fs.readFileSync(new URL('./tauri-commands.baseline.json', import.meta.url), 'utf8')
  )
  assert.deepEqual(extractCommandNames(libRs).sort(), baseline)
  assert.equal(baseline.length, 88)
})
