/**
 * CI 工作区守护测试。
 *
 * 背景：仓库现在是 Cargo workspace（根 `Cargo.toml`），成员为
 * `crates/singbox-core`、`crates/singbox-api`、`src-tauri`。
 * 当 `--manifest-path` 指向**某个成员包**时，cargo 的包选择默认就是那个包——
 * 所以 `cargo test --manifest-path src-tauri/Cargo.toml`（不带 `--workspace`）
 * **只跑应用 crate**，共享核心的测试（含 3 个配置黄金样本守护）
 * 在 CI 里一次都不会执行，而 CI 仍是绿的。
 *
 * 这类「门禁形同虚设」的回归必须由测试守住，不能靠人记得加参数。
 *
 * ⚠️ 已实测过、必须一起守住的削弱手法：
 * 1. 把根 `Cargo.toml` 的 `members` 改成只剩 `src-tauri` → `--workspace` 也只跑应用 crate；
 * 2. 给 cargo 命令加 `--exclude` / `--no-run` / `-- --skip` → 断言里 `includes('--workspace')` 仍为真。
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
const WORKSPACE_MANIFEST = resolve(ROOT, 'Cargo.toml')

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

  // ⚠️ 逐条检查**所有**匹配的 cargo 命令，而不是只看第一条——
  //    否则第二条 cargo test 就可以悄悄去掉 --workspace。
  const clippy = cargoCommands.filter((command) => command.startsWith('cargo clippy'))
  assert.ok(clippy.length >= 1, 'ci.yml 应至少有一条 cargo clippy 命令')
  for (const command of clippy) {
    assert.ok(
      command.includes('--workspace'),
      `cargo clippy 必须带 --workspace，否则共享核心 crate 的 lint 不会跑：${command}`
    )
    assertNoWeakening(command)
  }

  const tests = cargoCommands.filter((command) => command.startsWith('cargo test'))
  assert.ok(tests.length >= 1, 'ci.yml 应至少有一条 cargo test 命令')
  for (const command of tests) {
    assert.ok(
      command.includes('--workspace'),
      `cargo test 必须带 --workspace，否则共享核心 crate 的测试（含黄金样本守护）不会跑：${command}`
    )
    assertNoWeakening(command)
  }

  const fmt = cargoCommands.filter((command) => command.startsWith('cargo fmt'))
  assert.ok(fmt.length >= 1, 'ci.yml 应至少有一条 cargo fmt 命令')
  for (const command of fmt) {
    assert.ok(
      command.includes('--all'),
      `cargo fmt 必须带 --all，否则 workspace 其他成员的格式不检查：${command}`
    )
  }
})

/**
 * 禁止「把测试跑起来但不执行」这类削弱手法。
 *
 * 这些参数都能让命令退出码为 0 却跳过真实用例：
 * - `--exclude <pkg>`：把共享核心整个排除
 * - `--no-run`：只编译不执行
 * - `-- --skip <name>` / `-- --ignored`：跳过指定用例 / 只跑被忽略的用例
 */
function assertNoWeakening(command) {
  const forbidden = [
    '--exclude',
    '--no-run',
    '--skip',
    '--ignored',
    '--test-threads=1 --no',
  ]
  for (const flag of forbidden) {
    assert.ok(
      !command.includes(flag),
      `cargo 门禁不允许削弱参数 \`${flag}\`（会让命令退出码为 0 却跳过真实用例）：${command}`
    )
  }
  // `-- --skip` / `-- --ignored` 是传给测试二进制的那一段
  assert.ok(
    !/\s--\s+--(skip|ignored)/.test(command),
    `cargo 门禁不允许把 --skip / --ignored 透传给测试二进制：${command}`
  )
}

test('workspace 成员必须覆盖共享核心与应用 crate', () => {
  const manifest = readText(WORKSPACE_MANIFEST)

  const membersSection = manifest.split(/^\[workspace\]\s*$/m)[1]
  assert.ok(membersSection, '根 Cargo.toml 应有 [workspace] 段')

  const members = []
  for (const line of membersSection.split('\n')) {
    const match = line.match(/^\s*members\s*=\s*\[(.*)\]\s*$/)
    if (!match) {
      // 数组跨行时逐行收集
      const item = line.match(/^\s*"(.*)"\s*,?\s*$/)
      if (item) members.push(item[1])
      continue
    }
    for (const item of match[1].split(',')) {
      const trimmed = item.trim().replace(/^['"]|['"]$/g, '')
      if (trimmed) members.push(trimmed)
    }
  }

  assert.ok(members.length > 0, '根 Cargo.toml 的 [workspace].members 不应为空')

  // `crates/*` 覆盖两个共享 crate；`src-tauri` 是应用 crate
  const coversCrates = members.some(
    (member) => member === 'crates/*' || member.startsWith('crates/')
  )
  assert.ok(
    coversCrates,
    `workspace members 必须包含 crates/* （当前：${members.join(', ')}）——` +
      '否则 crates/singbox-core 与 crates/singbox-api 不在 workspace 里，' +
      'cargo test --workspace 只跑应用 crate，共享核心的测试与黄金样本守护一次都不执行'
  )
  assert.ok(
    members.includes('src-tauri') || members.includes('src-tauri/*'),
    `workspace members 必须包含 src-tauri（当前：${members.join(', ')}）`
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
