import { useAppStore, useKernelStore } from '@/stores'
import type { SetActiveConfigResult } from '@/services/subscription-service'
import type { KernelKind } from '@/types/generated/KernelKind'

/**
 * 订阅激活后同步后端可能自动切换的活跃内核与配置路径。
 *
 * 后端会在激活订阅时按订阅首选内核自动切换；这里把结果与配置路径一次性写入
 * AppStore，避免自动保存把旧的 active_kernel / active_config_path 写回后端。
 */
export const useSubscriptionKernelSync = () => {
  const appStore = useAppStore()
  const kernelStore = useKernelStore()

  const syncKernel = async (configPath?: string | null, hint?: KernelKind | null) => {
    try {
      await kernelStore.refreshCatalog?.()
    } catch {
      // 刷新目录失败不阻断订阅应用，后续状态轮询仍会纠正
    }
    const activeKernel = hint ?? kernelStore.activeKernel ?? null
    if (!activeKernel) return
    let version: string | null = null
    try {
      version = kernelStore.catalogEntryFor?.(activeKernel)?.installed_version ?? null
    } catch {
      version = null
    }
    try {
      if (typeof appStore.applySubscriptionSelection === 'function') {
        await appStore.applySubscriptionSelection(
          configPath ?? appStore.activeConfigPath ?? null,
          activeKernel,
          version,
        )
      } else {
        if (configPath !== undefined) {
          await appStore.setActiveConfigPath?.(configPath)
        }
        await appStore.setActiveKernel?.(activeKernel, version)
      }
    } catch {
      // ignore
    }
    try {
      await kernelStore.refreshStatus?.()
    } catch {
      // ignore
    }
  }

  const syncKernelAfterApply = async (
    result?: SetActiveConfigResult | null,
    configPath?: string | null,
  ) => {
    if (!result?.activeKernel && configPath === undefined) return
    await syncKernel(configPath, result?.activeKernel)
  }

  const refreshAndSyncActiveKernel = async (configPath?: string | null) => {
    await syncKernel(configPath)
  }

  return {
    syncKernelAfterApply,
    refreshAndSyncActiveKernel,
  }
}
