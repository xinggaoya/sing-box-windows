import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { APP_EVENTS } from '@/constants/events'
import {
  kernelService,
  type KernelCatalog,
  type KernelInstallState,
  type KernelInstallation,
  type KernelStatus,
} from '@/services/kernel-service'
import type { KernelCapabilities } from '@/types/generated/KernelCapabilities'
import type { KernelKind } from '@/types/generated/KernelKind'
import { useAppStore, type ProxyMode } from '../app/AppStore'
import { mobileService } from '@/services/mobile-service'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'
import i18n from '@/locales'
import { eventService } from '@/services/event-service'
import type {
  KernelFailurePayload,
  KernelReadinessSnapshot,
  StartupDiagnosis,
} from '@/types/events'

const DEFAULT_STATUS: KernelStatus = {
  process_running: false,
  api_ready: false,
  websocket_ready: false,
  uptime_ms: 0,
  version: '',
  error: undefined,
}

export const useKernelStore = defineStore('kernel', () => {
  const appStore = useAppStore()
  const status = ref<KernelStatus>({ ...DEFAULT_STATUS })
  const startupDiagnosis = ref<StartupDiagnosis | null>(null)
  const readiness = ref<KernelReadinessSnapshot>({
    config_validated: null,
    process_spawned: null,
    process_alive: false,
    api_ready: false,
    relay_ready: false,
  })
  const lastError = ref('')
  const isLoading = ref(false)
  const isKernelInstalled = ref(false)
  /** 内核安装态（文件层）：从未安装 / 文件丢失（疑似被隔离）/ 已安装 / 文件存在但不可读 */
  const installation = ref<KernelInstallation | null>(null)
  const stateVersion = ref(0)
  const lastOperationId = ref('')
  const healthStatus = ref<{ healthy: boolean; issues: string[]; lastChecked?: number }>({
    healthy: true,
    issues: [],
    lastChecked: undefined,
  })

  const catalog = ref<KernelCatalog | null>(null)
  const activeKernel = ref<KernelKind>('sing-box')
  const switchingKernel = ref<KernelKind | null>(null)
  const latestByKernel = ref<Partial<Record<KernelKind, string>>>({})
  const releasesByKernel = ref<Partial<Record<KernelKind, string[]>>>({})
  const latestAvailableVersion = computed(() => latestByKernel.value[activeKernel.value] || '')
  const availableVersions = computed(() => releasesByKernel.value[activeKernel.value] || [])
  let statusUnlisten: (() => void) | null = null
  let errorUnlisten: (() => void) | null = null
  let healthUnlisten: (() => void) | null = null
  let statusPollTimer: ReturnType<typeof setInterval> | null = null
  let lastEventTime = 0

  const applyStatus = (next: KernelStatus) => {
    // 防御:如果后端返回的 error 标识 "Rust binary 未更新"(旧 binary 残缺实现),
    // 不要用这个残缺响应覆盖当前 status,避免前端闪退到 stopped。
    if (next.error && next.error.includes('Rust binary 未更新')) {
      console.warn('[kernel-store] 跳过旧 binary 响应(保留当前 status):', next)
      return
    }
    if (typeof next.state_version === 'number') {
      // 避免旧状态覆盖新状态（事件乱序或请求返回较慢时尤其重要）。
      if (next.state_version < stateVersion.value) {
        return
      }
      stateVersion.value = next.state_version
    }
    if (next.op_id) {
      lastOperationId.value = next.op_id
    }

    // 版本相关字段**不能**走整体展开：
    //   - `version` 是**运行中**内核的版本（gRPC GetVersion），内核一停后端就回 null；
    //   - `installed_version` 是已安装版本（文件层）。
    // 展开语义是「键存在就覆盖」，null 会把已知的版本号抹掉——界面随之从
    // 「已安装 v1.14.4」跳回「未安装」（用户反馈 issue #70 的直接成因）。
    const { version, installed_version: installedVersion, ...rest } = next
    status.value = { ...status.value, ...rest }
    if (next.active_kernel) {
      activeKernel.value = next.active_kernel
    }
    if (typeof version === 'string' && version) {
      status.value.version = version
    }
    if (typeof next.installed === 'boolean') {
      isKernelInstalled.value = next.installed
      // 文件层：文件已经不在了，之前记着的已安装版本一并作废
      // （否则杀软隔离内核后，界面仍会拿着旧版本号显示「已安装」）。
      if (!next.installed) {
        status.value.installed_version = null
      }
    }
    if (typeof installedVersion === 'string' && installedVersion) {
      status.value.installed_version = installedVersion
    }
    if (next.readiness) {
      readiness.value = { ...readiness.value, ...next.readiness }
    }
    if (next.startup_diagnosis !== undefined) {
      startupDiagnosis.value = next.startup_diagnosis || null
    }
    appStore.setRunningState(next.process_running)
    if (next.version) {
      isKernelInstalled.value = true
    }
    if (startupDiagnosis.value?.message) {
      lastError.value = startupDiagnosis.value.message
    } else if (next.startup_diagnosis === null || (next.process_running && !next.error)) {
      lastError.value = ''
    } else if (next.error) {
      lastError.value = next.error
    }
  }

  const handleKernelFailureEvent = (payload: KernelFailurePayload) => {
    if (payload.startup_diagnosis) {
      startupDiagnosis.value = payload.startup_diagnosis
      lastError.value = payload.startup_diagnosis.message
    } else if (payload.message || payload.error) {
      lastError.value = String(payload.message || payload.error || '')
    }
  }

  // 平台能力：移动端走进程内 libbox，桌面端走外置进程
  const { isMobile } = usePlatformCapabilities()

  const refreshStatus = async () => {
    const startTime = Date.now()
    try {
      // 移动端：内核可能主动请求重载配置（Kotlin 侧只能打标记，
      // 因为内核的回调运行在 Go 线程上且要求同步返回）。
      // 这里在轮询时顺带消费——用户不需要感知这个过程。
      await syncMobileReloadRequest()

      const latest = await kernelService.getKernelStatus()

      // 如果在请求期间收到了事件更新，优先信任事件（因为它通常更新）
      // 只要有新事件到来，就认为主动查询的结果可能已经过时，特别是当涉及 api_ready 等状态变化时
      if (lastEventTime > startTime) {
        return status.value
      }
      if (typeof latest.state_version === 'number' && latest.state_version < stateVersion.value) {
        return status.value
      }

      applyStatus(latest)
      return latest
    } catch (error) {
      const message = error instanceof Error ? error.message : '获取内核状态失败'
      lastError.value = message
      throw error
    }
  }

  /**
   * 移动端：消费内核的「重载配置」请求。
   *
   * 桌面端没有这个概念（外置进程可以直接重启），因此只在移动端调用，
   * 且失败静默——这属于内核的内部协作，不该打扰用户。
   */
  const syncMobileReloadRequest = async () => {
    if (!isMobile.value) return
    try {
      await mobileService.reloadIfRequested()
    } catch {
      // 静默失败：下次轮询会再试
    }
  }

  const initializeStore = async () => {
    // 1. 先设置监听器，防止漏掉启动时的事件
    if (!statusUnlisten) {
      statusUnlisten = await kernelService.onKernelStatusChange((nextStatus) => {
        lastEventTime = Date.now()
        applyStatus(nextStatus)
      })
    }
    if (!errorUnlisten) {
      errorUnlisten = await kernelService.onKernelError((payload) => {
        lastEventTime = Date.now()
        handleKernelFailureEvent(payload)
      })
    }
    if (!healthUnlisten) {
      healthUnlisten = await eventService.on(APP_EVENTS.kernelHealth, (payload) => {
        healthStatus.value = {
          healthy: !!payload.healthy,
          issues: payload.issues || [],
          lastChecked: Date.now(),
        }
      })
    }

    // 2. 先走"快照"初始化，再通过事件增量更新
    const snapshot = await kernelService.getKernelSnapshot()
    applyStatus(snapshot)

    // 2.1 探测内核安装态（文件层）。
    //     内核「已安装」与「正在运行」是两件事：内核没跑时状态里的 version 是 null，
    //     若界面拿它当「已安装」就会一律显示未安装（issue #70）。
    //     这里在启动时探一次，让设置页一打开就能给出真实的安装状态。
    await refreshInstallation()
    await refreshCatalog()

    // 3. 定时轮询 status:之前完全依赖后端 kernel-status-changed 事件推送,
    //    但该事件只在 kernel_start/stop/restart 状态点 emit,内核运行期间不 emit,
    //    导致 status 不会实时反映最新状态(用户反馈"内核状态不刷新")。
    //    改为 3 秒 polling 一次,事件 + polling 双管齐下。
    if (statusPollTimer == null) {
      statusPollTimer = setInterval(() => {
        // 窗口不可见时跳过,减少无意义请求
        if (typeof document !== 'undefined' && document.hidden) return
        refreshStatus().catch(() => {
          // 静默失败:polling 失败不应该刷错误,下次还会再试
        })
      }, 3000)
    }

    // 4. Eager load available versions for better UX (dropdown ready on open)
    if (availableVersions.value.length === 0) {
      fetchKernelReleases().catch((err) => {
        console.warn('Failed to eager load kernel versions:', err)
      })
    }
  }

  const restartKernel = async () => {
    if (isLoading.value) return false
    isLoading.value = true
    try {
      const result = await kernelService.restartKernel()
      if (!result.success) {
        lastError.value = result.message
        return false
      }
      // await refreshStatus() // 移除主动刷新，依赖事件推送
      return true
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : i18n.global.t('notification.kernelRestartFailed')
      return false
    } finally {
      isLoading.value = false
    }
  }

  const stopKernel = async () => {
    try {
      const result = await kernelService.stopKernel()
      if (!result.success) {
        lastError.value = result.message
        return false
      }
      // await refreshStatus() // 移除主动刷新，依赖事件推送
      return true
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : i18n.global.t('home.kernelStopFailed')
      return false
    }
  }

  const switchProxyMode = async (mode: ProxyMode) => {
    try {
      const result = await kernelService.switchProxyMode(mode)
      if (!result.success) {
        lastError.value = result.message
        return false
      }
      // await refreshStatus() // 移除主动刷新，依赖事件推送
      return true
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : i18n.global.t('notification.proxyModeChangeFailed')
      return false
    }
  }

  const applyProxySettings = async (options?: {
    system_proxy_enabled?: boolean
    tun_enabled?: boolean
  }) => {
    try {
      const result = await kernelService.applyProxySettings(options)
      if (!result.success) {
        lastError.value = result.message
        return false
      }
      // await refreshStatus() // 移除主动刷新，依赖事件推送
      return true
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : i18n.global.t('home.applyProxySettingsFailed')
      return false
    }
  }

  const toggleIpVersion = async (preferIpv6: boolean) => {
    try {
      const result = await kernelService.toggleIpVersion(preferIpv6)
      if (!result.success) {
        lastError.value = result.message
        return false
      }
      return true
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : i18n.global.t('notification.ipVersionSwitchFailed')
      return false
    }
  }

  /** 刷新内核目录（各内核安装态与能力矩阵）。 */
  const refreshCatalog = async () => {
    if (typeof kernelService.getKernelCatalog !== 'function') return null
    const result = await kernelService.getKernelCatalog()
    if (!result) return null
    catalog.value = result
    activeKernel.value = result.active_kernel
    return result
  }

  const updateCatalogEntry = (result: KernelInstallation) => {
    if (!catalog.value) return
    const entry = catalog.value.kernels.find((item) => item.id === result.kernel)
    if (!entry) return
    entry.installed = result.state === 'installed' || result.state === 'unreadable'
    entry.install_state = result.state
    entry.installed_version = result.version
    entry.kernel_path = result.kernel_path
  }

  /**
   * 刷新内核安装态（文件层）。
   *
   * 完整探测会执行一次内核版本子进程，因此只在启动、下载完成后、
   * 以及用户手动点「检查安装」时调用，不进 3 秒轮询。
   */
  const refreshInstallation = async (kernel?: KernelKind) => {
    const target = kernel ?? activeKernel.value
    const result = await kernelService.getKernelInstallation(target)
    if (!result) return null
    updateCatalogEntry(result)
    if (target !== activeKernel.value) return result
    installation.value = result
    isKernelInstalled.value = result.state === 'installed' || result.state === 'unreadable'
    status.value.installed_version = result.version
    status.value.installed = isKernelInstalled.value
    status.value.install_state = result.state
    return result
  }

  /**
   * 检查内核安装情况。
   */
  const checkKernelInstallation = async (kernel?: KernelKind) => {
    const target = kernel ?? activeKernel.value
    try {
      const version = await kernelService.getKernelVersion(target)
      const cleaned = normalizeKernelVersion(version)
      if (cleaned && target === activeKernel.value) {
        status.value.installed_version = cleaned
      }
      await refreshInstallation(target)
      if (target === activeKernel.value) {
        return isKernelInstalled.value
      }
      return Boolean(catalog.value?.kernels.find((item) => item.id === target)?.installed)
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : i18n.global.t('home.kernelInstallCheckFailed')
      await refreshInstallation(target)
      return false
    }
  }

  /**
   * 内核安装态（文件层）。优先取状态接口轮询回来的值，其次取主动探测结果。
   *
   * 两者都还没有时返回 `null`（**未知**）——不能默认成 `missing`，
   * 否则探测还没回来就会先闪一句「未检测到内核」。
   */
  const installState = computed<KernelInstallState | null>(
    () => status.value.install_state || installation.value?.state || null,
  )

  /** 已安装版本号（内核未运行也有值）；拿不到时退回运行中内核的版本 */
  const installedVersion = computed(
    () =>
      status.value.installed_version || installation.value?.version || status.value.version || '',
  )

  /** 是否知道内核版本（用于界面区分「已安装」与「未安装」） */
  const hasVersionInfo = () => Boolean(installedVersion.value)
  const getVersionString = () => normalizeKernelVersion(installedVersion.value)

  const fetchLatestKernelVersion = async (kernel?: KernelKind) => {
    const target = kernel ?? activeKernel.value
    try {
      const latest = await kernelService.getLatestKernelVersion(target)
      const normalized = normalizeKernelVersion(latest)
      if (normalized) {
        latestByKernel.value = { ...latestByKernel.value, [target]: normalized }
      }
      return normalized
    } catch (error) {
      lastError.value =
        error instanceof Error
          ? error.message
          : i18n.global.t('notification.kernelVersionCheckFailed')
      return ''
    }
  }

  const fetchKernelReleases = async (kernel?: KernelKind) => {
    const target = kernel ?? activeKernel.value
    try {
      const versions = await kernelService.getKernelReleases(target)
      const normalized = versions.map((v) => normalizeKernelVersion(v))
      if (normalized.length) {
        releasesByKernel.value = { ...releasesByKernel.value, [target]: normalized }
      }
      return normalized
    } catch (error) {
      lastError.value =
        error instanceof Error ? error.message : 'Failed to fetch kernel version list'
      return []
    }
  }

  const hasKernelUpdate = computed(() => {
    if (!latestAvailableVersion.value) return false
    const current = installedVersion.value
    if (!current) return true
    return compareVersion(latestAvailableVersion.value, current) > 0
  })

  const catalogEntryFor = (kernel: KernelKind) =>
    catalog.value?.kernels.find((item) => item.id === kernel) ?? null

  const installedVersionFor = (kernel: KernelKind): string => {
    const entry = catalogEntryFor(kernel)
    if (entry?.installed_version) return entry.installed_version
    if (kernel === activeKernel.value) return installedVersion.value
    return ''
  }

  const hasKernelUpdateFor = (kernel: KernelKind): boolean => {
    const latest = latestByKernel.value[kernel]
    if (!latest) return false
    const current = installedVersionFor(kernel)
    if (!current) return true
    return compareVersion(latest, current) > 0
  }

  const activeCapabilities = computed<KernelCapabilities | null>(() => {
    return catalogEntryFor(activeKernel.value)?.capabilities ?? status.value.capabilities ?? null
  })

  const switchActiveKernel = async (kernel: KernelKind) => {
    if (switchingKernel.value) return false
    switchingKernel.value = kernel
    try {
      const result = await kernelService.setActiveKernel(kernel)
      if (!result.success) {
        lastError.value = result.message
        return false
      }
      activeKernel.value = result.active_kernel
      installation.value = null
      // 先刷新目录拿到目标内核的真实版本，再把「内核 + 版本」作为一组写入 AppStore，
      // 避免自动保存把切换前的旧版本写回后端、污染安装态探测。
      await refreshCatalog()
      const targetVersion = catalogEntryFor(result.active_kernel)?.installed_version ?? null
      if (typeof appStore.setActiveKernel === 'function') {
        await appStore.setActiveKernel(result.active_kernel, targetVersion)
      }
      await refreshStatus()
      const installed = await refreshInstallation(result.active_kernel)
      if (typeof appStore.setInstalledKernelVersion === 'function') {
        appStore.setInstalledKernelVersion(installed?.version ?? null)
      }
      return true
    } catch (error) {
      lastError.value = error instanceof Error ? error.message : String(error)
      return false
    } finally {
      switchingKernel.value = null
    }
  }

  const isRunning = computed(() => status.value.process_running)
  const isReady = computed(
    () => status.value.process_running && status.value.api_ready && status.value.websocket_ready,
  )
  const startupDiagnosisSummary = computed(
    () => startupDiagnosis.value?.message || startupDiagnosis.value?.detail || '',
  )
  const isStarting = computed(() => isLoading.value && !isRunning.value)
  const isStopping = computed(() => isLoading.value && isRunning.value)
  const uptime = computed(() => {
    const ms = status.value.uptime_ms || 0
    const seconds = Math.floor(ms / 1000)
    const minutes = Math.floor(seconds / 60)
    const hours = Math.floor(minutes / 60)

    if (hours > 0) {
      return `${hours}小时${minutes % 60}分钟`
    }
    if (minutes > 0) {
      return `${minutes}分钟${seconds % 60}秒`
    }
    return `${seconds}秒`
  })

  const cleanupStore = () => {
    if (statusPollTimer != null) {
      clearInterval(statusPollTimer)
      statusPollTimer = null
    }
    if (statusUnlisten) {
      statusUnlisten()
      statusUnlisten = null
    }
    if (errorUnlisten) {
      errorUnlisten()
      errorUnlisten = null
    }
    if (healthUnlisten) {
      healthUnlisten()
      healthUnlisten = null
    }
  }

  return {
    status,
    startupDiagnosis,
    readiness,
    isLoading,
    lastError,
    isKernelInstalled,
    installation,
    installState,
    installedVersion,
    isRunning,
    isReady,
    startupDiagnosisSummary,
    isStarting,
    isStopping,
    uptime,
    healthStatus,
    initializeStore,
    cleanupStore,
    handleKernelFailureEvent,
    refreshStatus,
    restartKernel,
    stopKernel,
    switchProxyMode,
    applyProxySettings,
    toggleIpVersion,
    checkKernelInstallation,
    refreshInstallation,
    hasVersionInfo,
    getVersionString,
    fetchLatestKernelVersion,
    fetchKernelReleases,
    hasKernelUpdate,
    latestAvailableVersion,
    availableVersions,
    catalog,
    activeKernel,
    switchingKernel,
    activeCapabilities,
    latestByKernel,
    releasesByKernel,
    refreshCatalog,
    switchActiveKernel,
    catalogEntryFor,
    installedVersionFor,
    hasKernelUpdateFor,
    stateVersion,
    lastOperationId,
  }
})

// 将后端返回的版本字符串进行裁剪，避免携带多余 JSON 或前缀
function normalizeKernelVersion(raw: string): string {
  const input = (raw || '').trim()
  if (!input) return ''

  try {
    const parsed = JSON.parse(input) as { version?: string }
    if (parsed?.version) {
      return trimPrefix(parsed.version)
    }
  } catch {
    // 非 JSON 格式按字符串处理
  }

  return trimPrefix(input)
}

function trimPrefix(version: string): string {
  let v = version.trim()
  if (v.toLowerCase().startsWith('sing-box')) {
    v = v.slice('sing-box'.length).trim()
  }
  return v.replace(/^v/, '')
}

// 简单的语义版本比较：>0 表示 a > b，0 表示相等，<0 表示 a < b
function compareVersion(a: string, b: string): number {
  const partsA = trimPrefix(a)
    .split('.')
    .map((n) => parseInt(n, 10) || 0)
  const partsB = trimPrefix(b)
    .split('.')
    .map((n) => parseInt(n, 10) || 0)
  const maxLen = Math.max(partsA.length, partsB.length)
  for (let i = 0; i < maxLen; i += 1) {
    const diff = (partsA[i] || 0) - (partsB[i] || 0)
    if (diff !== 0) return diff
  }
  return 0
}
