/**
 * CI 工作区守护测试。
 *
 * 背景：仓库现在是 Cargo workspace（根 `Cargo.toml`），成员为
 * `crates/singbox-core`、`crates/singbox-api`、`src-tauri`。
 * `src-tauri` 是 workspace 的**默认成员**，所以
 * `cargo test --manifest-path src-tauri/Cargo.toml`（不带 `--workspace`）
 * **只跑应用 crate**——共享核心的测试（含 3 个配置黄金样本守护）
 * 在 CI 里一次都不会执行，而 CI 仍是绿的。
 *
 * 这类「门禁形同虚设」的回归必须由测试守住，不能靠人记得加参数。
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const WORKFLOWS_DIR = resolve(ROOT, '.github/workflows')

const readText = (file) => readFileSync(file, 'utf8')

const CI_FILE = resolve(WORKFLOWS_DIR, 'ci.yml')

/**
 * 取 YAML 里所有形如 `run: <命令>` 的行。
 *
 * 不引入 YAML 解析依赖：CI 文件里的 run 块都是单行命令，
 * 多行块用 `|` 缩进书写，这里只关心单行 `run:`。
 */
function collectRunCommands(text) {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.startsWith('run:'))
    .map((line) => line.slice('run:'.length).trim())
}

test('cargo 门禁必须作用于整个 workspace', () => {
  const ci = readText(CI_FILE)
  const commands = collectRunCommands(ci)

  const cargoCommands = commands.filter((command) => command.startsWith('cargo '))
  assert.ok(cargoCommands.length > 0, 'ci.yml 里应至少有一条 cargo 命令')

  const clippy = cargoCommands.filter((command) => command.startsWith('cargo clippy'))
  assert.equal(clippy.length, 1, 'ci.yml 应恰好有一条 cargo clippy 命令')
  assert.ok(
    clippy[0].includes('--workspace'),
    `cargo clippy 必须带 --workspace，否则共享核心 crate 的 lint 不会跑：${clippy[0]}`
  )

  const test = cargoCommands.filter((command) => command.startsWith('cargo test'))
  assert.equal(test.length, 1, 'ci.yml 应恰好有一条 cargo test 命令')
  assert.ok(
    test[0].includes('--workspace'),
    `cargo test 必须带 --workspace，否则共享核心 crate 的测试（含黄金样本守护）不会跑：${test[0]}`
  )

  const fmt = cargoCommands.filter((command) => command.startsWith('cargo fmt'))
  assert.equal(fmt.length, 1, 'ci.yml 应恰好有一条 cargo fmt 命令')
  assert.ok(
    fmt[0].includes('--all'),
    `cargo fmt 必须带 --all，否则 workspace 其他成员的格式不检查：${fmt[0]}`
  )
})

test('pull_request 触发路径必须覆盖 workspace 相关文件', () => {
  const ci = readText(CI_FILE)

  // 取 pull_request 段的 paths 列表
  const prSection = ci.split(/^\s{2}pull_request:\s*$/m)[1]
  assert.ok(prSection, 'ci.yml 应有 pull_request 段')

  const pathsSection = prSection.split(/^\s{4}paths:\s*$/m)[1]
  assert.ok(pathsSection, 'ci.yml 的 pull_request 段应有 paths 过滤')

  // paths 列表到下一个同级键为止
  const pathEntries = pathsSection
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.startsWith('- '))
    .map((line) => line.slice(2).trim().replace(/^['"]|['"]$/g, ''))

  const required = ['crates/**', 'Cargo.toml', 'Cargo.lock', '.cargo/config.toml']
  for (const pattern of required) {
    assert.ok(
      pathEntries.includes(pattern),
      `pull_request.paths 必须包含 ${pattern}，否则只改这些文件的 PR 不会触发 CI（当前：${pathEntries.join(', ')}）`
    )
  }
})

test('其它 workflow 的 paths 过滤不得比 ci.yml 更窄', () => {
  const ci = readText(CI_FILE)
  const ciPaths = ci
    .split(/^\s{4}paths:\s*$/m)[1]
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.startsWith('- '))
    .map((line) => line.slice(2).trim().replace(/^['"]|['"]$/g, ''))

  const files = readdirSync(WORKFLOWS_DIR).filter((name) => name.endsWith('.yml'))

  for (const name of files) {
    if (name === 'ci.yml') continue
    const text = readText(resolve(WORKFLOWS_DIR, name))
    // 只看含 paths 过滤的 workflow
    if (!/^\s{4}paths:\s*$/m.test(text)) continue

    const otherPaths = text
      .split(/^\s{4}paths:\s*$/m)[1]
      .split('\n')
      .map((line) => line.trim())
      .filter((line) => line.startsWith('- '))
      .map((line) => line.slice(2).trim().replace(/^['"]|['"]$/g, ''))

    // 若该 workflow 用了 paths 过滤，它至少要能覆盖 workspace 相关改动，
    // 否则「只改共享核心」的 PR 在这个 workflow 里会被静默跳过。
    for (const pattern of ['crates/**', 'Cargo.toml', 'Cargo.lock']) {
      assert.ok(
        otherPaths.includes(pattern) || otherPaths.includes('**'),
        `${name} 的 paths 过滤漏了 ${pattern}，会比 ci.yml 更窄`
      )
    }
    assert.ok(
      ciPaths.length > 0 && otherPaths.length > 0,
      `${name} 的 paths 解析异常`
    )
  }
})
