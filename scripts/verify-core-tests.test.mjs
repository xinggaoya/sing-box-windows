/**
 * 共享核心测试的**结果**验证（守护测试版）。
 *
 * 真正的校验逻辑在 `scripts/verify-core-tests.mjs`，这里只做两件事：
 * 1. 它能被 `pnpm test:scripts` 调用（cargo 不可用时跳过，不阻塞纯 JS 的检查）；
 * 2. 断言校验逻辑本身的行为符合预期。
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

  const { verifyCoreTests } = await import('./verify-core-tests.mjs')
  assert.equal(typeof verifyCoreTests, 'function', '应导出 verifyCoreTests')

  // 真实跑一次：当前仓库必须通过
  const result = verifyCoreTests()
  assert.ok(result.ok, `共享核心测试校验应通过，实际失败原因：${result.reasons.join('; ')}`)
  assert.ok(result.count >= 171, `singbox-core 至少应有 171 个测试用例，实际 ${result.count}`)
  assert.equal(result.ignored, 0, 'singbox-core 不应有被 #[ignore] 的用例')
})
