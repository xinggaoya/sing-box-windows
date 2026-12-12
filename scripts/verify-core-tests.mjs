#!/usr/bin/env node
/**
 * 共享核心测试的**结果**验证。
 *
 * ## 为什么需要它
 *
 * `scripts/ci-workspace.test.mjs` 守护的是「CI 配置写得对不对」
 * （cargo 命令有没有带 `--workspace`、`pull_request.paths` 齐不齐）。
 * 但配置层面的守护有天然上限：绕过手法可以无穷无尽
 * （把命令藏进 `run: |` 块、用 shell 包一层、传环境变量、
 * 加 `--doc` 只跑 doctest、给 crate 加 `[lib] test = false`、
 * 给用例加 `#[ignore]`……），每修一种就冒出下一种。
 *
 * 这个脚本走另一条路：**不看配置，直接验证结果**——
 * 「`singbox-core` 的测试真的跑了吗？跑了多少个？有没有被 ignore 掉？」
 *
 * 任何配置层面的绕过都逃不过它（因为它是**独立的一次 cargo 调用**，
 * 不受 ci.yml 里那条 cargo 命令怎么写的影响）：
 * - CI 改成 `cargo test --workspace --doc` → 本脚本仍独立执行，用例数不变 ✓
 * - 给 `crates/singbox-core` 加 `[lib] test = false` → 本脚本跑到 0 个 → 报错 ✓
 * - 给黄金样本用例加 `#[ignore]` → ignored 计数 > 0 → 报错 ✓
 * - 把命令藏进 shell / 用环境变量传参 → 与本脚本无关 ✓
 *
 * 唯一逃得过的是「整个 step / job 被跳过」（`if: false`）——
 * 那个由 `ci-workspace.test.mjs` 的「ci.yml 不得有条件跳过」断言守住。
 *
 * ## 用法
 *
 * ```bash
 * node scripts/verify-core-tests.mjs
 * ```
 *
 * 在 CI 里作为**独立 step** 跑（放在 cargo test 之后，编译产物是热的）。
 */
import { execFileSync } from 'node:child_process'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')

/**
 * `singbox-core` 的用例数基线。
 *
 * 下界：新增用例只增不减，所以「实际数 < 基线」一定是出了问题
 * （用例被删、被 ignore、测试目标被关掉、模块被移走）。
 *
 * ⚠️ 改动 `singbox-core` 的测试时，若**故意**减少用例数，必须同步下调这里，
 * 并在提交信息里说明原因——否则守护会红，且红的原因不明显。
 */
export const MIN_EXPECTED_TESTS = 171

/** 要验证的 crate（package 名，不是目录名）。 */
const CRATE = 'singbox-core'

/**
 * 「重新生成黄金样本」的环境变量。
 *
 * ⚠️ 它会让黄金样本测试**改写快照而不是断言**——用例照样「通过」，
 * 但门禁已经空转。这个变量只应在开发者本机**确认语义变更是有意的**时临时设，
 * 绝不能出现在 CI 或任何自动流程里。
 */
const BLESS_ENV = 'SINGBOX_BLESS_GOLDEN'

/**
 * 实际执行 `cargo test -p <crate>` 并解析计数。
 *
 * 刻意**不带** `--lib`：`[lib] test = false` 时 cargo 不会构建测试目标，
 * 用例会变成 0 个——这正是要抓的失效形态之一。
 */
function runTests() {
  const output = execFileSync('cargo', ['test', '-p', CRATE], {
    cwd: ROOT,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    env: envWithoutBless(),
  })
  const match = output.match(
    /test result:\s*ok\.\s*(\d+)\s+passed;\s*(\d+)\s+failed;\s*(\d+)\s+ignored;/,
  )
  if (!match) {
    throw new Error(`无法从 cargo test 输出中解析计数：\n${output.slice(-500)}`)
  }
  return {
    passed: Number(match[1]),
    failed: Number(match[2]),
    ignored: Number(match[3]),
  }
}

/** 给子进程准备环境：显式去掉「重新生成黄金样本」的开关。 */
function envWithoutBless() {
  const env = { ...process.env }
  delete env[BLESS_ENV]
  return env
}

/**
 * 校验共享核心的测试确实执行了、数量达标、且没有被 ignore。
 *
 * @returns {{ok: boolean, reasons: string[], count?: number, ignored?: number}}
 */
export function verifyCoreTests() {
  const reasons = []

  // 父环境里存在 bless 开关 → 直接判红。
  // 带着它跑，黄金样本测试会**改写快照而不是断言**：
  // 用例数不变、也不失败，但门禁已经空转——结果验证看不出来，只能在这里拦。
  if (process.env[BLESS_ENV]) {
    return {
      ok: false,
      reasons: [
        `检测到环境变量 \`${BLESS_ENV}\`：它会让黄金样本测试改写快照而不是断言，` +
          '门禁会静默失效。请在不带该变量的情况下运行本校验。',
      ],
    }
  }

  let counts
  try {
    counts = runTests()
  } catch (error) {
    // libtest 的断言 diff 走 stdout，失败时一并带出来，否则只看得到「命令失败」
    const detail = [error.stdout, error.stderr].filter(Boolean).join('\n').slice(-2000)
    return {
      ok: false,
      reasons: [
        `无法执行 \`cargo test -p ${CRATE}\`：${error.message}${detail ? `\n${detail}` : ''}`,
      ],
    }
  }

  if (counts.passed < MIN_EXPECTED_TESTS) {
    reasons.push(
      `\`${CRATE}\` 只执行了 ${counts.passed} 个测试，基线是 ${MIN_EXPECTED_TESTS} 个。` +
        '可能是：测试被删除 / crate 的 [lib] test = false / 测试模块被移走。',
    )
  }
  if (counts.failed > 0) {
    reasons.push(`\`${CRATE}\` 有 ${counts.failed} 个测试失败。`)
  }
  if (counts.ignored > 0) {
    reasons.push(
      `\`${CRATE}\` 有 ${counts.ignored} 个被 #[ignore] 的用例。` +
        '被 ignore 的用例不会失败——包括配置黄金样本守护，必须保持可执行。',
    )
  }

  return { ok: reasons.length === 0, reasons, count: counts.passed, ignored: counts.ignored }
}

/** 作为脚本直接执行时：打印结论并以退出码表示成败。 */
function main() {
  const result = verifyCoreTests()
  if (!result.ok) {
    console.error('❌ 共享核心测试校验失败：')
    for (const reason of result.reasons) console.error(`   - ${reason}`)
    process.exit(1)
  }
  console.log(
    `✅ 共享核心测试校验通过：${CRATE} 执行 ${result.count} 个用例（基线 ${MIN_EXPECTED_TESTS}），无 ignored。`,
  )
}

// 仅在被直接执行时跑 main（被 import 时不跑）
if (process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url))) {
  main()
}
