import test from 'node:test'
import assert from 'node:assert/strict'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs/promises'
import { Writable } from 'node:stream'
import { gzipSync } from 'node:zlib'
import {
  buildDownloadUrls,
  buildFilename,
  buildGithubHeaders,
  buildMihomoDownloadUrls,
  buildMihomoFilename,
  buildTarAttempts,
  createProgressReporter,
  decompressGzip,
  downloadFile,
  findFileMatching,
  formatBytes,
  formatDuration,
  formatProgressLine,
  isMihomoExecutableName,
  isProgressEnabled,
  normalizeVersionTag,
  parseArgs,
  parseContentLength,
  parseKernelSelection,
  parseVersionFromReleaseHtml,
  parseVersionFromReleaseUrl,
  resolveRequestedTargets,
  windowsSystemTar
} from './fetch-kernel.mjs'

test('parseArgs 支持等号和值分离两种形式', () => {
  const args = parseArgs([
    '--platform',
    'windows',
    '--arch=amd64',
    '--skip-existing',
    '--out',
    'tmp/kernel'
  ])

  assert.deepEqual(args, {
    platform: 'windows',
    arch: 'amd64',
    'skip-existing': true,
    out: 'tmp/kernel'
  })
})

test('resolveRequestedTargets 支持主机目标和全量目标', () => {
  const hostTargets = resolveRequestedTargets({}, { platform: 'win32', arch: 'x64' })
  assert.equal(hostTargets.length, 1)
  assert.equal(hostTargets[0].platform, 'windows')
  assert.equal(hostTargets[0].arch, 'amd64')

  const allTargets = resolveRequestedTargets({ all: true }, { platform: 'linux', arch: 'x64' })
  // 目标矩阵共 5 个：windows/amd64、windows/arm64、linux/amd64、macos/arm64、macos/amd64
  // （新增 windows/arm64 时忘了同步这条断言，且该文件此前没接入 CI，故一直没人发现）
  assert.equal(allTargets.length, 5)
})

test('buildFilename 根据平台生成正确文件名', () => {
  assert.equal(buildFilename('windows', 'amd64', '1.12.0'), 'sing-box-1.12.0-windows-amd64.zip')
  assert.equal(buildFilename('macos', 'arm64', '1.12.0'), 'sing-box-1.12.0-darwin-arm64.tar.gz')
  assert.equal(buildFilename('linux', 'amd64', '1.12.0'), 'sing-box-1.12.0-linux-amd64.tar.gz')
})

test('buildDownloadUrls 返回镜像与原始下载地址', () => {
  const urls = buildDownloadUrls('1.12.0', 'sing-box-1.12.0-windows-amd64.zip')

  assert.equal(urls.length, 5)
  assert.equal(urls[0], 'https://gh-proxy.com/https://github.com/SagerNet/sing-box/releases/download/v1.12.0/sing-box-1.12.0-windows-amd64.zip')
  assert.ok(urls.some((url) => url.includes('ghproxy.net')))
  assert.ok(!urls.some((url) => url.includes('fastgit') || url.includes('fgit')))
  assert.equal(
    urls.at(-1),
    'https://github.com/SagerNet/sing-box/releases/download/v1.12.0/sing-box-1.12.0-windows-amd64.zip'
  )
})

test('parseKernelSelection 默认同时下载双内核并支持按内核筛选', () => {
  assert.deepEqual(parseKernelSelection(undefined), ['sing-box', 'mihomo'])
  assert.deepEqual(parseKernelSelection('all'), ['sing-box', 'mihomo'])
  assert.deepEqual(parseKernelSelection('sing-box'), ['sing-box'])
  assert.deepEqual(parseKernelSelection('Mihomo'), ['mihomo'])
  assert.deepEqual(parseKernelSelection('clash'), ['mihomo'])
  assert.throws(() => parseKernelSelection('foo'), /Unknown --kernel/)
})

test('buildMihomoFilename 生成各平台发布资产名', () => {
  assert.equal(buildMihomoFilename('windows', 'amd64', '1.19.36'), 'mihomo-windows-amd64-v1.19.36.zip')
  assert.equal(buildMihomoFilename('linux', 'amd64', '1.19.36'), 'mihomo-linux-amd64-v1.19.36.gz')
  assert.equal(buildMihomoFilename('macos', 'arm64', 'v1.19.36'), 'mihomo-darwin-arm64-v1.19.36.gz')
})

test('buildMihomoDownloadUrls 返回镜像与原始下载地址', () => {
  const urls = buildMihomoDownloadUrls(
    '1.19.36',
    'mihomo-windows-amd64-v1.19.36.zip'
  )

  assert.equal(urls.length, 5)
  assert.equal(urls[0], 'https://gh-proxy.com/https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-windows-amd64-v1.19.36.zip')
  assert.ok(urls.some((url) => url.includes('ghproxy.net')))
  assert.equal(
    urls.at(-1),
    'https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-windows-amd64-v1.19.36.zip'
  )
})

test('Mihomo 发布包内可执行文件名匹配 Windows 与 Unix 命名', () => {
  assert.equal(isMihomoExecutableName('mihomo-windows-amd64.exe', 'windows'), true)
  assert.equal(isMihomoExecutableName('mihomo.exe', 'windows'), true)
  assert.equal(isMihomoExecutableName('mihomo-windows-amd64.exe.old', 'windows'), false)
  assert.equal(isMihomoExecutableName('mihomo', 'linux'), true)
  assert.equal(isMihomoExecutableName('sing-box', 'linux'), false)
})

test('findFileMatching 递归按谓词匹配文件', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'find-file-matching-'))
  try {
    await fs.mkdir(path.join(root, 'nested'), { recursive: true })
    await fs.writeFile(path.join(root, 'nested', 'mihomo-windows-amd64.exe'), 'bin')
    const found = await findFileMatching(root, (name) => /^mihomo-.*\.exe$/.test(name))
    assert.equal(found, path.join(root, 'nested', 'mihomo-windows-amd64.exe'))
    assert.equal(await findFileMatching(root, (name) => name === 'missing'), null)
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
})

test('decompressGzip 可以还原单文件 Mihomo 发布包', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'decompress-gzip-'))
  const source = path.join(root, 'mihomo-linux-amd64-v1.19.36.gz')
  const destination = path.join(root, 'out', 'mihomo')
  const payload = Buffer.from('fake-mihomo-binary')
  try {
    await fs.writeFile(source, gzipSync(payload))
    await decompressGzip(source, destination)
    const actual = await fs.readFile(destination)
    assert.ok(actual.equals(payload))
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
})

test('版本辅助函数可以解析 tag、URL 和 HTML', () => {
  assert.equal(normalizeVersionTag(' v1.12.0 '), '1.12.0')
  assert.equal(normalizeVersionTag('1.12.0'), '1.12.0')
  assert.equal(normalizeVersionTag(''), null)

  assert.equal(
    parseVersionFromReleaseUrl('https://github.com/SagerNet/sing-box/releases/tag/v1.12.0'),
    '1.12.0'
  )
  assert.equal(parseVersionFromReleaseUrl('https://example.com/releases/latest'), null)

  assert.equal(
    parseVersionFromReleaseHtml('<a href="/SagerNet/sing-box/releases/tag/v1.12.1">release</a>'),
    '1.12.1'
  )
  assert.equal(
    parseVersionFromReleaseHtml(
      '<a href="/MetaCubeX/mihomo/releases/tag/v1.19.36">release</a>',
      'MetaCubeX/mihomo'
    ),
    '1.19.36'
  )
  assert.equal(parseVersionFromReleaseHtml('<html></html>'), null)
})

test('buildGithubHeaders 在存在 token 时附带认证头', () => {
  const original = process.env.SING_BOX_GITHUB_TOKEN
  process.env.SING_BOX_GITHUB_TOKEN = 'secret-token'

  try {
    const headers = buildGithubHeaders(true)
    assert.equal(headers.Authorization, 'Bearer secret-token')
    assert.equal(headers['X-GitHub-Api-Version'], '2022-11-28')
    assert.equal(headers.Accept, 'application/vnd.github+json')
  } finally {
    if (original === undefined) {
      delete process.env.SING_BOX_GITHUB_TOKEN
    } else {
      process.env.SING_BOX_GITHUB_TOKEN = original
    }
  }
})

test('buildTarAttempts 兜底走相对路径，绕开 MSYS 盘符冒号转换', () => {
  // Windows 上 Git Bash 自带的 GNU tar 会被 MSYS runtime 做参数转换：
  // "C:/..." 的冒号被转义成 "C\:/..."，tar 收到一个不存在的路径。
  // 兜底方案把工作目录设成归档所在目录、只传相对路径，天然不含盘符冒号。
  const workDir = path.join(os.tmpdir(), 'sing-box-abc')
  const archivePath = path.join(workDir, 'sing-box-1.14.4-linux-amd64.tar.gz')
  const outputDir = path.join(workDir, 'extract')

  const attempts = buildTarAttempts(['-xzf'], archivePath, outputDir)
  const fallback = attempts[attempts.length - 1]

  assert.equal(fallback.command, 'tar')
  assert.equal(fallback.cwd, workDir, '兜底调用应把工作目录设为归档所在目录')
  assert.ok(
    !fallback.args.some((arg) => path.isAbsolute(arg)),
    `兜底调用的参数不应含绝对路径: ${fallback.args.join(' ')}`
  )
  assert.ok(
    fallback.args.includes('sing-box-1.14.4-linux-amd64.tar.gz'),
    `兜底调用应传归档文件名: ${fallback.args.join(' ')}`
  )
  assert.equal(fallback.args[fallback.args.length - 1], 'extract')
})

test('buildTarAttempts 在 Windows 上优先使用系统自带 bsdtar', () => {
  // 系统自带的 tar.exe 是原生 Windows 程序，不经过 MSYS 路径转换，
  // 原生吃盘符路径（虽然不认 --force-local，但根本不需要）。
  const archivePath = path.join(os.tmpdir(), 'sb.tar.gz')
  const outputDir = path.join(os.tmpdir(), 'out')

  const attempts = buildTarAttempts(['-xzf'], archivePath, outputDir)

  // Windows 自带 bsdtar 不一定存在（Windows 10 1803 之前没有 tar.exe），
  // 没有时直接走通用兜底候选。
  if (process.platform !== 'win32' || windowsSystemTar() === null) {
    assert.equal(attempts[0].command, 'tar')
    return
  }

  assert.match(attempts[0].command, /tar\.exe$/i)
  assert.ok(
    attempts[0].args.includes(archivePath),
    `bsdtar 候选应直接使用原生归档路径: ${attempts[0].args.join(' ')}`
  )
})

test('formatBytes / formatDuration 输出人类可读数值', () => {
  assert.equal(formatBytes(0), '0 B')
  assert.equal(formatBytes(512), '512 B')
  assert.equal(formatBytes(1023), '1023 B')
  assert.equal(formatBytes(1024), '1.0 KB')
  assert.equal(formatBytes(1536), '1.5 KB')
  assert.equal(formatBytes(1024 * 1024 * 27.5), '27.5 MB')
  assert.equal(formatBytes(1024 * 1024 * 200), '200 MB')
  // KB 达到 1000 时进位到 MB，而不是显示成 1000 KB
  assert.equal(formatBytes(1024 * 1000), '1.0 MB')
  assert.equal(formatBytes(1024 * 1024), '1.0 MB')

  assert.equal(formatDuration(-1), '--')
  assert.equal(formatDuration(900), '1s')
  assert.equal(formatDuration(65_000), '1m05s')
  assert.equal(formatDuration(3 * 3600_000 + 10 * 60_000), '3h10m')
})

test('parseContentLength 缺失或非法时返回 null', () => {
  assert.equal(parseContentLength({ get: () => '1024' }), 1024)
  assert.equal(parseContentLength({ get: () => null }), null)
  assert.equal(parseContentLength({ get: () => 'abc' }), null)
  assert.equal(parseContentLength({ get: () => '0' }), null)
  assert.equal(parseContentLength(undefined), null)
})

test('formatProgressLine 在总量已知时给出百分比、进度条与 ETA', () => {
  const line = formatProgressLine({
    label: 'macos/amd64',
    received: 5 * 1024 * 1024,
    total: 10 * 1024 * 1024,
    speed: 1024 * 1024
  })

  assert.match(line, /\[macos\/amd64\]/)
  assert.match(line, /50\.0%/)
  assert.match(line, /5\.0 MB \/ 10\.0 MB/)
  assert.match(line, /1\.0 MB\/s/)
  assert.match(line, /ETA 5s/)
  assert.match(line, /\[[#-]{20}\]/, '应包含 20 格进度条')
  assert.ok(line.includes('#'.repeat(10)), '进度条应有一半被填充')
})

test('formatProgressLine 在总量未知时退化为字节数与速度', () => {
  const line = formatProgressLine({
    label: 'macos/amd64',
    received: 3 * 1024 * 1024,
    total: null,
    speed: 512 * 1024
  })

  assert.match(line, /3\.0 MB/)
  assert.ok(!line.includes('%'), '总量未知时不应显示百分比')
  assert.ok(!line.includes('ETA'), '总量未知时不应显示 ETA')
})

test('createProgressReporter 在 TTY 下原地刷新同一行', () => {
  const chunks = []
  const stream = new Writable({
    write(chunk, _encoding, callback) {
      chunks.push(chunk.toString())
      callback()
    }
  })

  const reporter = createProgressReporter({
    label: 'macos/amd64',
    stream,
    isTTY: true,
    throttleMs: 0
  })
  reporter.setTotal(1000)
  reporter.add(400)
  reporter.add(600)
  reporter.finish()

  const output = chunks.join('')
  assert.ok(output.includes('\r'), 'TTY 模式应使用回车原地刷新')
  assert.ok(output.endsWith('\n'), '结束后应换行')
  assert.match(output, /100\.0%/)
  // 结束前不应提前换行，否则进度条会占掉多行
  assert.equal(output.slice(0, output.lastIndexOf('\n')).includes('\n'), false)
})

test('createProgressReporter 在 TTY 下用空格擦掉上一帧的残留', () => {
  const chunks = []
  const stream = new Writable({
    write(chunk, _encoding, callback) {
      chunks.push(chunk.toString())
      callback()
    }
  })

  const reporter = createProgressReporter({ label: 'x', stream, isTTY: true, throttleMs: 0 })
  reporter.setTotal(1000)
  // 第一帧文本更长，第二帧更短：第二帧必须补空格，否则旧字符会残留在行尾
  reporter.add(900)
  reporter.add(1)
  reporter.finish()

  const frames = chunks.join('').split('\r').filter((item) => item.length > 0)
  assert.ok(frames.length >= 2, '应至少渲染两帧')
  assert.ok(
    frames[1].startsWith(frames[1].trimEnd()),
    '第二帧应补空格到与第一帧等宽'
  )
  assert.ok(
    frames[1].length >= frames[0].trimEnd().length,
    '第二帧补齐后不应短于第一帧，否则行尾会残留旧字符'
  )
})

test('createProgressReporter 在 TTY 下按 throttleMs 限流', () => {
  const chunks = []
  const stream = new Writable({
    write(chunk, _encoding, callback) {
      chunks.push(chunk.toString())
      callback()
    }
  })

  const reporter = createProgressReporter({ label: 'x', stream, isTTY: true, throttleMs: 10000 })
  reporter.setTotal(1000)
  reporter.add(100)
  reporter.add(200)
  reporter.finish()

  const output = chunks.join('')
  // 10000ms 的限流窗口内只应渲染首帧 + 结束帧
  assert.equal(output.split('\r').filter((item) => item.length > 0).length, 2)
})

test('createProgressReporter 在非 TTY 下输出普通日志行', () => {
  const chunks = []
  const stream = new Writable({
    write(chunk, _encoding, callback) {
      chunks.push(chunk.toString())
      callback()
    }
  })

  const reporter = createProgressReporter({
    label: 'macos/amd64',
    stream,
    isTTY: false,
    logIntervalMs: 0,
    logPercentStep: 10
  })
  reporter.setTotal(1000)
  reporter.add(500)
  reporter.add(500)
  reporter.finish()

  const output = chunks.join('')
  assert.ok(!output.includes('\r'), '非 TTY 模式不应使用回车控制符')
  const lines = output.trim().split('\n')
  assert.ok(lines.length >= 1)
  assert.match(lines.at(-1), /100\.0%/)
})

test('createProgressReporter 的 clear 会抹掉当前进度行', () => {
  const chunks = []
  const stream = new Writable({
    write(chunk, _encoding, callback) {
      chunks.push(chunk.toString())
      callback()
    }
  })

  const reporter = createProgressReporter({ label: 'macos/amd64', stream, isTTY: true })
  reporter.setTotal(1000)
  reporter.add(100)
  reporter.clear()

  const output = chunks.join('')
  assert.match(output, /\r\s+\r$/, 'clear 应写入空格擦除当前行')
})

test('isProgressEnabled 默认开启，可被参数或环境变量关闭', () => {
  assert.equal(isProgressEnabled({}, {}), true)
  assert.equal(isProgressEnabled({ 'no-progress': true }, {}), false)
  assert.equal(isProgressEnabled({}, { SING_BOX_NO_PROGRESS: '1' }), false)
  assert.equal(isProgressEnabled({}, { SING_BOX_NO_PROGRESS: 'true' }), false)
  assert.equal(isProgressEnabled({}, { SING_BOX_NO_PROGRESS: '0' }), true)
})

test('downloadFile 落盘内容正确，并把字节数逐块上报', async () => {
  const payload = Buffer.alloc(200 * 1024, 7)
  const server = http.createServer((req, res) => {
    res.writeHead(200, { 'content-length': String(payload.length) })
    res.end(payload)
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const { port } = server.address()

  const destination = path.join(os.tmpdir(), `sing-box-download-${process.pid}.bin`)
  try {
    let startedTotal = null
    let reported = 0
    await downloadFile(`http://127.0.0.1:${port}/kernel`, destination, {
      onStart: (total) => {
        startedTotal = total
      },
      onProgress: (delta) => {
        reported += delta
      }
    })

    assert.equal(startedTotal, payload.length, '应从响应头解析出总大小')
    assert.equal(reported, payload.length, '上报的字节数应与文件大小一致')
    const written = await fs.readFile(destination)
    assert.equal(written.length, payload.length)
    assert.ok(written.equals(payload), '落盘内容应与源数据完全一致')
  } finally {
    server.close()
    await fs.rm(destination, { force: true })
  }
})

test('downloadFile 在服务端不给 content-length 时按未知总量处理', async () => {
  const server = http.createServer((req, res) => {
    res.writeHead(200, { 'transfer-encoding': 'chunked' })
    res.write(Buffer.alloc(1024, 1))
    res.end(Buffer.alloc(1024, 2))
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const { port } = server.address()

  const destination = path.join(os.tmpdir(), `sing-box-download-chunked-${process.pid}.bin`)
  try {
    let startedTotal = 'unset'
    let reported = 0
    await downloadFile(`http://127.0.0.1:${port}/kernel`, destination, {
      onStart: (total) => {
        startedTotal = total
      },
      onProgress: (delta) => {
        reported += delta
      }
    })

    assert.equal(startedTotal, null, '拿不到 content-length 时总量应为 null')
    assert.equal(reported, 2048, '仍应完整上报已下载字节数')
    assert.equal((await fs.readFile(destination)).length, 2048)
  } finally {
    server.close()
    await fs.rm(destination, { force: true })
  }
})

test('downloadFile 在响应头超时时中止并抛错', async () => {
  const server = http.createServer((_req, _res) => {
    // 故意不返回响应头，模拟无响应的镜像源
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const { port } = server.address()

  const destination = path.join(os.tmpdir(), `sing-box-download-timeout-${process.pid}.bin`)
  try {
    await assert.rejects(
      () =>
        downloadFile(`http://127.0.0.1:${port}/kernel`, destination, {
          responseTimeoutMs: 80
        }),
      /响应超时/
    )
  } finally {
    server.close()
    await fs.rm(destination, { force: true })
  }
})

test('downloadFile 在响应头已返回但响应体停滞时中止', async () => {
  const server = http.createServer((_req, res) => {
    res.writeHead(200, { 'content-length': '1024' })
    res.flushHeaders()
    // 故意不写响应体也不结束，模拟先返回 200 后卡住的镜像
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const { port } = server.address()

  const destination = path.join(os.tmpdir(), `sing-box-download-stalled-${process.pid}.bin`)
  try {
    await assert.rejects(
      () =>
        downloadFile(`http://127.0.0.1:${port}/kernel`, destination, {
          idleTimeoutMs: 80
        }),
      /下载超时/
    )
  } finally {
    server.closeAllConnections?.()
    server.close()
    await fs.rm(destination, { force: true })
  }
})

test('downloadFile 在 HTTP 错误时抛错而不是静默写空文件', async () => {
  const server = http.createServer((req, res) => {
    res.writeHead(404)
    res.end('not found')
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const { port } = server.address()

  const destination = path.join(os.tmpdir(), `sing-box-download-404-${process.pid}.bin`)
  try {
    await assert.rejects(
      () => downloadFile(`http://127.0.0.1:${port}/kernel`, destination),
      /HTTP 404/
    )
  } finally {
    server.close()
    await fs.rm(destination, { force: true })
  }
})
