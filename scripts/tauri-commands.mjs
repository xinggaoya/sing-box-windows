/**
 * Tauri 命令名提取器（**纯库**）
 *
 * ## 为什么必须独立成库
 *
 * 这个模块被后续任务（平台化拆分命令表等）当普通脚本 `import` 复用。
 * 如果把实现写在 `*.test.mjs` 里，那么**任何** `import('./scripts/tauri-commands.test.mjs')`
 * 都会连带执行 `node:test` 的注册逻辑，在 stdout 上打印一整段 TAP：
 *
 * - 后续脚本需要输出机器可读 stdout 时会被污染；
 * - 脚本的退出码会被这个守护绑在一起。
 *
 * 所以这里只导出纯函数，**导入时不得产生任何输出**（不注册测试、不打印日志）。
 * 回归防护见 `scripts/tauri-commands.test.mjs` 里的「导入库文件不产生任何输出」。
 *
 * ## 提取规则
 *
 * 1. handler 列表里每条命令上方都带注释行，而注释与命令之间是**换行**而不是逗号，
 *    所以不能直接按 `,` 切分 —— 紧跟注释的那条命令会和注释粘在同一段里被丢掉。
 *    这里先剥掉行注释再切分，保证取到的是**全部**注册命令。
 * 2. 不写死 `crate::` 前缀：后续搬迁会改写模块路径（`crate::` → `singbox_core::` 等），
 *    写死后提取器会**静默取到 0 条**，报错信息难懂。
 *    改为按「非空且形如路径」过滤（剥注释、切片、split 之后判断片段非空且含 `::`）。
 * 3. 支持**多个** handler 块：后续会按平台拆分命令表（桌面专属命令在安卓不注册），
 *    届时源码里会出现多个 `tauri::generate_handler![`，这里对每个 marker 扫描**全部**出现位置。
 */

/** 默认的 handler 块起始标记 */
const DEFAULT_MARKERS = ['tauri::generate_handler![']

/**
 * 从 Rust 源码里提取已注册的 Tauri 命令名。
 *
 * @param {string} libRs Rust 源码文本
 * @param {string[]} [markers] handler 块起始标记，默认 `['tauri::generate_handler![']`
 * @returns {string[]} 命令名数组（每条命令路径的最后一段）
 * @throws {Error} 某个 marker 一处都没出现，或对应的 handler 块为空
 */
export function extractCommandNames(libRs, markers = DEFAULT_MARKERS) {
  const names = []

  for (const marker of markers) {
    let searchFrom = 0
    let found = 0

    for (;;) {
      const start = libRs.indexOf(marker, searchFrom)
      if (start === -1) break

      const bodyStart = start + marker.length
      const end = libRs.indexOf('])', bodyStart)
      if (end === -1) {
        throw new Error(`找不到 ${marker} 对应 handler 块的结束标记 "])"`)
      }

      const paths = libRs
        .slice(bodyStart, end)
        // 先剥掉行注释：注释与命令之间是换行而非逗号，
        // 不剥注释直接按逗号切分会把紧跟注释的命令粘进注释分段而被丢掉。
        .replace(/\/\/[^\n]*/g, '')
        .split(',')
        .map((item) => item.trim())
        // 片段非空且含 `::` 才算是一条命令路径（不写死模块前缀）
        .filter((item) => item.length > 0 && item.includes('::'))

      if (paths.length === 0) {
        throw new Error(`${marker} 对应的 handler 块是空的，没有取到任何命令`)
      }

      names.push(...paths.map((item) => item.split('::').pop()))

      searchFrom = end + 2
      found += 1
    }

    if (found === 0) {
      throw new Error(`在源码里找不到 ${marker}，无法提取 Tauri 命令名`)
    }
  }

  return names
}

/**
 * 按平台提取已注册的 Tauri 命令名。
 *
 * ## 为什么需要按平台
 *
 * 安卓目标不支持桌面专属命令（托盘 / 外置内核 / 窗口状态 / 原生文件对话框），
 * 因此注册表里用 `#[cfg(desktop)]` / `#[cfg(not(desktop))]` 标注。
 * 守护测试要分别盯住两组名单：桌面端必须与基线一致（不能少命令），
 * 移动端也必须与基线一致（不能把桌面命令带进去，也不能漏掉移动端命令）。
 *
 * @param {string} libRs Rust 源码文本
 * @param {string[]} [markers] handler 块起始标记
 * @returns {{ desktop: string[], mobile: string[] }}
 */
export function extractCommandNamesByPlatform(libRs, markers = DEFAULT_MARKERS) {
  const desktop = []
  const mobile = []

  for (const marker of markers) {
    let searchFrom = 0
    let found = 0

    for (;;) {
      const start = libRs.indexOf(marker, searchFrom)
      if (start === -1) break

      const bodyStart = start + marker.length
      const end = libRs.indexOf('])', bodyStart)
      if (end === -1) {
        throw new Error(`找不到 ${marker} 对应 handler 块的结束标记 "])"`)
      }

      const items = libRs
        .slice(bodyStart, end)
        .replace(/\/\/[^\n]*/g, '')
        .split(',')
        .map((item) => item.trim())
        .filter((item) => item.length > 0 && item.includes('::'))

      if (items.length === 0) {
        throw new Error(`${marker} 对应的 handler 块是空的，没有取到任何命令`)
      }

      for (const item of items) {
        // 名字取最后一个 `::` 之后的部分；cfg 属性行不含 `::`，不会干扰
        const name = item.split('::').pop()
        if (/#\[cfg\(not\(desktop\)\)\]/.test(item)) {
          mobile.push(name)
        } else if (/#\[cfg\(desktop\)\]/.test(item)) {
          desktop.push(name)
        } else {
          // 无平台标注 = 两端都注册
          desktop.push(name)
          mobile.push(name)
        }
      }

      searchFrom = end + 2
      found += 1
    }

    if (found === 0) {
      throw new Error(`在源码里找不到 ${marker}，无法提取 Tauri 命令名`)
    }
  }

  return { desktop, mobile }
}
