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

/**
 * 移动端会加载的启动链文件。
 *
 * 页面与组件走目录扫描（见 [MOBILE_COMPONENT_DIRS]），不再逐个列文件名：
 * 逐个列的时候写成了 `views/LogsView.vue`（真实文件名是 `LogView.vue`），
 * 而下面的 `existsSync` 检查让它静默变成空扫描 —— 守护看着是绿的，
 * 实际整个日志页从没被扫过。
 */
export const MOBILE_VISIBLE = ['boot/useAppBootstrap.ts']

/**
 * 移动端会加载的组件目录（递归扫描）。
 *
 * 这些路径必须**真实存在**：路径不存在时扫描会直接抛错，
 * 而不是安静地跳过。
 */
export const MOBILE_COMPONENT_DIRS = ['views', 'components']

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

/**
 * service 方法名 → 它可能调用的命令集合。
 *
 * 必须是一对多：同名方法可能出现在多个 service 里，且分属不同平台。
 * 典型例子：
 * - `sudoService.getStatus()` → `sudo_password_status`（桌面专属）
 * - `mobileService.getStatus()` → `mobile_kernel_status`（移动端命令）
 *
 * 早先建的是「命令 → 方法」的 Map 再反转成「方法 → 命令」，
 * 后者会被覆盖成**最后读到的那个文件**，而 `readdirSync` 不保证顺序——
 * 判定结果会随文件系统/平台变化。现在按集合处理，结果确定。
 */
export function serviceMethodToCommands() {
  const mapping = new Map()
  // 排序保证同内容下结果稳定（不依赖 readdir 顺序）
  const files = collectSourceFiles(path.join(SRC, 'services')).sort()
  for (const file of files) {
    const content = fs.readFileSync(file, 'utf8')
    const pattern =
      /(\w+)\s*\([^)]*\)\s*\{[^}]*?invokeWithAppContext<[^>]*>\(\s*'([a-z_]+)'/gs
    let match
    while ((match = pattern.exec(content)) !== null) {
      const [, method, command] = match
      if (!mapping.has(method)) mapping.set(method, new Set())
      mapping.get(method).add(command)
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
  const methodToCommands = serviceMethodToCommands()

  const targets = [
    ...MOBILE_VISIBLE.map((relative) => path.join(SRC, relative)),
    ...MOBILE_COMPONENT_DIRS.flatMap((relative) =>
      collectSourceFiles(path.join(SRC, relative)),
    ),
  ]

  const findings = []
  for (const file of targets) {
    // 不在清单里的路径 → 直接失败。
    // 静默跳过会让「写错文件名」被当成「这个文件里没有调用」。
    if (!fs.existsSync(file)) {
      throw new Error(`移动端扫描范围里的路径不存在: ${path.relative(REPO_ROOT, file)}`)
    }
    const content = fs.readFileSync(file, 'utf8')
    const relative = path.relative(REPO_ROOT, file).split(path.sep).join('/')
    for (const [method, commands] of methodToCommands) {
      // 同名方法可能对应多个命令：只要其中有桌面专属的，就必须报出来。
      const desktopOnlyCommandsOfMethod = [...commands].filter((command) =>
        desktopOnly.has(command),
      )
      if (desktopOnlyCommandsOfMethod.length === 0) continue
      // 两种调用形态都要覆盖：
      //   `systemService.checkAdmin()`（带对象）
      //   `checkAdmin()`（从组合式函数解构后直接调用）
      // 只匹配 `\\.method(` 会漏掉后者 —— HomeView 的 `check_admin`
      // 就是这样从守护眼皮底下溜过去的。
      const callPattern = new RegExp(`(?:\\.|(?<![.\\w$]))${method}\\s*\\(`, 'g')
      if (!callPattern.test(content)) continue
      for (const command of desktopOnlyCommandsOfMethod) {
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
