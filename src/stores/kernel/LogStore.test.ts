import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'

/**
 * 日志流基线重置的回归测试。
 *
 * 上游 SubscribeLog 在首次订阅 / 内核重启 / ClearLogs 后会推 `reset=true` 帧；
 * 后端转成 `log-reset` 事件。前端必须据此清空本地列表，否则重连会重复历史日志、
 * 点击清空内核日志也不会反映到界面。
 */

type Handler = (payload: unknown) => void
const handlers = new Map<string, Handler>()
const unlistenCalls: string[] = []

vi.mock('@/services/event-service', () => ({
  eventService: {
    onLogData: vi.fn(async (callback: Handler) => {
      handlers.set('log-data', callback)
      return () => {
        unlistenCalls.push('log-data')
        handlers.delete('log-data')
      }
    }),
    onLogReset: vi.fn(async (callback: Handler) => {
      handlers.set('log-reset', callback)
      return () => {
        unlistenCalls.push('log-reset')
        handlers.delete('log-reset')
      }
    }),
  },
}))

describe('LogStore', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    handlers.clear()
    unlistenCalls.length = 0
  })

  it('收到 log-reset 时清空日志并记录内核默认日志级别', async () => {
    const { useLogStore } = await import('@/stores/kernel/LogStore')
    const store = useLogStore()
    await store.setupLogListener()

    handlers.get('log-data')?.({ type: 'info', payload: 'before reset', timestamp: 1 })
    expect(store.logs).toHaveLength(1)

    handlers.get('log-reset')?.({ defaultLevel: 'warn' })
    expect(store.logs).toHaveLength(0)
    expect(store.kernelLogLevel).toBe('warn')

    handlers.get('log-data')?.({ type: 'info', payload: 'after reset', timestamp: 2 })
    expect(store.logs).toHaveLength(1)
    expect(store.logs[0].payload).toBe('after reset')
  })

  it('重复初始化只注册一份监听，清理时两个事件都精确退订', async () => {
    const { useLogStore } = await import('@/stores/kernel/LogStore')
    const store = useLogStore()
    await store.setupLogListener()
    await store.setupLogListener()
    expect(handlers.size).toBe(2)

    store.cleanupListeners()
    expect(handlers.size).toBe(0)
    expect(unlistenCalls.sort()).toEqual(['log-data', 'log-reset'])
  })
})
