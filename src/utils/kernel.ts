import type { KernelCatalog } from '@/types/generated/KernelCatalog'
import type { KernelKind } from '@/types/generated/KernelKind'

/**
 * 已知内核标识（与后端 KernelKind 对齐）。
 *
 * 仅用于必须运行时枚举内核的少数场景（解析后端宽 string 字段、版本前缀清理）；
 * 展示名称优先从内核目录（catalog）读取。新增内核时由 TS 类型检查强制补齐这里。
 */
export const KERNEL_KINDS: readonly KernelKind[] = ['sing-box', 'mihomo']

const KERNEL_KIND_SET: ReadonlySet<string> = new Set(KERNEL_KINDS)

export const isKernelKind = (value?: string | null): value is KernelKind =>
  typeof value === 'string' && KERNEL_KIND_SET.has(value)

/** 内核展示名：优先取内核目录里的名称，目录缺失时回退到标识本身。 */
export const kernelDisplayName = (
  kernel?: string | null,
  catalog?: KernelCatalog | null,
): string => {
  if (!kernel) return KERNEL_KINDS[0]
  const entry = catalog?.kernels.find((item) => item.id === kernel)
  return entry?.name || kernel
}

/** 清理版本字符串里的内核名前缀与 `v` 前缀（兼容 `sing-box version 1.14.4` 这类原始输出）。 */
export const stripKernelVersionPrefix = (version: string): string => {
  let value = version.trim()
  const lower = value.toLowerCase()
  for (const name of KERNEL_KINDS) {
    if (lower.startsWith(name)) {
      value = value.slice(name.length).trim()
      break
    }
  }
  return value.replace(/^v/i, '')
}
