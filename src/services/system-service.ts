import { invokeWithAppContext } from './invoke-client'

export interface BackupExportResult {
  file_path: string
  created_at: number
  subscriptions_count: number
}

export interface BackupImportResult {
  file_path: string
  valid: boolean
  restored: boolean
  subscriptions_count: number
  warnings: string[]
}

/**
 * 平台能力开关。
 *
 * 后端给出「当前平台支持哪些功能」，前端据此显隐入口，
 * 避免在前端写平台分支判断。
 */
export interface PlatformCapabilities {
  platform: string
  arch: string
  is_mobile: boolean
  supports_in_app_update: boolean
  supports_update_check: boolean
  supports_system_proxy: boolean
  supports_privilege_escalation: boolean
  supports_tray: boolean
  supports_window_controls: boolean
  supports_kernel_management: boolean
}

export interface PlatformDetailedInfo {
  os: string
  arch: string
  display_name: string
}

export interface AppUpdateInfo {
  latest_version: string
  download_url: string
  release_page_url: string
  has_update: boolean
  release_notes?: string
  release_date?: string
  file_size?: number
  is_prerelease?: boolean
  supports_in_app_update: boolean
}

export const systemService = {
  pickKernelImportFile() {
    return invokeWithAppContext<string | null>('pick_kernel_import_file', undefined, {
      skipDataRestore: true,
    })
  },

  importKernelExecutable(filePath: string, kernel?: string) {
    return invokeWithAppContext<{
      imported_version: string
      restarted: boolean
      backup_path?: string | null
      message: string
    }>('import_kernel_executable', kernel ? { filePath, kernel } : { filePath }, {
      skipDataRestore: true,
    })
  },

  checkAdmin() {
    return invokeWithAppContext<boolean>('check_admin', undefined, { skipDataRestore: true })
  },

  restartAsAdmin() {
    return invokeWithAppContext<void>('restart_as_admin', undefined, { skipDataRestore: true })
  },

  /** 确保 TUN 特权辅助服务已安装且内核副本一致（macOS/Linux/Windows 统一，首次弹一次系统授权） */
  ensureTunService() {
    return invokeWithAppContext<boolean>('ensure_tun_service', undefined, {
      skipDataRestore: true,
    })
  },

  /** 应用升级后：服务已安装但版本/内核过期时自动更新一次 */
  maybeUpdateTunService() {
    return invokeWithAppContext<boolean>('maybe_update_tun_service', undefined, {
      skipDataRestore: true,
    })
  },

  /** 卸载 TUN 辅助服务及安装目录 */
  uninstallTunService() {
    return invokeWithAppContext<void>('uninstall_tun_service', undefined, {
      skipDataRestore: true,
    })
  },

  getSystemUptime() {
    return invokeWithAppContext<number>('get_system_uptime', undefined, { skipDataRestore: true })
  },

  getPlatformInfo() {
    return invokeWithAppContext<string>('get_platform_info', undefined, { skipDataRestore: true })
  },

  /** 平台能力开关：系统代理 / 提权 / 托盘 / 窗口按钮 / 应用内更新 */
  getPlatformCapabilities() {
    return invokeWithAppContext<PlatformCapabilities>('get_platform_capabilities', undefined, {
      skipDataRestore: true,
    })
  },

  /**
   * 窗口控制按钮由系统提供（macOS 红绿灯）还是需要前端自绘。
   *
   * 后端在启动时已按平台把窗口原生化，这里只回读结果。
   */
  getWindowControlMode() {
    return invokeWithAppContext<'native' | 'custom'>('get_window_control_mode', undefined, {
      skipDataRestore: true,
    })
  },

  getDetailedPlatformInfo() {
    return invokeWithAppContext<PlatformDetailedInfo>('get_detailed_platform_info', undefined, {
      skipDataRestore: true,
    })
  },

  checkUpdate(currentVersion?: string, includePrerelease?: boolean, updateChannel?: string) {
    const version = currentVersion || '0.0.0'
    const includePre = includePrerelease || false
    return invokeWithAppContext<AppUpdateInfo>('check_update', {
      currentVersion: version,
      includePrerelease: includePre,
      updateChannel,
    })
  },

  downloadUpdate() {
    return invokeWithAppContext<void>('download_update')
  },

  downloadAndInstallUpdate(downloadUrl?: string) {
    return invokeWithAppContext<void>('download_and_install_update', { downloadUrl })
  },

  downloadKernel(version?: string, kernel?: string) {
    return invokeWithAppContext<void>(
      'download_kernel',
      { version, kernel },
      { skipDataRestore: true },
    )
  },

  openDevtools() {
    return invokeWithAppContext<void>('open_devtools')
  },

  waitForNetworkReady(options?: {
    timeoutMs?: number
    checkIntervalMs?: number
    strict?: boolean
  }) {
    return invokeWithAppContext<boolean>('wait_for_network_ready', options, {
      skipDataRestore: true,
    })
  },

  checkNetworkConnectivity(options?: { strict?: boolean }) {
    return invokeWithAppContext<boolean>('check_network_connectivity', options, {
      skipDataRestore: true,
    })
  },

  backupExportSnapshot(filePath?: string) {
    const payload =
      filePath && filePath.trim().length > 0 ? { filePath: filePath.trim() } : undefined
    return invokeWithAppContext<BackupExportResult>('backup_export_snapshot', payload, {
      skipDataRestore: true,
    })
  },

  backupImportSnapshot(options?: { filePath?: string; dryRun?: boolean }) {
    const payload: { filePath?: string; dryRun?: boolean } = {}
    if (options?.filePath && options.filePath.trim().length > 0) {
      payload.filePath = options.filePath.trim()
    }
    if (typeof options?.dryRun === 'boolean') {
      payload.dryRun = options.dryRun
    }
    return invokeWithAppContext<BackupImportResult>(
      'backup_import_snapshot',
      Object.keys(payload).length > 0 ? payload : undefined,
      { skipDataRestore: true },
    )
  },
}
