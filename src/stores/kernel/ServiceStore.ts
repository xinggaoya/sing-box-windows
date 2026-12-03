import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import { eventService } from '@/services/event-service'
import { APP_EVENTS } from '@/constants/events'
import type { Service } from '@/types/generated/Service'
import type { ServicesDataPayload } from '@/types/events'

/**
 * 内核服务状态（Tailscale / USB-IP / OpenConnect / OpenVPN）
 *
 * ## 为什么是「事件推送」而不是「调命令取」
 *
 * sing-box 1.14.4 官方 gRPC API **没有** `GetServices` 这个 unary 方法，
 * 后端的 `get_services` 命令已被删除。服务状态只能从四条 server-streaming 里读，
 * 由后端聚合成一份列表后 emit `services-data` 事件推给前端。
 *
 * ## 为什么要有 store 缓存
 *
 * 事件是「边沿触发」的：内核启动后推过一次 `services-data`，若此时诊断页还没打开，
 * 页面挂载时就再也等不到那一帧（上游不会为新订阅者补发历史帧）。
 * 因此沿用项目里 `connections-data` 的做法——**监听器挂在应用级 store 上**，
 * 由 bootstrap 在启动时注册，缓存始终是最新的一份；
 * 页面只负责读缓存 + 在自己挂载期间追加一份订阅。
 *
 * 退订语义：`eventService.on()` 返回的是**精确 unlisten**（只移除本次注册的那个），
 * 这里用引用计数管理：应用级（bootstrap）与页面级各持一份，
 * 页面卸载只释放自己那一份，不会把应用级的监听一起带走。
 */
export const useServiceStore = defineStore('service', () => {
  /** 最近一次推送的服务列表 */
  const services = ref<Service[]>([])
  /** 是否已经收到过推送（用于区分「还没推送」与「确实没有服务」） */
  const received = ref(false)
  /** 最近一次推送的时间戳（毫秒） */
  const lastUpdatedAt = ref<number | null>(null)

  /** 底层事件监听句柄：`eventService.on()` 返回的精确 unlisten */
  let unlisten: (() => void) | null = null
  /** `kernel-stopped` 监听句柄：内核停机时用来清掉过期的服务快照 */
  let unlistenStopped: (() => void) | null = null
  /** 注册中的监听 Promise：避免并发 subscribe 重复注册 */
  let pending: Promise<void> | null = null
  /** 订阅者计数（应用级 + 页面级） */
  let subscribers = 0

  const applyPayload = (payload: ServicesDataPayload) => {
    services.value = Array.isArray(payload?.services) ? payload.services : []
    received.value = true
    lastUpdatedAt.value = Date.now()
  }

  const ensureListener = async () => {
    if (unlisten) return
    if (!pending) {
      pending = (async () => {
        const offData = await eventService.on(
          APP_EVENTS.servicesData,
          (payload: ServicesDataPayload) => {
            applyPayload(payload)
          },
        )
        const offStopped = await eventService.on(APP_EVENTS.kernelStopped, () => {
          // 内核停机后上一轮的服务快照立即失效：
          // 内核不会再推新帧，留着旧值只会让界面显示「运行中」的假状态。
          services.value = []
          received.value = false
          lastUpdatedAt.value = null
        })
        unlisten = offData
        unlistenStopped = offStopped
        // 注册期间订阅者可能已经全部退订（例如组件在 await 期间被卸载）：
        // 此时立即精确退订，避免留下一个没人用的野监听。
        if (subscribers === 0) {
          offData()
          offStopped()
          unlisten = null
          unlistenStopped = null
        }
      })().finally(() => {
        pending = null
      })
    }
    await pending
  }

  /**
   * 订阅服务状态推送（引用计数）。
   *
   * 重复调用是安全的：底层监听只会存在一份。
   */
  const subscribe = async () => {
    subscribers += 1
    await ensureListener()
  }

  /**
   * 释放一次订阅；引用归零时精确退订底层监听。
   */
  const unsubscribe = () => {
    subscribers = Math.max(0, subscribers - 1)
    if (subscribers > 0) return
    unlisten?.()
    unlisten = null
    unlistenStopped?.()
    unlistenStopped = null
  }

  const initializeStore = async () => {
    await subscribe()
  }

  /** 服务条目数 */
  const serviceCount = computed(() => services.value.length)

  return {
    services,
    received,
    lastUpdatedAt,
    serviceCount,
    subscribe,
    unsubscribe,
    initializeStore,
    applyPayload,
  }
})
