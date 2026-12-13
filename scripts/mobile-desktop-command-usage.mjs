/**
 * 移动端可见页面里对**桌面专属命令**的调用点分析。
 *
 * 背景：桌面专属命令在移动端**没有注册**，调用了就会报「命令不存在」。
 * 服务层（`src/services/*.ts`）定义了全部命令的调用入口——那是设计如此；
 * 但「服务层有函数」不等于「移动端会调用」。
 *
 * 这个模块把「桌面专属命令」映射到 service 方法名，再扫移动端可见的页面，
 * 列出**真正可能被触发**的调用点。守护测试据此断言调用点集合没有扩大。
 *
 * 只读模块：不修改任何文件。
 */

import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

import { extractCommandNamesByPlatform } from './tauri-commands.mjs'

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url))
export const REPO_ROOT = path.resolve(SCRIPT_DIR, '..')
const SRC = path.join(REPO_ROOT, 'src')

/** 移动端可见的页面 + 启动链 */
export const MOBILE_VISIBLE = [
  'boot/useAppBootstrap.ts',
  'views/HomeView.vue',
  'views/SubView.vue',
  'views/ProxyView.vue',
  'views/ConnectionsView.vue',
  'views/LogsView.vue',
  'views/SettingView.vue',
  'components/layout/MainLayout.vue',
  'components/layout/MobileTabBar.vue',
]

/** 移动端会加载的组件目录 */
export const MOBILE_COMPONENT_DIRS = [
  'views/setting/components',
  'views/home',
  'components/kernel',
  'components/rules',
  'components/proxy',
]

export function collectSourceFiles(dir) {
  const out = []
  if (!fs.existsSync(dir)) return out
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      out.push(...collectSourceFiles(full))
    } else if (/\.(ts|vue)$/.test(entry.name)) {
      out.push(full)
    }
  }
  return out
}

/** 桌面专属命令集合（移动端未注册） */
export function desktopOnlyCommands() {
  const libRs = fs.readFileSync(path.join(REPO_ROOT, 'src-tauri/src/lib.rs'), 'utf8')
  const { desktop, mobile } = extractCommandNamesByPlatform(libRs)
  return new Set(desktop.filter((name) => !mobile.includes(name)))
}

/** 命令名 → service 方法名 */
export function commandToServiceMethod() {
  const mapping = new Map()
  for (const file of collectSourceFiles(path.join(SRC, 'services'))) {
    const content = fs.readFileSync(file, 'utf8')
    const pattern =
      /(\w+)\s*\([^)]*\)\s*\{[^}]*?invokeWithAppContext<[^>]*>\(\s*'([a-z_]+)'/gs
    let match
    while ((match = pattern.exec(content)) !== null) {
      const [, method, command] = match
      mapping.set(command, method)
    }
  }
  return mapping
}

/**
 * 移动端可见范围内，对桌面专属命令的调用点。
 *
 * 返回 `[{ file, method, command }]`，`file` 是相对仓库根的路径。
 */
export function findDesktopOnlyCallsInMobileScope() {
  const desktopOnly = desktopOnlyCommands()
  const methodToCommand = new Map()
  for (const [command, method] of commandToServiceMethod()) {
    methodToCommand.set(method, command)
  }

  const targets = [
    ...MOBILE_VISIBLE.map((relative) => path.join(SRC, relative)),
    ...MOBILE_COMPONENT_DIRS.flatMap((relative) =>
      collectSourceFiles(path.join(SRC, relative)),
    ),
  ]

  const findings = []
  for (const file of targets) {
    if (!fs.existsSync(file)) continue
    const content = fs.readFileSync(file, 'utf8')
    const relative = path.relative(REPO_ROOT, file).split(path.sep).join('/')
    for (const [method, command] of methodToCommand) {
      if (!desktopOnly.has(command)) continue
      if (new RegExp(`\\.${method}\\s*\\(`, 'g').test(content)) {
        findings.push({ file: relative, method, command })
      }
    }
  }
  return findings
}

// 作为脚本直接运行时打印结果
if (process.argv[1] && fileURLToPath(import.meta.url) === path.resolve(process.argv[1])) {
  const findings = findDesktopOnlyCallsInMobileScope()
  console.log(`移动端可见页面里对桌面专属命令的调用：${findings.length} 处`)
  for (const finding of findings) {
    console.log(`  ${finding.file} → .${finding.method}() → ${finding.command}`)
  }
}
