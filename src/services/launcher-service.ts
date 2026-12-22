import { invokeWithAppContext } from './invoke-client'
import type { LauncherServiceStatus } from '@/types/generated/LauncherServiceStatus'

export type { LauncherServiceStatus }

/** 用户拒绝 UAC 授权时后端返回的稳定错误码 */
export const LAUNCHER_SERVICE_UAC_CANCELLED = 'LAUNCHER_SERVICE_UAC_CANCELLED'

export const launcherService = {
  getStatus(): Promise<LauncherServiceStatus> {
    return invokeWithAppContext<LauncherServiceStatus>('launcher_service_status', undefined, {
      skipDataRestore: true,
    })
  },

  enable(): Promise<void> {
    return invokeWithAppContext<void>('launcher_service_enable', undefined, {
      skipDataRestore: true,
    })
  },

  disable(): Promise<void> {
    return invokeWithAppContext<void>('launcher_service_disable', undefined, {
      skipDataRestore: true,
    })
  },
}
