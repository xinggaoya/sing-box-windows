import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'

/**
 * 服务状态 store 的回归测试。
 *
 * 背景：sing-box 1.14.4 没有 `GetServices` unary 方法，服务列表只能由后端
 * 通过 `services-data` 事件推送。于是有两个必须钉死的行为：
 *
 * 1. **缓存**：事件是边沿触发的，页面挂载前推过的那一帧不能丢——
 *    监听器必须挂在 store（应用级）上，而不是页面挂载时才注册。
 * 2. **精确退订**：页面卸载只能释放自己那一份订阅，
 *    不能把应用级监听一起带走（否则回到页面就再也收不到推送了）。
 */

/** 记录每次注册的事件回调与 unlisten */
type Handler = (payload: unknown) => void
const handlers = new Map<string, Handler>()
const unlistenCalls: string[] = []

/** 让 `listen()` 的 promise 由测试手动兑现（用于制造「注册期间退订」的竞态） */
let deferred: { promise: Promise<void>; resolve: () => void } | null = null

vi.mock('@/services/event-service', () => ({
  eventService: {
    on: vi.fn(async (eventName: string, callback: Handler) => {
      handlers.set(eventName, callback)
      if (deferred) {
        await deferred.promise
      }
      return () => {
        unlistenCalls.push(eventName)
        handlers.delete(eventName)
      }
    }),
  },
}))

const pushServices = (
  services: Array<{
    name: string
    type: string
    running: boolean
    detail: string
    device_count: number | null
  }>,
) => {
  handlers.get('services-data')?.({ services })
}

describe('ServiceStore', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    handlers.clear()
    unlistenCalls.length = 0
    deferred = null
  })

  it('订阅后收到推送会更新缓存，并标记为「已推送」', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    expect(store.received).toBe(false)

    await store.subscribe()
    pushServices([
      {
        name: 'tailscale0',
        type: 'tailscale',
        running: true,
        detail: '3 个设备',
        device_count: null,
      },
    ])

    expect(store.received).toBe(true)
    expect(store.services).toHaveLength(1)
    expect(store.services[0].detail).toBe('3 个设备')
    expect(store.serviceCount).toBe(1)
  })

  it('底层监听只会注册一份（多次订阅不重复注册）', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    await store.subscribe()
    await store.subscribe()

    // 两个监听：`services-data`（收推送）+ `kernel-stopped`（停机时清缓存）
    expect(handlers.size).toBe(2)
  })

  it('页面退订只释放自己那份，应用级监听仍然有效', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    // 应用级（bootstrap）+ 页面级各持一份
    await store.subscribe()
    await store.subscribe()
    store.unsubscribe()

    expect(unlistenCalls).toEqual([])

    pushServices([{ name: 'usb0', type: 'usbip', running: true, detail: '', device_count: 2 }])
    expect(store.services).toHaveLength(1)
  })

  it('引用归零时才真正退订', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    await store.subscribe()
    store.unsubscribe()

    expect(unlistenCalls).toEqual(['services-data', 'kernel-stopped'])
  })

  it('重复退订不会抛错', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    await store.subscribe()
    store.unsubscribe()
    expect(() => store.unsubscribe()).not.toThrow()
    expect(unlistenCalls).toEqual(['services-data', 'kernel-stopped'])
  })

  it('内核停机时清空过期快照（否则界面会继续显示「运行中」的假状态）', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    await store.subscribe()
    pushServices([{ name: 'usb0', type: 'usbip', running: true, detail: '', device_count: 2 }])
    expect(store.received).toBe(true)
    expect(store.services).toHaveLength(1)

    handlers.get('kernel-stopped')?.({})

    expect(store.services).toHaveLength(0)
    expect(store.received).toBe(false)
    expect(store.lastUpdatedAt).toBeNull()
  })

  it('注册期间就退订时不会留下野监听', async () => {
    const { useServiceStore } = await import('@/stores/kernel/ServiceStore')
    const store = useServiceStore()

    let resolveDeferred: () => void = () => {}
    deferred = {
      promise: new Promise<void>((resolve) => {
        resolveDeferred = resolve
      }),
      resolve: () => resolveDeferred(),
    }

    const subscribing = store.subscribe()
    // 订阅还没注册完，组件就被卸载了
    store.unsubscribe()
    resolveDeferred()
    await subscribing

    expect(unlistenCalls).toEqual(['services-data', 'kernel-stopped'])
  })
})
