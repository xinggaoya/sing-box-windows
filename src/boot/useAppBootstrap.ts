import { watch, type Ref } from 'vue'
import { Window } from '@tauri-apps/api/window'
import type { Router } from 'vue-router'
import { subscriptionService } from '@/services/subscription-service'
import { eventService } from '@/services/event-service'
import { APP_EVENTS } from '@/constants/events'
import type { UpdateAvailablePayload } from '@/types/events'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'

type MessageSetter = (message: ReturnType<typeof import('naive-ui').useMessage>) => void

export interface AppBootstrapDeps {
  router: Router
  localeRef: Ref<string>
  stores: {
    themeStore: {
      initializeStore: () => Promise<void>
      mode: string
      accentColor: string
      compactMode: boolean
    }
    appStore: {
      initializeStore: () => Promise<void>
      setMessageInstance: MessageSetter
      clearMessages: () => void
      setRunningState: (running: boolean) => void
      showWarningMessage?: (content: string) => void
      activeConfigPath: string | null
    }
    localeStore: {
      initializeStore: () => Promise<void>
      currentLocale: string
    }
    windowStore: {
      windowState: {
        isVisible: boolean
        lastVisiblePath?: string
      }
    }
    subStore: {
      initializeStore: () => Promise<void>
      getActiveSubscription: () => { configPath?: string; useOriginalConfig?: boolean } | null
    }
    kernelStore: { initializeStore: () => Promise<void> }
    updateStore: {
      initializeStore: () => Promise<void>
      autoCheckUpdate: boolean
      applyUpdateInfo: (info: UpdateAvailablePayload) => void
    }
    trafficStore: { initializeStore: () => Promise<void> }
    connectionStore: { initializeStore: () => Promise<void> }
    logStore: { initializeStore: () => Promise<void>; cleanupListeners: () => void }
    serviceStore: { initializeStore: () => Promise<void> }
    trayStore: { initTray: () => Promise<boolean> }
  }
}

/**
 * 集中管理应用启动流程与清理，便于后续迁移调度逻辑到后端。
 */
export function useAppBootstrap(deps: AppBootstrapDeps) {
  const { router, localeRef, stores } = deps
  const {
    themeStore,
    appStore,
    localeStore,
    windowStore,
    subStore,
    kernelStore,
    updateStore,
    trafficStore,
    connectionStore,
    logStore,
    serviceStore,
    trayStore,
  } = stores

  const { supportsTray } = usePlatformCapabilities()

  const cleanupFns: Array<() => void> = []

  const checkInitialWindowState = async () => {
    const appWindow = Window.getCurrent()
    try {
      const [visible, minimized] = await Promise.all([
        appWindow.isVisible(),
        appWindow.isMinimized(),
      ])
      windowStore.windowState.isVisible = visible

      if (!visible || minimized) {
        if (router.currentRoute.value.path !== '/blank') {
          windowStore.windowState.lastVisiblePath = router.currentRoute.value.path
          await router.push('/blank')
        }
      } else if (
        visible &&
        router.currentRoute.value.path === '/blank' &&
        windowStore.windowState.lastVisiblePath
      ) {
        await router.push(windowStore.windowState.lastVisiblePath)
      }
    } catch (error) {
      console.error('检查初始窗口状态失败:', error)
    }
  }

  const setupLocaleWatcher = () => {
    const stopWatchingLocale = watch(
      () => localeStore.currentLocale,
      (newLocale) => {
        if (newLocale) {
          localeRef.value = newLocale
        }
      },
      { immediate: true },
    )
    cleanupFns.push(stopWatchingLocale)
  }

  const setupRouteWatcher = () => {
    const stopWatchingRoute = watch(
      () => router.currentRoute.value.path,
      (newPath) => {
        if (newPath === '/blank') {
          appStore.clearMessages()
        }
      },
    )
    cleanupFns.push(stopWatchingRoute)
  }

  const setupBackendEventBridge = () => {
    // 更新可用事件 -> 同步到更新 Store。
    // 原先还会 `mitt.emit('update-available')` 二次转发给 UpdateNotification，
    // 结果后端 emit 要经过 Tauri event -> eventService -> mitt -> 组件共 4 跳；
    // UpdateNotification 现直接订阅同一个 Tauri 事件。
    eventService
      .on(APP_EVENTS.updateAvailable, (payload) => {
        updateStore.applyUpdateInfo(payload)
      })
      .then((unlisten) => cleanupFns.push(unlisten))
      .catch((error) => {
        console.error('注册 update-available 事件失败:', error)
      })

    // 内核健康事件 - 仅记录日志，不向用户弹窗（在 Linux 上检测不准确）
    eventService
      .on(APP_EVENTS.kernelHealth, () => {
        // 仅记录日志，不向用户弹窗（在 Linux 上检测不准确）
      })
      .then((unlisten) => cleanupFns.push(unlisten))
      .catch((error) => {
        console.error('注册 kernel-health 事件失败:', error)
      })

    // `subscription-updated` 由 SubStore 直接订阅（见 stores/subscription/SubStore.ts），
    // 此处不再经 mitt 二次转发。
  }

  const initialize = async () => {
    await themeStore.initializeStore()
    await appStore.initializeStore()

    await subStore.initializeStore()
    // 启动时优先使用 AppConfig.active_config_path（内核实际读取的“权威值”），
    // 再回退到订阅 Store 的高亮项，避免出现“高亮与内核配置不一致”。
    const activeSub = subStore.getActiveSubscription()
    const desiredConfigPath = appStore.activeConfigPath || activeSub?.configPath || null
    if (desiredConfigPath) {
      await subscriptionService.setActiveConfig(desiredConfigPath, {
        useOriginalConfig: activeSub?.useOriginalConfig,
      })
    }

    await localeStore.initializeStore()
    await updateStore.initializeStore()

    setupLocaleWatcher()
    setupRouteWatcher()

    await checkInitialWindowState()

    await kernelStore.initializeStore()
    await logStore.initializeStore()
    cleanupFns.push(() => logStore.cleanupListeners())

    await Promise.allSettled([
      trafficStore.initializeStore(),
      connectionStore.initializeStore(),
      // 服务状态（services-data）只有事件通道、没有 unary 查询命令：
      // 监听器必须在应用启动时就挂上，否则诊断页打开前推过的那一帧就永远拿不到。
      serviceStore.initializeStore(),
    ])

    // 托盘是桌面专属能力：移动端没有系统托盘，
    // 「tray_*」命令在移动端也未注册——不裁剪的话每次启动都会报「命令不存在」。
    if (supportsTray.value) {
      await trayStore.initTray()
    }

    setupBackendEventBridge()
  }

  const cleanup = () => {
    cleanupFns.forEach((fn) => {
      try {
        fn()
      } catch (error) {
        console.error('清理函数执行失败:', error)
      }
    })
    cleanupFns.length = 0
  }

  return { initialize, cleanup }
}
