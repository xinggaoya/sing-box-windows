/**
 * 去掉 Rust 源码里的注释与字面量。
 *
 * # 为什么不能靠正则的替换顺序
 *
 * 两种直觉顺序都会**静默吞掉代码**：
 *
 * 1. 先剥行注释再剥字符串：字符串里的 `//`（本仓库大量 URL 常量）被当行注释
 *    → 该行后半截被删 → 引号数量失衡 → 字符串正则从一个未闭合的 `"` 一直
 *    匹配到文件里下一个 `"` → 中间整段代码被替换成 `""`。
 * 2. 先剥字符串再剥注释：注释 / char 字面量 / 原始字符串里**一个不成对的
 *    双引号**同样会让字符串正则跨行匹配 → 整段代码被吞。
 *
 * 被吞掉的代码对**基于文本的架构守护**是不可见的 —— 守护会永远绿。
 * 这个守护的价值恰恰在于「永不静默失效」，所以实现必须可靠。
 *
 * # 做法
 *
 * 单趟扫描器，按词法逐段跳过：
 *
 * - 行注释 `//`、块注释（斜杠星号 … 星号斜杠，可嵌套）
 * - 普通字符串 `"..."`（处理 `\` 转义）
 * - 原始字符串 `r"..."` / `r#"..."#` / `r##"..."##`
 * - 字符字面量 `'x'` / `'\''` / `'"'`
 * - 生命周期 `'a`（不是字符字面量，要区别对待）
 *
 * 只读模块：不修改任何文件。
 */

/**
 * 剥掉注释与字面量，保留其余代码结构。
 *
 * @param {string} source Rust 源码
 * @returns {string} 只保留代码结构的文本
 */
export function stripRustComments(source) {
  let out = ''
  let i = 0
  const n = source.length

  while (i < n) {
    const char = source[i]
    const next = source[i + 1]

    // 行注释
    if (char === '/' && next === '/') {
      while (i < n && source[i] !== '\n') i++
      continue
    }

    // 块注释（Rust 允许嵌套）
    if (char === '/' && next === '*') {
      let depth = 1
      i += 2
      while (i < n && depth > 0) {
        if (source[i] === '/' && source[i + 1] === '*') {
          depth++
          i += 2
          continue
        }
        if (source[i] === '*' && source[i + 1] === '/') {
          depth--
          i += 2
          continue
        }
        i++
      }
      if (depth > 0) {
        // 未闭合的块注释：继续往下扫只会得到「后面全是注释」的假象，
        // 让基于文本的守护在一个语法不完整的文件上误判为绿。直接失败。
        throw new Error('stripRustComments: 未闭合的块注释')
      }
      continue
    }

    // 原始字符串：r"..." / r#"..."# / r##"..."##
    if (char === 'r' && (next === '"' || next === '#')) {
      let cursor = i + 1
      let hashes = 0
      while (source[cursor] === '#') {
        hashes++
        cursor++
      }
      if (source[cursor] === '"') {
        cursor++
        const terminator = `"${'#'.repeat(hashes)}`
        const end = source.indexOf(terminator, cursor)
        if (end === -1) {
          // 未闭合的原始字符串：静默扫到文件尾会吞掉后面全部代码
          throw new Error('stripRustComments: 未闭合的原始字符串')
        }
        i = end + terminator.length
        out += '""'
        continue
      }
      // 不是原始字符串（标识符以 r 开头）→ 当普通字符
      out += char
      i++
      continue
    }

    // 普通字符串
    if (char === '"') {
      let cursor = i + 1
      let closed = false
      while (cursor < n) {
        if (source[cursor] === '\\') {
          cursor += 2
          continue
        }
        if (source[cursor] === '"') {
          cursor++
          closed = true
          break
        }
        cursor++
      }
      if (!closed) {
        throw new Error('stripRustComments: 未闭合的字符串字面量')
      }
      out += '""'
      i = cursor
      continue
    }

    // 字符字面量 vs 生命周期
    if (char === "'") {
      const after = source[i + 1]
      const isLifetime =
        after !== undefined &&
        /[A-Za-z_]/.test(after) &&
        source[i + 2] !== "'" &&
        source[i + 2] !== '\\'
      if (isLifetime) {
        // 生命周期标注（如 `&'static str`）→ 不是字面量
        out += char
        i++
        continue
      }
      let cursor = i + 1
      let closed = false
      while (cursor < n) {
        if (source[cursor] === '\\') {
          cursor += 2
          continue
        }
        if (source[cursor] === "'") {
          cursor++
          closed = true
          break
        }
        cursor++
      }
      if (!closed) {
        throw new Error('stripRustComments: 未闭合的字符字面量')
      }
      out += "''"
      i = cursor
      continue
    }

    out += char
    i++
  }

  return out
}

/**
 * 剥离后**保留的代码行数比例**。
 *
 * 用作兜底断言：若某次改动让剥离结果突然少了一大截，
 * 说明扫描器把代码吞了 —— 这比逐条看差异更容易发现。
 *
 * @param {string} source Rust 源码
 * @returns {number} 0~1 的比例
 */
export function stripRetentionRatio(source) {
  const original = source.split('\n').filter((line) => line.trim() !== '').length
  if (original === 0) return 1
  const stripped = stripRustComments(source)
    .split('\n')
    .filter((line) => line.trim() !== '').length
  return stripped / original
}
