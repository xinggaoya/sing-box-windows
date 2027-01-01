/**
 * 内核管理服务
 * 职责：提供内核控制、状态查询、配置管理等功能
 */
import { APP_EVENTS } from '@/constants/events'
import { eventService } from './event-service'
import { invokeWithAppContext, withAppStore } from './invoke-client'
import i18n from '@/locales'
import type {
  KernelFailurePayload,
  KernelReadinessSnapshot,
  KernelLifecyclePayload,
  KernelOperationEventPayload,
  KernelOperationFailedPayload,
  StartupDiagnosis,
} from '@/types/events'
import type { InstallState } from '@/types/generated/InstallState'
import type { KernelCapabilities } from '@/types/generated/KernelCapabilities'
import type { KernelCatalog } from '@/types/generated/KernelCatalog'
import type { KernelInstallation } from '@/types/generated/KernelInstallation'
import type { KernelKind } from '@/types/generated/KernelKind'

export type { KernelCatalog, KernelInstallation }

export interface KernelSwitchResult {
  success: boolean
  changed: boolean
  active_kernel: KernelKind
  restarted?: boolean
  message: string
}

export interface KernelStatus {
  process_running: boolean
  api_ready: boolean
  websocket_ready: boolean
  readiness?: KernelReadinessSnapshot
  startup_diagnosis?: StartupDiagnosis | null
  uptime_ms?: number
  /**
   * **运行中**内核的版本号，取自 gRPC GetVersion。
   * 内核未运行时为 null —— 它不代表「内核没装」。
   */
  version?: string | null
  /** 内核文件是否存在（文件层事实，与运行态无关） */
  installed?: boolean
  /** 已安装版本号（内核未运行也有值） */
  installed_version?: string | null
  /** 内核安装态（文件层）：从未安装 / 文件丢失（疑似被隔离）/ 已安装 / 文件存在但不可读 */
  install_state?: KernelInstallState
  error?: string
  active_kernel?: KernelKind
  capabilities?: KernelCapabilities
  kernel_state?: 'stopped' | 'starting' | 'running' | 'stopping' | 'failed' | 'crashed'
  state_version?: number
  op_id?: string
  operation?: string
}

/** 内核安装态（文件层） */
export type KernelInstallState = InstallState

export interface KernelCommandResult {
  success: boolean
  message: string
  op_id?: string
  operation?: string
  state_version?: number
}

export interface TunSettings {
  ipv4_address: string
  ipv6_address: string
  mtu: number
  auto_route: boolean
  strict_route: boolean
  stack: 'system' | 'gvisor' | 'mixed'
  enable_ipv6: boolean
}

export interface KernelConfig {
  proxy_mode: 'system' | 'tun' | 'manual'
  api_port: number
  proxy_port: number
  prefer_ipv6: boolean
  auto_start: boolean
  system_proxy_bypass: string
  tun: TunSettings
}

export interface KernelStartConfig {
  proxy_mode: string
  api_port: number
  proxy_port: number
  prefer_ipv6: boolean
  auto_start: boolean
  system_proxy_bypass: string
  tun: TunSettings
  system_proxy_enabled?: boolean
  tun_enabled?: boolean
}

export interface KernelStartOptions {
  config?: Partial<KernelStartConfig>
  forceRestart?: boolean
  timeoutMs?: number
  keepAlive?: boolean
}

export interface KernelAutoManageResult {
  state: 'missing_kernel' | 'missing_config' | 'invalid_config' | 'running' | 'error'
  message: string
  kernel_installed: boolean
  config_ready: boolean
  attempted_start: boolean
  last_start_message?: string
}

export interface KernelDownloadPayload {
  progress?: number
  message?: string
  status?: 'downloading' | 'extracting' | 'completed' | 'error'
  downloaded_bytes?: number
  total_bytes?: number
  speed_bps?: number
}

class KernelService {
  private buildStartArgs(options: KernelStartOptions): Record<string, unknown> {
    const args: Record<string, unknown> = {}

    // Tauri 命令参数按 camelCase 反序列化（Rust 端仍是 snake_case 形参）
    if (options.config?.proxy_mode) {
      args.proxyMode = options.config.proxy_mode
    }

    if (options.config?.api_port) {
      args.apiPort = options.config.api_port
    }

    if (options.config?.proxy_port) {
      args.proxyPort = options.config.proxy_port
    }

    if (typeof options.config?.system_proxy_enabled === 'boolean') {
      args.systemProxyEnabled = options.config.system_proxy_enabled
    }

    if (typeof options.config?.tun_enabled === 'boolean') {
      args.tunEnabled = options.config.tun_enabled
    }

    if (options.keepAlive !== undefined) {
      args.keepAlive = options.keepAlive
    }

    return args
  }

  /**
   * 启动内核
   */
  async startKernel(options: KernelStartOptions = {}): Promise<KernelCommandResult> {
    return withAppStore(async (store) => {
      await store.waitForDataRestore()

      const args = this.buildStartArgs(options)

      return invokeWithAppContext<KernelCommandResult>(
        'kernel_start_enhanced',
        Object.keys(args).length > 0 ? args : undefined,
        { skipDataRestore: true },
      )
    })
  }

  /**
   * 停止内核。
   *
   * 注意：此前这里有个 `KernelStopOptions { force, timeoutMs }`，但参数被 `_options`
   * 丢弃、`kernel_stop_enhanced` 后端签名也不接收任何停止参数 —— 属于纯粹的“幽灵 API”，
   * 调用方（如 `TrayStore` 的 `stopKernel({ force: true })`）会误以为传参生效。
   * 现已移除该接口；需要更强的停止语义时应改后端 `orchestrated_stop_kernel`。
   */
  async stopKernel(): Promise<KernelCommandResult> {
    return invokeWithAppContext<KernelCommandResult>('kernel_stop_enhanced', undefined, {
      skipDataRestore: true,
    })
  }

  async restartKernel(options: KernelStartOptions = {}): Promise<KernelCommandResult> {
    return withAppStore(async (store) => {
      await store.waitForDataRestore()

      const args = this.buildStartArgs(options)

      return invokeWithAppContext<KernelCommandResult>(
        'kernel_restart_fast',
        Object.keys(args).length > 0 ? args : undefined,
        { skipDataRestore: true },
      )
    })
  }

  /**
   * 获取内核状态
   * Rust 端只从 db 读端口配置(权威源);改端口走独立接口 `update_singbox_ports` 同步 db,
   * 之后 `kernel_restart_*` 重启内核时自然用新端口。
   */
  async getKernelStatus(): Promise<KernelStatus> {
    try {
      const raw = await invokeWithAppContext<unknown>(
        'kernel_get_status_enhanced_v2',
        undefined,
        {},
      )
      if (typeof raw === 'string') {
        console.warn('[kernel-status] 后端返回 string(说明 Rust binary 是旧的),raw =', raw)
        throw new Error(`Rust binary 未更新,只返回 string: ${raw}`)
      }
      return raw as KernelStatus
    } catch (error) {
      console.error('[kernel-status] 获取失败:', error)
      return {
        process_running: false,
        api_ready: false,
        websocket_ready: false,
        error: error instanceof Error ? error.message : '获取状态失败',
        kernel_state: 'failed',
      }
    }
  }

  async getKernelSnapshot(): Promise<KernelStatus> {
    // 注意:不要改回 kernel_get_snapshot_v2 —— 那个命令返回的是 gRPC Status 结构
    // (memory/uplink/...),与本方法声明的 KernelStatus(process_running/kernel_state/...)
    // 完全不同,塞进 applyStatus 会把 appStore.isRunning 短暂污染成 undefined。
    // 快照初始化和 3s 轮询共用同一个 enhanced status 端点即可。
    return this.getKernelStatus()
  }

  async isKernelRunning(): Promise<boolean> {
    try {
      return await invokeWithAppContext<boolean>('is_kernel_running', undefined, {
        skipDataRestore: true,
      })
    } catch {
      return false
    }
  }

  async getKernelVersion(kernel?: KernelKind): Promise<string> {
    try {
      return await invokeWithAppContext<string>(
        'check_kernel_version',
        kernel ? { kernel } : undefined,
        {
          skipDataRestore: true,
        },
      )
    } catch (error) {
      console.error('获取内核版本失败:', error)
      return ''
    }
  }

  /**
   * 查询内核安装态（文件层事实）。
   */
  async getKernelInstallation(kernel?: KernelKind): Promise<KernelInstallation | null> {
    try {
      return await invokeWithAppContext<KernelInstallation>(
        'get_kernel_installation',
        kernel ? { kernel } : undefined,
        {
          skipDataRestore: true,
        },
      )
    } catch (error) {
      console.error('查询内核安装态失败:', error)
      return null
    }
  }

  async getKernelCatalog(): Promise<KernelCatalog | null> {
    try {
      return await invokeWithAppContext<KernelCatalog>('get_kernel_catalog', undefined, {
        skipDataRestore: true,
      })
    } catch (error) {
      console.error('查询内核目录失败:', error)
      return null
    }
  }

  async setActiveKernel(kernel: KernelKind): Promise<KernelSwitchResult> {
    return invokeWithAppContext<KernelSwitchResult>(
      'set_active_kernel',
      { kernel },
      { skipDataRestore: true },
    )
  }

  async getLatestKernelVersion(kernel?: KernelKind): Promise<string> {
    try {
      return await invokeWithAppContext<string>(
        'get_latest_kernel_version_cmd',
        kernel ? { kernel } : undefined,
        {
          skipDataRestore: true,
        },
      )
    } catch (error) {
      console.error('获取最新内核版本失败:', error)
      return ''
    }
  }

  async getKernelReleases(kernel?: KernelKind): Promise<string[]> {
    try {
      return await invokeWithAppContext<string[]>(
        'get_kernel_releases_cmd',
        kernel ? { kernel } : undefined,
        {
          skipDataRestore: true,
        },
      )
    } catch (error) {
      console.error('获取内核版本列表失败:', error)
      return []
    }
  }

  async switchProxyMode(
    mode: 'system' | 'tun' | 'manual',
  ): Promise<{ success: boolean; message: string }> {
    try {
      const overrides: Record<string, boolean> = {}
      if (mode === 'system') {
        overrides.systemProxyEnabled = true
        overrides.tunEnabled = false
      } else if (mode === 'tun') {
        overrides.systemProxyEnabled = false
        overrides.tunEnabled = true
      } else {
        overrides.systemProxyEnabled = false
        overrides.tunEnabled = false
      }

      await invokeWithAppContext<string | void>('apply_proxy_settings', overrides)
      return { success: true, message: i18n.global.t('notification.proxyModeSwitchedTo', { mode }) }
    } catch (error) {
      console.error('切换代理模式失败:', error)
      return {
        success: false,
        message: error instanceof Error ? error.message : '切换代理模式失败',
      }
    }
  }

  async applyProxySettings(options?: {
    system_proxy_enabled?: boolean
    tun_enabled?: boolean
  }): Promise<{ success: boolean; message: string }> {
    try {
      const args: Record<string, unknown> = {}
      if (typeof options?.system_proxy_enabled === 'boolean') {
        args.systemProxyEnabled = options.system_proxy_enabled
      }
      if (typeof options?.tun_enabled === 'boolean') {
        args.tunEnabled = options.tun_enabled
      }

      await invokeWithAppContext<{ success: boolean; mode: string }>(
        'apply_proxy_settings',
        Object.keys(args).length ? args : undefined,
      )
      return { success: true, message: i18n.global.t('notification.proxySettingsApplied') }
    } catch (error) {
      console.error('应用代理配置失败:', error)
      return {
        success: false,
        message: error instanceof Error ? error.message : '应用代理配置失败',
      }
    }
  }

  /**
   * 切换节点代理模式 (Global/Rule)
   */
  async switchNodeProxyMode(mode: 'global' | 'rule'): Promise<string> {
    return invokeWithAppContext<string>(
      'toggle_proxy_mode',
      { mode },
      {
        skipDataRestore: true,
      },
    )
  }

  /**
   * 切换IP版本
   */
  async toggleIpVersion(preferIpv6: boolean): Promise<{ success: boolean; message: string }> {
    try {
      await invokeWithAppContext<void>(
        'toggle_ip_version',
        { preferIpv6 },
        {
          skipDataRestore: true,
        },
      )
      return {
        success: true,
        message: preferIpv6
          ? i18n.global.t('notification.ipv6Preferred')
          : i18n.global.t('notification.ipv4Preferred'),
      }
    } catch (error) {
      console.error('切换IP版本失败:', error)
      return {
        success: false,
        message:
          error instanceof Error
            ? error.message
            : i18n.global.t('notification.ipVersionSwitchFailed'),
      }
    }
  }

  autoManageKernel(
    options: KernelStartOptions & { forceRestart?: boolean } = {},
  ): Promise<KernelAutoManageResult> {
    return withAppStore(async (store) => {
      await store.waitForDataRestore()

      // 仅传递覆盖参数
      const args: Record<string, unknown> = {}

      if (options.forceRestart !== undefined) {
        args.forceRestart = options.forceRestart
      }

      if (options.config) {
        if (typeof options.config.system_proxy_enabled === 'boolean') {
          args.systemProxyEnabled = options.config.system_proxy_enabled
        }
        if (typeof options.config.tun_enabled === 'boolean') {
          args.tunEnabled = options.config.tun_enabled
        }
      }

      return invokeWithAppContext<KernelAutoManageResult>(
        'kernel_auto_manage',
        Object.keys(args).length > 0 ? args : undefined,
        { skipDataRestore: true },
      )
    })
  }

  /**
   * 监听内核状态变化
   */
  async onKernelStatusChange(callback: (status: KernelStatus) => void): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelStatusChanged, (data) => {
      callback(data as KernelStatus)
    })
  }

  async onKernelReady(callback: () => void): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelReady, callback)
  }

  async onKernelError(callback: (error: KernelFailurePayload) => void): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelError, callback)
  }

  async onKernelStarting(callback: (data: KernelLifecyclePayload) => void): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelStarting, callback)
  }

  async onKernelStarted(callback: (data: KernelLifecyclePayload) => void): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelStarted, callback)
  }

  async onKernelStopped(callback: (data: KernelLifecyclePayload) => void): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelStopped, callback)
  }

  async onKernelOperationStarted(
    callback: (data: KernelOperationEventPayload) => void,
  ): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelOperationStarted, callback)
  }

  async onKernelOperationFinished(
    callback: (data: KernelOperationEventPayload) => void,
  ): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelOperationFinished, callback)
  }

  async onKernelOperationFailed(
    callback: (data: KernelOperationFailedPayload) => void,
  ): Promise<() => void> {
    return eventService.on(APP_EVENTS.kernelOperationFailed, callback)
  }

  async updateSingboxPorts(proxyPort: number, apiPort: number): Promise<void> {
    return invokeWithAppContext<void>('update_singbox_ports', { proxyPort, apiPort })
  }
}

export const kernelService = new KernelService()
export default kernelService
