/**
 * 共享核心测试的**结果**验证（守护测试版）。
 *
 * 真正的校验逻辑在 `scripts/verify-core-tests.mjs`，这里做两件事：
 * 1. 断言校验逻辑本身的行为符合预期（真的会跑一次 cargo test 并核对计数）；
 * 2. 把它纳入 `pnpm test:scripts`，让本地也能看到「共享核心测试没跑」这种问题。
 *
 * ⚠️ 本套件从此**硬依赖 Rust 工具链**（cargo 不在 PATH 时该用例会失败，
 * 而不是跳过）——这是有意的：门禁失效必须是「红」而不是「静默通过」。
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const VERIFY_SCRIPT = resolve(ROOT, 'scripts/verify-core-tests.mjs')

test('共享核心测试结果校验脚本存在且可加载', async () => {
  assert.ok(existsSync(VERIFY_SCRIPT), 'scripts/verify-core-tests.mjs 应存在')

  const { verifyCoreTests, MIN_EXPECTED_TESTS } = await import('./verify-core-tests.mjs')
  assert.equal(typeof verifyCoreTests, 'function', '应导出 verifyCoreTests')

  // 真实跑一次：当前仓库必须通过
  const result = verifyCoreTests()
  assert.ok(result.ok, `共享核心测试校验应通过，实际失败原因：${result.reasons.join('; ')}`)
  assert.ok(
    result.count >= MIN_EXPECTED_TESTS,
    `singbox-core 至少应有 ${MIN_EXPECTED_TESTS} 个测试用例，实际 ${result.count}`,
  )
  assert.equal(result.ignored, 0, 'singbox-core 不应有被 #[ignore] 的用例')
})
