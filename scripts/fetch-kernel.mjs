#!/usr/bin/env node
import fs from 'node:fs'
import fsPromises from 'node:fs/promises'
import path from 'node:path'
import os from 'node:os'
import { spawn } from 'node:child_process'
import { pipeline } from 'node:stream/promises'
import { Readable, Transform } from 'node:stream'
import { createGunzip } from 'node:zlib'
import { pathToFileURL } from 'node:url'
import {
  getAllKernelTargets,
  normalizeArch,
  normalizePlatform,
  resolveKernelTarget
} from './kernel-targets.mjs'

export async function main(rawArgs = process.argv.slice(2)) {
  const args = parseArgs(rawArgs)
  if (args.help) {
    printHelp()
    return 0
  }

  let kernels
  try {
    kernels = parseKernelSelection(args.kernel)
  } catch (error) {
    console.error(error?.message ?? String(error))
    return 1
  }

  const baseDir = args.out
    ? path.resolve(args.out)
    : path.resolve('src-tauri', 'resources', 'kernel')
  let resolvedVersion = args.version ?? null
  let resolvedMihomoVersion = args['mihomo-version'] ?? args.mihomoVersion ?? null
  const skipExisting = Boolean(args['skip-existing'] || args.skipExisting)
  const force = Boolean(args.force)
  const progress = isProgressEnabled(args)
  const targets = resolveRequestedTargets(args)

  if (targets.length === 0) {
    console.error('Unsupported platform/arch. Use --platform and --arch.')
    return 1
  }

  const errors = []
  for (const target of targets) {
    if (kernels.includes('sing-box')) {
      try {
        await fetchKernel(target, resolvedVersion, baseDir, {
          skipExisting,
          force,
          progress,
          getVersion: async () => {
            if (!resolvedVersion) {
              // --track 必须透传给版本解析,否则 oldstable/beta/testing 永远解析成 stable
              resolvedVersion = await getLatestVersion({ track: args.track })
            }
            return resolvedVersion
          }
        })
      } catch (error) {
        errors.push(error)
      }
    }

    if (kernels.includes('mihomo')) {
      try {
        await fetchMihomoKernel(target, resolvedMihomoVersion, baseDir, {
          skipExisting,
          force,
          progress,
          getVersion: async () => {
            if (!resolvedMihomoVersion) {
              resolvedMihomoVersion = await getLatestMihomoVersion()
            }
            return resolvedMihomoVersion
          }
        })
      } catch (error) {
        errors.push(error)
      }
    }
  }

  if (errors.length > 0) {
    // 逐条打印失败原因：只报"Failed: N target(s)"的话，调用方根本看不出是下载失败
    // 还是解压失败（尤其是解压失败时 tar 的报错被吞掉了）。
    errors.forEach((error) => {
      console.error(`[error] ${error?.message ?? error}`)
    })
    console.error(`Failed: ${errors.length} target(s).`)
    return 1
  }

  return 0
}

export function parseArgs(rawArgs) {
  const result = {}
  for (let i = 0; i < rawArgs.length; i += 1) {
    const token = rawArgs[i]
    if (token.startsWith('--')) {
      const [key, value] = token.slice(2).split('=')
      if (value !== undefined) {
        result[key] = value
      } else if (rawArgs[i + 1] && !rawArgs[i + 1].startsWith('--')) {
        result[key] = rawArgs[i + 1]
        i += 1
      } else {
        result[key] = true
      }
    }
  }
  return result
}

export function resolveRequestedTargets(
  args,
  host = { platform: process.platform, arch: process.arch }
) {
  const isAll = args.all || args.platform === 'all'
  if (isAll) {
    return getAllKernelTargets()
  }
  return [
    resolveKernelTarget(
      normalizePlatform(args.platform ?? host.platform),
      normalizeArch(args.arch ?? host.arch)
    )
  ].filter(Boolean)
}

export function printHelp() {
  console.log(`Usage:
  node scripts/fetch-kernel.mjs [--all] [--platform windows|linux|macos] [--arch amd64|arm64|386|armv5] [--kernel sing-box|mihomo|all] [--version x.y.z] [--mihomo-version x.y.z] [--track stable|oldstable|beta|testing] [--out path] [--skip-existing] [--force] [--no-progress]

说明：
  --kernel 默认 all（同时下载 sing-box 与 Mihomo 到各自资源文件）；发布与开发构建需要两者随包。
  --version 指定 sing-box 版本，--mihomo-version 指定 Mihomo 版本；省略时拉取各自最新稳定版。

Examples:
  node scripts/fetch-kernel.mjs --platform windows --arch amd64
  node scripts/fetch-kernel.mjs --all
  node scripts/fetch-kernel.mjs --platform macos --arch arm64 --version 1.14.4 --kernel sing-box
  node scripts/fetch-kernel.mjs --platform windows --arch amd64 --kernel mihomo --mihomo-version 1.19.36
  node scripts/fetch-kernel.mjs --all --skip-existing
  node scripts/fetch-kernel.mjs --all --track oldstable   # 上一稳定版（适合兼容性回退）
  node scripts/fetch-kernel.mjs --all --track beta        # 预发版
  node scripts/fetch-kernel.mjs --no-progress             # 关闭下载进度显示
`)
}

/** 解析 --kernel：默认 all，兼容 singbox / clash 等别名。 */
export function parseKernelSelection(raw) {
  const value = String(raw ?? 'all')
    .trim()
    .toLowerCase()
  if (value === '' || value === 'all') {
    return ['sing-box', 'mihomo']
  }
  if (value === 'sing-box' || value === 'singbox' || value === 'sing') {
    return ['sing-box']
  }
  if (value === 'mihomo' || value === 'clash' || value === 'clash-meta') {
    return ['mihomo']
  }
  throw new Error(`Unknown --kernel '${raw}'. Supported: sing-box | mihomo | all`)
}

/**
 * 进度显示开关：默认开启。
 * `--no-progress` 或环境变量 `SING_BOX_NO_PROGRESS=1` 可关闭（CI 里想保持日志干净时用）。
 */
export function isProgressEnabled(args = {}, env = process.env) {
  if (args['no-progress'] || args.noProgress) {
    return false
  }
  const flag = String(env.SING_BOX_NO_PROGRESS ?? '').trim().toLowerCase()
  return !(flag === '1' || flag === 'true' || flag === 'yes')
}

export function buildFilename(platformName, archName, versionName) {
  if (platformName === 'windows') {
    return `sing-box-${versionName}-windows-${archName}.zip`
  }
  if (platformName === 'macos') {
    return `sing-box-${versionName}-darwin-${archName}.tar.gz`
  }
  return `sing-box-${versionName}-linux-${archName}.tar.gz`
}

export function buildDownloadUrls(versionName, filenameName) {
  const base = `https://github.com/SagerNet/sing-box/releases/download/v${versionName}/${filenameName}`
  return [
    `https://gh-proxy.com/${base}`,
    `https://v6.gh-proxy.com/${base}`,
    `https://ghfast.top/${base}`,
    `https://ghproxy.net/${base}`,
    base
  ]
}

export function buildMihomoFilename(platformName, archName, versionName) {
  const version = String(versionName).trim().replace(/^v/i, '')
  if (platformName === 'windows') {
    return `mihomo-windows-${archName}-v${version}.zip`
  }
  if (platformName === 'macos') {
    return `mihomo-darwin-${archName}-v${version}.gz`
  }
  return `mihomo-linux-${archName}-v${version}.gz`
}

export function buildMihomoDownloadUrls(versionName, filenameName) {
  const version = String(versionName).trim().replace(/^v/i, '')
  const base = `https://github.com/MetaCubeX/mihomo/releases/download/v${version}/${filenameName}`
  return [
    `https://gh-proxy.com/${base}`,
    `https://v6.gh-proxy.com/${base}`,
    `https://ghfast.top/${base}`,
    `https://ghproxy.net/${base}`,
    base
  ]
}

/** 判断压缩包内文件名是否为 Mihomo 可执行文件（Windows 发布包内为 mihomo-windows-<arch>.exe）。 */
export function isMihomoExecutableName(fileName, platformName = 'windows') {
  const lower = String(fileName ?? '').toLowerCase()
  if (platformName === 'windows') {
    return /^mihomo(?:-.*)?\.exe$/.test(lower)
  }
  return lower === 'mihomo' || /^mihomo-[a-z0-9_-]+$/.test(lower)
}

export async function fetchKernel(target, version, kernelBaseDir, options = {}) {
  const targetDir = path.join(kernelBaseDir, target.platform, target.arch)
  const targetExecutable = path.join(targetDir, target.executable)
  const versionPath = path.join(targetDir, 'version.txt')

  await fsPromises.mkdir(targetDir, { recursive: true })

  if (
    options.skipExisting &&
    !options.force &&
    fs.existsSync(targetExecutable) &&
    fs.existsSync(versionPath)
  ) {
    console.log(`[${target.platform}/${target.arch}] Exists, skipping download.`)
    return
  }

  const resolvedTargetVersion = version ?? (await options.getVersion?.())
  if (!resolvedTargetVersion) {
    throw new Error(`[${target.platform}/${target.arch}] Missing version info.`)
  }

  const filename = buildFilename(target.platform, target.arch, resolvedTargetVersion)
  const downloadUrls = buildDownloadUrls(resolvedTargetVersion, filename)
  const tempDir = await fsPromises.mkdtemp(path.join(os.tmpdir(), 'sing-box-'))
  const archivePath = path.join(tempDir, filename)
  const extractDir = path.join(tempDir, 'extract')
  await fsPromises.mkdir(extractDir, { recursive: true })

  let downloaded = false
  for (const url of downloadUrls) {
    const reporter =
      options.progress === false
        ? null
        : createProgressReporter({ label: `${target.platform}/${target.arch}` })
    try {
      console.log(`[${target.platform}/${target.arch}] Downloading: ${url}`)
      await downloadFile(
        url,
        archivePath,
        reporter
          ? {
              onStart: (total) => reporter.setTotal(total),
              onProgress: (delta) => reporter.add(delta)
            }
          : {}
      )
      reporter?.finish()
      downloaded = true
      break
    } catch (error) {
      // 失败时先抹掉进度行，否则报错日志会跟在进度条尾巴后面
      reporter?.clear()
      console.warn(
        `[${target.platform}/${target.arch}] Download failed: ${error?.message ?? error}`
      )
    }
  }

  if (!downloaded) {
    await cleanupTemp(tempDir)
    throw new Error(`[${target.platform}/${target.arch}] All download sources failed.`)
  }

  await extractArchive(archivePath, extractDir)
  const foundExecutable = await findFile(extractDir, path.basename(targetExecutable))

  if (!foundExecutable) {
    await cleanupTemp(tempDir)
    throw new Error(`[${target.platform}/${target.arch}] Executable not found in archive.`)
  }

  await fsPromises.copyFile(foundExecutable, targetExecutable)
  if (target.platform !== 'windows') {
    await fsPromises.chmod(targetExecutable, 0o755)
  }

  await fsPromises.writeFile(versionPath, `${resolvedTargetVersion}\n`, 'utf8')

  await cleanupTemp(tempDir)
  console.log(`[${target.platform}/${target.arch}] Saved: ${targetExecutable}`)
}

export async function fetchMihomoKernel(target, version, kernelBaseDir, options = {}) {
  const targetDir = path.join(kernelBaseDir, target.platform, target.arch)
  const executableName =
    target.mihomoExecutable ?? (target.platform === 'windows' ? 'mihomo.exe' : 'mihomo')
  const targetExecutable = path.join(targetDir, executableName)
  const versionPath = path.join(targetDir, 'mihomo-version.txt')
  const label = `mihomo ${target.platform}/${target.arch}`

  await fsPromises.mkdir(targetDir, { recursive: true })

  if (
    options.skipExisting &&
    !options.force &&
    fs.existsSync(targetExecutable) &&
    fs.existsSync(versionPath)
  ) {
    console.log(`[${label}] Exists, skipping download.`)
    return
  }

  const resolvedTargetVersion = version ?? (await options.getVersion?.())
  if (!resolvedTargetVersion) {
    throw new Error(`[${label}] Missing version info.`)
  }

  const filename = buildMihomoFilename(
    target.platform,
    target.arch,
    resolvedTargetVersion
  )
  const downloadUrls = buildMihomoDownloadUrls(resolvedTargetVersion, filename)
  const tempDir = await fsPromises.mkdtemp(path.join(os.tmpdir(), 'mihomo-'))
  const archivePath = path.join(tempDir, filename)
  const extractDir = path.join(tempDir, 'extract')
  await fsPromises.mkdir(extractDir, { recursive: true })

  let downloaded = false
  for (const url of downloadUrls) {
    const reporter =
      options.progress === false ? null : createProgressReporter({ label })
    try {
      console.log(`[${label}] Downloading: ${url}`)
      await downloadFile(
        url,
        archivePath,
        reporter
          ? {
              onStart: (total) => reporter.setTotal(total),
              onProgress: (delta) => reporter.add(delta)
            }
          : {}
      )
      reporter?.finish()
      downloaded = true
      break
    } catch (error) {
      reporter?.clear()
      console.warn(`[${label}] Download failed: ${error?.message ?? error}`)
    }
  }

  if (!downloaded) {
    await cleanupTemp(tempDir)
    throw new Error(`[${label}] All download sources failed.`)
  }

  let foundExecutable = null
  if (filename.endsWith('.gz') && !filename.endsWith('.tar.gz')) {
    foundExecutable = path.join(extractDir, executableName)
    await decompressGzip(archivePath, foundExecutable)
  } else {
    await extractArchive(archivePath, extractDir)
    foundExecutable = await findFile(extractDir, executableName)
    if (!foundExecutable) {
      foundExecutable = await findFileMatching(extractDir, (name) =>
        isMihomoExecutableName(name, target.platform)
      )
    }
  }

  if (!foundExecutable) {
    await cleanupTemp(tempDir)
    throw new Error(`[${label}] Executable not found in archive.`)
  }

  await fsPromises.copyFile(foundExecutable, targetExecutable)
  if (target.platform !== 'windows') {
    await fsPromises.chmod(targetExecutable, 0o755)
  }

  await fsPromises.writeFile(versionPath, `${resolvedTargetVersion}\n`, 'utf8')

  await cleanupTemp(tempDir)
  console.log(`[${label}] Saved: ${targetExecutable}`)
}

export async function getLatestVersion(options = {}) {
  // sing-box 1.14 起 Linux/Docker 有 4 个发布轨：
  // - stable：当前稳定版（默认），走 `releases/latest`
  // - oldstable：上一稳定版（兼容性回退）
  // - beta：稳定预发版
  // - testing：testing 分支
  const track = String(options.track ?? 'stable').toLowerCase();
  if (!['stable', 'oldstable', 'beta', 'testing'].includes(track)) {
    throw new Error(
      `Unknown --track '${track}'. Supported: stable | oldstable | beta | testing`
    );
  }
  const includePrerelease = track === 'beta' || track === 'testing';

  // oldstable/beta/testing：拉取 releases 列表后本地筛选
  // stable：直接走 `releases/latest`
  if (track === 'stable') {
    return await getLatestFromEndpoint('https://api.github.com/repos/SagerNet/sing-box/releases/latest');
  }

  return await getLatestFromReleases(includePrerelease, track);
}

export async function getLatestMihomoVersion() {
  return await getLatestFromEndpoint(
    'https://api.github.com/repos/MetaCubeX/mihomo/releases/latest',
    { repository: 'MetaCubeX/mihomo', label: 'mihomo' }
  );
}

async function getLatestFromEndpoint(url, options = {}) {
  const repository = options.repository ?? 'SagerNet/sing-box';
  const label = options.label ?? 'track';
  const apiSources = [
    { url, withAuth: true },
    {
      url: `https://v6.gh-proxy.com/${url}`,
      withAuth: false
    },
    {
      url: `https://gh-proxy.com/${url}`,
      withAuth: false
    },
    {
      url: `https://ghfast.top/${url}`,
      withAuth: false
    }
  ];

  for (const source of apiSources) {
    try {
      const res = await fetch(source.url, {
        headers: buildGithubHeaders(source.withAuth),
        redirect: 'follow'
      });
      if (!res.ok) {
        throw new Error(`HTTP ${res.status}`);
      }
      const data = await res.json();
      const version = normalizeVersionTag(data?.tag_name);
      if (version) {
        console.log(`[${label}] resolved version ${version} from ${source.url}`);
        return version;
      }
    } catch (error) {
      console.warn(`Latest version fetch failed: ${error?.message ?? error}`);
    }
  }

  // Fallback to release page scraping
  return await scrapeLatestFromReleasePage({ repository, label });
}

async function getLatestFromReleases(includePrerelease, track) {
  const apiSources = [
    {
      url: 'https://api.github.com/repos/SagerNet/sing-box/releases?per_page=100',
      withAuth: true
    },
    {
      url: 'https://v6.gh-proxy.com/https://api.github.com/repos/SagerNet/sing-box/releases?per_page=100',
      withAuth: false
    },
    {
      url: 'https://gh-proxy.com/https://api.github.com/repos/SagerNet/sing-box/releases?per_page=100',
      withAuth: false
    },
    {
      url: 'https://ghfast.top/https://api.github.com/repos/SagerNet/sing-box/releases?per_page=100',
      withAuth: false
    }
  ];

  for (const source of apiSources) {
    try {
      const res = await fetch(source.url, {
        headers: buildGithubHeaders(source.withAuth),
        redirect: 'follow'
      });
      if (!res.ok) {
        throw new Error(`HTTP ${res.status}`);
      }
      const releases = await res.json();
      if (!Array.isArray(releases) || releases.length === 0) {
        throw new Error('empty releases list');
      }
      const version = selectVersionFromReleases(releases, track, includePrerelease);
      if (version) {
        console.log(`[track=${track}] resolved version ${version} from ${source.url}`);
        return version;
      }
    } catch (error) {
      console.warn(`Releases list fetch failed: ${error?.message ?? error}`);
    }
  }

  throw new Error(
    `Unable to fetch releases list for track=${track}. If running in CI, set SING_BOX_GITHUB_TOKEN for higher API rate limits.`
  );
}

/// 从按版本号降序排序后的 releases 数组里按 track 选一个版本。
/// - stable：第一个 stable release
/// - oldstable：找版本号第二大的 stable（major.minor 不同的最大 stable）
/// - beta：第一个 prerelease
/// - testing：第一个 prerelease（beta/testing 共用 same channel）
///
/// 排序必须用版本号本身而不是 published_at：老版本的补丁（如 1.13.x 的后发补丁）
/// 发布时间可能晚于新 major 的首个版本,按时间排序会把 oldstable 识别错。
function parseVersionParts(tag) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-([\w.]+))?$/.exec(String(tag ?? '').trim());
  if (!m) {
    return null;
  }
  return { major: Number(m[1]), minor: Number(m[2]), patch: Number(m[3]), pre: m[4] ?? null };
}

/// 版本号降序比较（semver 语义:prerelease 低于同版本号的正式版）
function compareVersionTagsDesc(a, b) {
  const va = parseVersionParts(a?.tag_name);
  const vb = parseVersionParts(b?.tag_name);
  if (!va && !vb) return 0;
  if (!va) return 1;
  if (!vb) return -1;
  for (const key of ['major', 'minor', 'patch']) {
    if (va[key] !== vb[key]) return vb[key] - va[key];
  }
  if (va.pre && vb.pre) return vb.pre.localeCompare(va.pre);
  if (va.pre) return 1;
  if (vb.pre) return -1;
  return 0;
}

function selectVersionFromReleases(releases, track, includePrerelease) {
  const sorted = [...releases].sort(compareVersionTagsDesc);

  if (track === 'stable') {
    const found = sorted.find((r) => !r.prerelease);
    return found ? normalizeVersionTag(found.tag_name) : null;
  }

  if (track === 'oldstable') {
    // 1) 找最新的 major.minor 组（>= 1.14.x）
    // 2) 再找它前一个 major.minor 的最新 stable
    const stableReleases = sorted.filter((r) => !r.prerelease);
    if (stableReleases.length < 2) {
      // 兜底：只有一个 stable 时直接用
      return stableReleases[0] ? normalizeVersionTag(stableReleases[0].tag_name) : null;
    }
    const newest = normalizeVersionTag(stableReleases[0].tag_name);
    const newestMajorMinor = newest?.split('.').slice(0, 2).join('.');
    const olderMajorMinorReleases = stableReleases
      .map((r) => ({ release: r, version: normalizeVersionTag(r.tag_name) }))
      .filter(({ version }) => {
        const mm = version?.split('.').slice(0, 2).join('.');
        return mm && mm !== newestMajorMinor;
      });
    if (olderMajorMinorReleases.length === 0) {
      return newest;
    }
    return olderMajorMinorReleases[0].version;
  }

  if (track === 'beta' || track === 'testing') {
    if (!includePrerelease) {
      return null;
    }
    const found = sorted.find((r) => r.prerelease);
    return found ? normalizeVersionTag(found.tag_name) : null;
  }

  return null;
}

async function scrapeLatestFromReleasePage(options = {}) {
  const repository = options.repository ?? 'SagerNet/sing-box';
  const label = options.label ?? 'track';
  const page = `https://github.com/${repository}/releases/latest`;
  const releasePageSources = [
    page,
    `https://v6.gh-proxy.com/${page}`,
    `https://gh-proxy.com/${page}`,
    `https://ghfast.top/${page}`
  ];

  for (const url of releasePageSources) {
    try {
      const res = await fetch(url, {
        headers: buildGithubHeaders(false),
        redirect: 'follow'
      });
      if (!res.ok) {
        throw new Error(`HTTP ${res.status}`);
      }
      const fromFinalUrl = parseVersionFromReleaseUrl(res.url);
      if (fromFinalUrl) {
        return fromFinalUrl;
      }
      const html = await res.text();
      const fromHtml = parseVersionFromReleaseHtml(html, repository);
      if (fromHtml) {
        return fromHtml;
      }
    } catch (error) {
      console.warn(`Latest release page fetch failed (${label}): ${error?.message ?? error}`);
    }
  }

  throw new Error(`Unable to fetch latest version for ${repository} (fallback also failed).`);
}

export function normalizeVersionTag(tag) {
  if (!tag || typeof tag !== 'string') {
    return null
  }
  const trimmed = tag.trim()
  if (!trimmed) {
    return null
  }
  return trimmed.startsWith('v') ? trimmed.slice(1) : trimmed
}

export function parseVersionFromReleaseUrl(url) {
  if (!url || typeof url !== 'string') {
    return null
  }
  const match = url.match(/\/releases\/tag\/v?([^/?#]+)$/i)
  if (!match || !match[1]) {
    return null
  }
  return normalizeVersionTag(match[1])
}

export function parseVersionFromReleaseHtml(html, repository = 'SagerNet/sing-box') {
  if (!html || typeof html !== 'string') {
    return null
  }
  const escaped = String(repository).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const pattern = new RegExp(`/${escaped}/releases/tag/v?([A-Za-z0-9._-]+)`, 'i')
  const match = html.match(pattern)
  if (!match || !match[1]) {
    return null
  }
  return normalizeVersionTag(match[1])
}

export function buildGithubHeaders(withAuth) {
  const headers = {
    Accept: 'application/vnd.github+json',
    'User-Agent': 'sing-box-windows'
  }
  if (withAuth) {
    const token =
      process.env.SING_BOX_GITHUB_TOKEN || process.env.GITHUB_TOKEN || process.env.GH_TOKEN
    if (token) {
      headers.Authorization = `Bearer ${token}`
      headers['X-GitHub-Api-Version'] = '2022-11-28'
    }
  }
  return headers
}

/**
 * ── 下载进度显示 ──────────────────────────────────────────────────────────
 *
 * 行为分两种：
 * - **TTY**（本地终端）：用 `\r` 原地刷新一行进度条，下载结束才换行；
 * - **非 TTY**（CI / 日志重定向）：退化成「每隔一段时间打印一行」的普通日志，
 *   避免把构建日志刷成几百行进度；
 * - 服务端没给 `content-length`（chunked 响应）时，百分比显示为未知，
 *   只显示「已下载字节 + 速度」。
 */

/** 人类可读的字节数（B / KB / MB / GB / TB） */
export function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 B'
  }
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unitIndex = 0
  // 除了 1024 的进位，KB 及以上在达到 1000 时也进位（1024KB → 1.0MB 而不是 1000KB）
  while (unitIndex < units.length - 1 && (value >= 1024 || (unitIndex > 0 && value >= 1000))) {
    value /= 1024
    unitIndex += 1
  }
  const decimals = unitIndex === 0 || value >= 100 ? 0 : 1
  return `${value.toFixed(decimals)} ${units[unitIndex]}`
}

/** 人类可读的时长（12s / 1m05s / 2h10m） */
export function formatDuration(milliseconds) {
  if (!Number.isFinite(milliseconds) || milliseconds < 0) {
    return '--'
  }
  const totalSeconds = Math.round(milliseconds / 1000)
  if (totalSeconds < 60) {
    return `${totalSeconds}s`
  }
  const totalMinutes = Math.floor(totalSeconds / 60)
  if (totalMinutes < 60) {
    return `${totalMinutes}m${String(totalSeconds % 60).padStart(2, '0')}s`
  }
  const totalHours = Math.floor(totalMinutes / 60)
  return `${totalHours}h${String(totalMinutes % 60).padStart(2, '0')}m`
}

/** 从响应头解析总大小；拿不到（chunked / 代理剥掉该头）时返回 null */
export function parseContentLength(headers) {
  const raw = headers?.get?.('content-length')
  if (!raw) {
    return null
  }
  const parsed = Number.parseInt(raw, 10)
  return Number.isFinite(parsed) && parsed > 0 ? parsed : null
}

/** 渲染一行进度文本 */
export function formatProgressLine(options = {}) {
  const {
    label = '',
    received = 0,
    total = null,
    speed = 0,
    barWidth = 20,
    showBar = true
  } = options

  const parts = []
  if (label) {
    parts.push(`[${label}]`)
  }

  const hasTotal = typeof total === 'number' && total > 0
  if (hasTotal && showBar) {
    const ratio = Math.min(1, Math.max(0, received / total))
    const filled = Math.round(ratio * barWidth)
    parts.push(`[${'#'.repeat(filled)}${'-'.repeat(barWidth - filled)}]`)
  }
  if (hasTotal) {
    parts.push(`${((Math.min(received, total) / total) * 100).toFixed(1)}%`)
  }

  parts.push(hasTotal ? `${formatBytes(received)} / ${formatBytes(total)}` : formatBytes(received))

  if (speed > 0) {
    parts.push(`${formatBytes(speed)}/s`)
  }
  if (hasTotal && speed > 0) {
    const remaining = Math.max(0, total - received)
    parts.push(`ETA ${formatDuration((remaining / speed) * 1000)}`)
  }

  return parts.join('  ')
}

/**
 * 创建一个下载进度上报器。
 *
 * 返回 `{ setTotal, add, finish, clear }`：
 * - `setTotal(bytes)`：收到响应头后补上总大小（拿不到就传 null）；
 * - `add(delta)`：累加已下载字节；
 * - `finish()`：打印最终进度并收尾（TTY 下换行）；
 * - `clear()`：中途失败时抹掉当前进度行，避免和后续报错日志挤在一起。
 */
export function createProgressReporter(options = {}) {
  const {
    label = '',
    stream = process.stdout,
    isTTY = undefined,
    throttleMs = 100,
    logIntervalMs = 2000,
    logPercentStep = 10
  } = options

  const output = stream ?? process.stdout
  const tty = isTTY === undefined ? Boolean(output?.isTTY) : isTTY

  let total = typeof options.total === 'number' && options.total > 0 ? options.total : null
  let received = 0
  let speed = 0
  let lineWidth = 0
  let lastRenderAt = 0
  let lastLogAt = 0
  let lastLoggedPercent = -1
  let sampleBytes = 0
  let sampleAt = Date.now()
  let finished = false

  const startedAt = Date.now()

  /** 瞬时速度优先（EMA 平滑），还没攒够采样窗口时退化为平均速度 */
  const currentSpeed = () => {
    if (speed > 0) {
      return speed
    }
    const elapsedSeconds = Math.max(0.001, (Date.now() - startedAt) / 1000)
    return received / elapsedSeconds
  }

  const render = (now) => {
    const text = formatProgressLine({
      label,
      received,
      total,
      speed: currentSpeed()
    })

    if (tty) {
      if (now - lastRenderAt < throttleMs) {
        return
      }
      lastRenderAt = now
      // 补空格擦掉上一帧的残留，再回车重画
      output.write(`\r${text.padEnd(lineWidth, ' ')}`)
      lineWidth = text.length
      return
    }

    // 非 TTY：按「时间间隔」或「百分比步进」打印普通日志行
    const percent = total ? Math.floor((received / total) * 100) : null
    const percentCrossed =
      percent !== null &&
      lastLoggedPercent >= 0 &&
      percent - lastLoggedPercent >= logPercentStep
    const intervalElapsed = now - lastLogAt >= logIntervalMs
    if (!percentCrossed && !intervalElapsed) {
      return
    }
    lastLogAt = now
    if (percent !== null) {
      lastLoggedPercent = percent
    }
    output.write(`${text}\n`)
  }

  return {
    setTotal(value) {
      total = typeof value === 'number' && value > 0 ? value : null
    },
    add(delta) {
      if (finished || !Number.isFinite(delta) || delta <= 0) {
        return
      }
      received += delta
      sampleBytes += delta
      const now = Date.now()
      const windowMs = now - sampleAt
      if (windowMs >= 250) {
        const instant = (sampleBytes * 1000) / windowMs
        speed = speed > 0 ? speed * 0.6 + instant * 0.4 : instant
        sampleBytes = 0
        sampleAt = now
      }
      render(now)
    },
    finish() {
      if (finished) {
        return
      }
      finished = true
      const text = formatProgressLine({
        label,
        received,
        total,
        speed: currentSpeed()
      })
      output.write(`${tty ? `\r${text}` : text}\n`)
      lineWidth = 0
    },
    clear() {
      if (finished) {
        return
      }
      finished = true
      if (tty && lineWidth > 0) {
        output.write(`\r${' '.repeat(lineWidth)}\r`)
        lineWidth = 0
      }
    }
  }
}

export async function downloadFile(url, destination, options = {}) {
  // 镜像可能只建立连接不返回响应，或返回响应头后不再发送数据；
  // 分别用响应头超时与流空闲超时触发回退，不限制正常流式下载的总时长。
  const responseTimeoutMs = Number.isFinite(options.responseTimeoutMs)
    ? options.responseTimeoutMs
    : 30_000
  const idleTimeoutMs = Number.isFinite(options.idleTimeoutMs)
    ? options.idleTimeoutMs
    : 30_000
  const controller = new AbortController()
  let timer = null
  const armTimer = (timeoutMs) => {
    if (timer) {
      clearTimeout(timer)
      timer = null
    }
    if (timeoutMs > 0) {
      timer = setTimeout(() => controller.abort(), timeoutMs)
    }
  }

  armTimer(responseTimeoutMs)
  let res
  try {
    res = await fetch(url, {
      headers: { 'User-Agent': 'sing-box-windows' },
      redirect: 'follow',
      signal: controller.signal
    })
  } catch (error) {
    armTimer(0)
    if (controller.signal.aborted) {
      throw new Error(`响应超时（${Math.round(responseTimeoutMs / 1000)}s）`)
    }
    throw error
  }
  armTimer(0)
  if (!res.ok) {
    throw new Error(`HTTP ${res.status}`)
  }

  const body = res.body
  if (!body) {
    throw new Error('Empty response body')
  }

  const onStart = options.onStart
  const onProgress = options.onProgress

  // 响应头到达后才知道总大小，先回调一次
  onStart?.(parseContentLength(res.headers))

  armTimer(idleTimeoutMs)
  const counter = new Transform({
    transform(chunk, _encoding, callback) {
      armTimer(idleTimeoutMs)
      onProgress?.(chunk.length)
      callback(null, chunk)
    }
  })

  try {
    const fileStream = fs.createWriteStream(destination)
    await pipeline(Readable.fromWeb(body), counter, fileStream)
  } catch (error) {
    if (controller.signal.aborted) {
      throw new Error(`下载超时（${Math.round(idleTimeoutMs / 1000)}s 无数据）`)
    }
    throw error
  } finally {
    armTimer(0)
  }
}

export async function extractArchive(archivePath, outputDir) {
  if (archivePath.endsWith('.zip')) {
    let tarError = null
    try {
      await runTar(['-xf'], archivePath, outputDir)
      return
    } catch (error) {
      tarError = error
      // Fall back for environments without tar/unzip.
    }

    try {
      if (process.platform === 'win32') {
        await runCommand('powershell', [
          '-NoProfile',
          '-Command',
          `Expand-Archive -LiteralPath "${archivePath}" -DestinationPath "${outputDir}" -Force`
        ])
      } else {
        await runCommand('unzip', ['-q', archivePath, '-d', outputDir])
      }
      return
    } catch (fallbackError) {
      // 两条路都挂了时，把**两边**的原因都带出来：只报兜底那条会让人误以为是 unzip 的问题，
      // 而实际更常见的是 tar 解压失败（路径/格式不对）。
      throw new Error(
        `解压 ${archivePath} 失败：tar → ${tarError?.message ?? tarError}；兜底 → ${fallbackError?.message ?? fallbackError}`
      )
    }
  }

  if (archivePath.endsWith('.tar.gz') || archivePath.endsWith('.tgz')) {
    await runTar(['-xzf'], archivePath, outputDir)
    return
  }

  throw new Error(`Unsupported archive: ${archivePath}`)
}

/** 解压单文件 gzip（Mihomo 的 Linux / macOS 发布包）到指定路径。 */
export async function decompressGzip(sourcePath, destinationPath) {
  await fsPromises.mkdir(path.dirname(destinationPath), { recursive: true })
  await pipeline(
    fs.createReadStream(sourcePath),
    createGunzip(),
    fs.createWriteStream(destinationPath)
  )
}

/**
 * 用 tar 解压归档。
 *
 * ## ⚠️ Windows 上 tar 的三个坑
 *
 * 1. **MSYS 路径转换**：Git Bash 自带的 GNU tar 会被 MSYS runtime 做参数转换，
 *    `C:/...` 里的冒号可能被转义成 `C\:/...`，tar 收到一个不存在的路径；
 *    不加 `--force-local` 时还会被当成 `host:path`，报
 *    `tar (child): Cannot connect to C: resolve failed`。
 * 2. **Windows 自带的 bsdtar**（`System32\tar.exe`）是原生 Windows 程序，
 *    不做 MSYS 转换，原生吃盘符路径，但**不认** `--force-local`。
 * 3. **GNU tar 认** `--force-local`，但对盘符路径的处理与 bsdtar 相反。
 *
 * 因此策略是：
 * - Windows 优先用系统自带的 bsdtar（原生、无路径转换）；
 * - 兜底用 PATH 上的 `tar`，并把**工作目录**设成归档所在目录、只传**相对路径**，
 *   相对路径不含盘符冒号，同时绕开 MSYS 转换与 GNU tar 的 `host:path` 判定
 *   （GNU tar / bsdtar / macOS 自带 tar 都能处理）。
 */
export async function runTar(tarArgs, archivePath, outputDir) {
  const attempts = buildTarAttempts(tarArgs, archivePath, outputDir)

  let lastError = null
  for (const attempt of attempts) {
    try {
      await runCommand(attempt.command, attempt.args, {
        cwd: attempt.cwd,
        quiet: true
      })
      return
    } catch (error) {
      lastError = error
    }
  }

  throw lastError
}

/**
 * 构造 tar 调用候选：按可靠程度从高到低排列。
 *
 * 导出是为了单测能直接断言「Windows 优先用系统 bsdtar」与「兜底走相对路径」。
 */
export function buildTarAttempts(tarArgs, archivePath, outputDir) {
  const attempts = []

  // 1) Windows 自带 bsdtar：原生 Windows 程序，完全不经过 MSYS 路径转换
  if (process.platform === 'win32') {
    const systemTar = windowsSystemTar()
    if (systemTar) {
      attempts.push({
        command: systemTar,
        args: [...tarArgs, archivePath, '-C', outputDir]
      })
    }
  }

  // 2) 通用兜底：工作目录 = 归档所在目录，只传相对路径（不含盘符冒号）
  const workDir = path.dirname(archivePath)
  const relativeArchive = toPosixPath(path.basename(archivePath))
  // `path.relative` 在**跨盘符**时会直接返回绝对路径（此时仍然无法避开冒号，
  // 但归档与输出目录本就在同一个临时目录里，实际不会走到这个分支）。
  const relativeOutput = toPosixPath(path.relative(workDir, outputDir)) || '.'
  attempts.push({
    command: 'tar',
    args: [...tarArgs, relativeArchive, '-C', relativeOutput],
    cwd: workDir
  })

  return attempts
}

/** Windows 自带 tar（bsdtar）的绝对路径；不存在时返回 null */
export function windowsSystemTar() {
  const systemRoot = process.env.SystemRoot || process.env.windir || 'C:\\Windows'
  const candidate = path.join(systemRoot, 'System32', 'tar.exe')
  return fs.existsSync(candidate) ? candidate : null
}

/** 把 Windows 的反斜杠路径转成正斜杠（tar / MSYS 通用） */
function toPosixPath(targetPath) {
  return targetPath.split(path.sep).join('/')
}

export async function runCommand(command, commandArgs, options = {}) {
  const quiet = options.quiet === true
  await new Promise((resolve, reject) => {
    const child = spawn(command, commandArgs, {
      stdio: quiet ? ['ignore', 'pipe', 'pipe'] : 'inherit',
      ...(options.cwd ? { cwd: options.cwd } : {})
    })

    let stderr = ''
    if (quiet) {
      child.stderr?.on('data', (chunk) => {
        stderr += chunk
      })
      // stdout 也必须消费掉：管道缓冲区写满时子进程会阻塞住（tar 的详细输出可能很大）。
      child.stdout?.resume()
    }

    child.on('error', reject)
    child.on('close', (code) => {
      if (code === 0) {
        resolve()
      } else {
        const detail = stderr.trim()
        reject(new Error(`${command} exited with code ${code}${detail ? `: ${detail}` : ''}`))
      }
    })
  })
}

export async function findFile(rootDir, fileName) {
  return await findFileMatching(rootDir, (name) => name === fileName)
}

export async function findFileMatching(rootDir, matcher) {
  const entries = await fsPromises.readdir(rootDir, { withFileTypes: true })
  for (const entry of entries) {
    const entryPath = path.join(rootDir, entry.name)
    if (entry.isDirectory()) {
      const nested = await findFileMatching(entryPath, matcher)
      if (nested) return nested
    } else if (entry.isFile() && matcher(entry.name)) {
      return entryPath
    }
  }
  return null
}

export async function cleanupTemp(dir) {
  try {
    await fsPromises.rm(dir, { recursive: true, force: true })
  } catch {
    // best-effort cleanup
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const exitCode = await main()
  process.exit(exitCode)
}
