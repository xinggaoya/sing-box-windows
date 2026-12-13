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
 * ⚠️ 已实测过、必须一起守住的削弱手法（前两轮评审各找出几条）：
 * 1. 改根 `Cargo.toml` 的 `members` / `exclude` → `--workspace` 也只跑应用 crate。
 *    → 用 `cargo metadata` 读**实际生效的成员集合**（cargo 自己应用 glob + exclude），绕不过。
 * 2. 给 cargo 命令加 `--exclude` / `--no-run` / `-- --skip` → 断言里 `includes('--workspace')` 仍为真。
 * 3. 把命令挪进 `run: |` 多行块 → 只解析单行 `run:` 的守护完全看不见。
 *    → 命令采集必须支持 YAML 块标量。
 * 4. 去掉门禁开关（`cargo fmt` 的 `-- --check`、clippy 的 `-D warnings`）→ 命令照样退出 0。
 * 5. 用管道（`cargo test ... | tee log`）→ 退出码变成管道末端的状态。
 * 6. 给 cargo 步骤加 `continue-on-error: true` → 步骤失败不 fail job。
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const WORKFLOWS_DIR = resolve(ROOT, '.github/workflows')

const readText = (file) => readFileSync(file, 'utf8')

const CI_FILE = resolve(WORKFLOWS_DIR, 'ci.yml')
const WORKSPACE_MANIFEST = resolve(ROOT, 'Cargo.toml')

/** 共享核心 crate 与应用 crate 的包名（cargo 的真实包名，不是目录名）。 */
const REQUIRED_PACKAGES = ['singbox-core', 'singbox-api', 'sing-box-windows']

/**
 * 取 YAML 里所有 `run:` 承载的命令。
 *
 * 同时支持两种形态：
 * - 单行：`run: cargo test --workspace`
 * - 块标量：`run: |` / `run: >` + 后续缩进块（CI 文件里本来就有这种写法）
 *
 * 块标量里的多行会被拼成一条命令（按行连接），
 * 这样「把命令拆成多行」不会让命令从守护的视野里消失。
 */
/**
 * 剥掉 shell 行尾注释（`# …`）。
 *
 * 必须处理引号：`echo "a # b"` 里的 `#` 不是注释。
 * 不剥注释的话，`cargo test … # --workspace` 这种「把开关写进注释」
 * 的写法会骗过 `includes('--workspace')` 断言。
 */
function stripShellComment(line) {
  let quote = null
  for (let i = 0; i < line.length; i++) {
    const char = line[i]
    if (quote) {
      if (char === quote && line[i - 1] !== '\\') quote = null
      continue
    }
    if (char === '"' || char === "'") {
      quote = char
      continue
    }
    if (char === '#' && (i === 0 || /\s/.test(line[i - 1]))) {
      return line.slice(0, i)
    }
  }
  return line
}

function collectRunCommands(text) {
  const lines = text.split('\n')
  const commands = []

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    const trimmed = line.trim()
    if (!trimmed.startsWith('run:')) continue

    const afterRun = trimmed.slice('run:'.length).trim()

    // 块标量：run: |  /  |-  /  >  /  >-  以及带显式缩进指示符的 |2 / |+ / >2- 等
    if (/^[|>][0-9]*[-+]?$/.test(afterRun)) {
      const indent = line.length - line.trimStart().length
      const block = []
      let j = i + 1
      for (; j < lines.length; j++) {
        const candidate = lines[j]
        if (candidate.trim() === '') {
          block.push('')
          continue
        }
        const candidateIndent = candidate.length - candidate.trimStart().length
        if (candidateIndent <= indent) break
        block.push(candidate.trim())
      }
      i = j - 1
      const body = block.join(' ').trim()
      if (body) commands.push(body)
      continue
    }

    if (afterRun) commands.push(afterRun)
  }

  return commands
}

/**
 * 禁止「把测试跑起来但不执行」这类削弱手法。
 *
 * 这些参数都能让命令退出码为 0 却跳过真实用例：
 * - `--exclude <pkg>`：把共享核心整个排除
 * - `--no-run`：只编译不执行
 * - `-- --skip <name>` / `-- --ignored`：跳过指定用例 / 只跑被忽略的用例
 */
function assertNoWeakening(command) {
  // 词边界匹配：避免将来出现 `--skipped` 之类合法参数时被误伤
  // `--doc` / `--examples` 是 **target 过滤器**：加上它们 cargo 只跑 doctest / 示例目标，
  // 单元测试一个不跑而退出码仍是 0。
  const forbidden = ['--exclude', '--no-run', '--skip', '--ignored', '--doc', '--examples']
  for (const flag of forbidden) {
    const pattern = new RegExp(`(^|\\s)${flag}(\\s|=|$)`)
    assert.ok(
      !pattern.test(command),
      `cargo 门禁不允许削弱参数 \`${flag}\`（会让命令退出码为 0 却跳过真实用例）：${command}`,
    )
  }
  // `-- --skip` / `-- --ignored` 是传给测试二进制的那一段
  assert.ok(
    !/\s--\s+--(skip|ignored)\b/.test(command),
    `cargo 门禁不允许把 --skip / --ignored 透传给测试二进制：${command}`,
  )
  // 管道：退出码会变成管道末端的状态，测试挂了 CI 仍然绿
  assert.ok(
    !command.includes('|'),
    `cargo 门禁不允许用管道（退出码会变成管道末端的状态）：${command}`,
  )
  // shell 变量：$CARGO_ARGS 可以在运行时塞进 --exclude，静态看不到值。
  // CI 里的 cargo 命令不需要变量传参——需要就直接写出来。
  assert.ok(
    !/\$\{?[A-Za-z_]/.test(command),
    `cargo 门禁不允许用 shell 变量传参（变量值静态不可见，可能藏 --exclude）：${command}`,
  )
  // GitHub Actions 表达式：${{ env.X }} 同理
  assert.ok(
    !/\$\{\{/.test(command),
    `cargo 门禁不允许用 GitHub Actions 表达式传参（值静态不可见）：${command}`,
  )
  // 串联：&& / ; 会把多条命令拼成一条被整体判定——
  // `echo "cargo test --workspace" && cargo test <不带 --workspace>` 就能骗过开关检查。
  // CI 里的 cargo 命令不需要串联，需要就直接写出来。
  assert.ok(
    !command.includes('&&') && !command.includes(';'),
    `cargo 门禁不允许串联多条命令（会被当成一条整体判定）：${command}`,
  )
}

/**
 * 取 cargo 步骤所在的 YAML 片段，检查有没有 `continue-on-error: true`。
 *
 * ⚠️ 逐行扫描并跳过注释行——本仓库 ci.yml 的注释密度很高，
 * 写一句「这里不要加 continue-on-error: true」的说明不应该把 CI 卡红。
 */
function hasContinueOnError(text) {
  // 大小写不敏感 + 识别 `${{ … }}` 表达式：
  // YAML 的 `True` / `TRUE` 与 GitHub 的 `${{ true }}` 都是合法写法。
  const pattern = /continue-on-error:\s*(\$\{\{.*\}\}?|true)/i
  return text.split('\n').some((line) => {
    const trimmed = line.trim()
    if (trimmed.startsWith('#')) return false
    // 剥掉行尾注释后再找（`- name: xxx  # 别加 continue-on-error: true` 不该算）
    return pattern.test(stripShellComment(trimmed))
  })
}

/**
 * 检测 workflow 里有没有条件跳过（`if:`）。
 *
 * `if: false` / `if: ${{ false }}` / job 级的 `if: github.event_name == 'push'`
 * 都能让 cargo 步骤（或整个 job）不执行，而 CI 仍然是绿的。
 *
 * 本仓库的 CI 目前没有任何条件分支（所有 step 都无条件跑），
 * 因此「出现 `if:`」本身就值得拦一下——真需要条件时再显式放宽。
 */
function hasConditionalSkip(text) {
  return text.split('\n').some((line) => {
    const trimmed = line.trim()
    if (trimmed.startsWith('#')) return false
    // 去掉行尾注释后再找 `if:`（`- name: xxx  # 这里不要加 if: 条件` 不该算）
    const withoutComment = stripShellComment(trimmed)
    return /(^|\s)if\s*:/.test(withoutComment)
  })
}

test('cargo 门禁必须作用于整个 workspace', () => {
  const ci = readText(CI_FILE)
  const commands = collectRunCommands(ci)

  // ⚠️ 不能只看行首：`sh -c "cargo test …"`、`$CARGO_ARGS`、alias 等会让命令不以
  //    `cargo ` 开头而整条隐身。只要文本里出现 `cargo` 就当候选，逐条判定。
  const cargoCommands = commands.filter((command) => /(^|\s|["'`])cargo\s/.test(command))
  assert.ok(cargoCommands.length > 0, 'ci.yml 里应至少有一条 cargo 命令')

  // ⚠️ 逐条检查**所有**匹配的 cargo 命令，而不是只看第一条——
  //    否则第二条 cargo test 就可以悄悄去掉 --workspace。
  const clippy = cargoCommands.filter((command) => /(^|\s|["'`])cargo\s+clippy(\s|$)/.test(command))
  assert.ok(clippy.length >= 1, 'ci.yml 应至少有一条 cargo clippy 命令')
  for (const raw of clippy) {
    const command = stripShellComment(raw)
    assert.ok(
      /(^|\s)--workspace(\s|$|"|\)|'|")/.test(command),
      `cargo clippy 必须带 --workspace，否则共享核心 crate 的 lint 不会跑：${command}`,
    )
    assert.ok(
      /-D\s*warnings\b/.test(command),
      `cargo clippy 必须带 \`-D warnings\`，否则 lint 警告不再让 CI 失败：${command}`,
    )
    assertNoWeakening(command)
  }

  const tests = cargoCommands.filter((command) => /(^|\s|["'`])cargo\s+test(\s|$)/.test(command))
  assert.ok(tests.length >= 1, 'ci.yml 应至少有一条 cargo test 命令')
  for (const raw of tests) {
    const command = stripShellComment(raw)
    const isWorkspace = /(^|\s)--workspace(\s|$|"|\)|'|")/.test(command)
    if (!isWorkspace) {
      // 例外：针对**单个 crate** 且显式带 feature 的测试。
      // 有些用例在默认 feature 下根本不编译（例如移动端专用的原生 gRPC 传输，
      // 它的守护测试挂在 `grpc-native` feature 后面），必须单独跑一次。
      // 约束是：必须显式声明 feature，否则等于悄悄缩小了测试范围。
      assert.ok(
        /(^|\s)--features\s+\S+/.test(command),
        `cargo test 不带 --workspace 时必须显式指定 --features，否则测试范围被悄悄缩小：${command}`,
      )
      continue
    }
    assertNoWeakening(command)
  }

  const fmt = cargoCommands.filter((command) => /(^|\s|["'`])cargo\s+fmt(\s|$)/.test(command))
  assert.ok(fmt.length >= 1, 'ci.yml 应至少有一条 cargo fmt 命令')
  for (const raw of fmt) {
    const command = stripShellComment(raw)
    assert.ok(
      /(^|\s)--all(\s|$|"|\)|'|")/.test(command),
      `cargo fmt 必须带 --all，否则 workspace 其他成员的格式不检查：${command}`,
    )
    assert.ok(
      command.includes('--check'),
      `cargo fmt 必须带 \`-- --check\`，否则它会重写文件并永远退出 0：${command}`,
    )
  }

  assert.ok(
    !hasContinueOnError(ci),
    'ci.yml 里不应出现 `continue-on-error: true`——它会让失败的门禁不 fail job',
  )
  assert.ok(
    !hasConditionalSkip(ci),
    'ci.yml 里不应出现 `if:` 条件——本仓库的 CI 目前是全无条件分支。' +
      '新增 `if:` 会让 cargo 步骤（或整个 job）不执行，而 CI 仍然全绿；' +
      '确实需要条件分支时，请先删掉本条断言并在此处说明理由。',
  )
})

/**
 * 结果验证层本身必须存在。
 *
 * `scripts/verify-core-tests.mjs` 是「不看配置、直接验证共享核心的测试真的跑了」
 * 的最后一道防线。它要是被从 CI 里删掉、或从 npm scripts 里摘掉，
 * 整个结果验证层就静默消失——而本文件只能看见 CI 的配置，看不见「少了一层」。
 *
 * 所以这里显式守住它的两个落点。
 */
test('共享核心的结果验证层必须挂上', () => {
  const ci = readText(CI_FILE)
  const commands = collectRunCommands(ci)
  assert.ok(
    commands.some((command) => command.includes('scripts/verify-core-tests.mjs')),
    'ci.yml 里必须有一个 step 运行 `node scripts/verify-core-tests.mjs`——' +
      '它是「共享核心的测试真的跑了」的结果层面守护，删掉后 CI 会在核心测试没跑时仍然全绿',
  )

  const packageJson = JSON.parse(readText(resolve(ROOT, 'package.json')))
  const testScripts = packageJson.scripts?.['test:scripts'] || ''
  assert.ok(
    testScripts.includes('scripts/verify-core-tests.test.mjs'),
    `package.json 的 test:scripts 必须包含 scripts/verify-core-tests.test.mjs（当前：${testScripts}）`,
  )
})

test('workspace 成员必须覆盖共享核心与应用 crate', (t) => {
  // 用 cargo 自己解析成员集合：glob 与 exclude 都由 cargo 应用，字符串启发式绕不过
  let metadata
  try {
    metadata = JSON.parse(
      execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], {
        cwd: ROOT,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'ignore'],
      }),
    )
  } catch (error) {
    t.skip(`cargo metadata 不可用，跳过成员集合校验：${error.message}`)
    return
  }

  // `workspace_members` 是 Package ID（如 `path+file:///…#singbox-core@0.1.0`），
  // 需要经 `packages` 映射回包名。
  const memberIds = new Set(metadata.workspace_members || [])
  const memberNames = new Set()
  for (const pkg of metadata.packages || []) {
    if (memberIds.has(pkg.id)) memberNames.add(pkg.name)
  }
  assert.ok(
    memberNames.size > 0,
    `无法从 cargo metadata 解析 workspace 成员（workspace_members=${[...memberIds].join(', ')}）`,
  )

  for (const name of REQUIRED_PACKAGES) {
    assert.ok(
      memberNames.has(name),
      `workspace 实际成员必须包含 \`${name}\`（当前：${[...memberNames].join(', ')}）——` +
        '否则 cargo test --workspace 只跑部分 crate，共享核心的测试与黄金样本守护不会执行',
    )
  }

  // 静态兜底：`[workspace].exclude` 里不能排除掉共享核心
  const manifest = readText(WORKSPACE_MANIFEST)
  const workspaceSection = manifest.split(/^\[workspace\]\s*$/m)[1] || ''
  const excludeMatch = workspaceSection.match(/^\s*exclude\s*=\s*\[([^\]]*)\]/m)
  if (excludeMatch) {
    const excluded = excludeMatch[1]
      .split(',')
      .map((item) => item.trim().replace(/^['"]|['"]$/g, ''))
      .filter(Boolean)
    for (const name of REQUIRED_PACKAGES) {
      assert.ok(
        !excluded.includes(name) && !excluded.includes('crates/*'),
        `[workspace].exclude 不能排除 \`${name}\`（当前：${excluded.join(', ')}）`,
      )
    }
  }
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
    .map((line) =>
      line
        .slice(2)
        .trim()
        .replace(/^['"]|['"]$/g, ''),
    )

  const required = ['crates/**', 'Cargo.toml', 'Cargo.lock', '.cargo/config.toml']
  for (const pattern of required) {
    assert.ok(
      pathEntries.includes(pattern),
      `pull_request.paths 必须包含 ${pattern}，否则只改这些文件的 PR 不会触发 CI（当前：${pathEntries.join(', ')}）`,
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
    .map((line) =>
      line
        .slice(2)
        .trim()
        .replace(/^['"]|['"]$/g, ''),
    )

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
      .map((line) =>
        line
          .slice(2)
          .trim()
          .replace(/^['"]|['"]$/g, ''),
      )

    // 若该 workflow 用了 paths 过滤，它至少要能覆盖 workspace 相关改动，
    // 否则「只改共享核心」的 PR 在这个 workflow 里会被静默跳过。
    for (const pattern of ['crates/**', 'Cargo.toml', 'Cargo.lock']) {
      assert.ok(
        otherPaths.includes(pattern) || otherPaths.includes('**'),
        `${name} 的 paths 过滤漏了 ${pattern}，会比 ci.yml 更窄`,
      )
    }
    assert.ok(ciPaths.length > 0 && otherPaths.length > 0, `${name} 的 paths 解析异常`)
  }
})

test('CI 必须检查 Android target 的编译', () => {
  // 移动端专属的 Rust 代码**只在 Android target 下编译**——
  // 桌面 CI 跑 --workspace 时 `cfg(not(desktop))` 分支根本不参与编译。
  //
  // 真实踩过：插件调用异步化后漏了 await，桌面测试全绿，
  // Android 构建直接失败。这条门禁就是为了防住这类「只有移动端会炸」的改动。
  const ci = readText(CI_FILE)

  assert.ok(
    /cargo\s+ndk[\s\S]{0,120}?check/.test(ci),
    'ci.yml 应有 cargo ndk check 步骤（Android target 编译门禁）',
  )
  assert.ok(
    /rustup\s+target\s+add\s+aarch64-linux-android/.test(ci),
    'ci.yml 应安装 aarch64-linux-android target',
  )
})

test('Android 编译门禁必须覆盖整个 workspace', () => {
  const ci = readText(CI_FILE)
  // 注意命令形如 `cargo ndk -t arm64-v8a check ...`——
  // `ndk` 与 `check` 之间还有参数，不能用 `cargo\s+ndk\s+check` 匹配。
  const ndkLines = collectRunCommands(ci).filter((command) =>
    /cargo\s+ndk[^\n]*check/.test(command),
  )
  assert.ok(ndkLines.length >= 1, 'ci.yml 应至少有一条 cargo ndk check 命令')

  for (const raw of ndkLines) {
    const command = stripShellComment(raw)
    assert.ok(
      /--workspace(\s|$)/.test(command),
      `cargo ndk check 必须带 --workspace，否则共享核心 crate 不会被检查：${command}`,
    )
  }
})
