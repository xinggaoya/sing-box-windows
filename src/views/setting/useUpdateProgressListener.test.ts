import { beforeEach, describe, expect, it, vi } from 'vitest'
import { APP_EVENTS, type AppEventPayloads } from '@/constants/events'
import { eventService } from '@/services/event-service'
import { useUpdateProgressListener } from './useUpdateProgressListener'

vi.mock('@/services/event-service', () => ({
  eventService: {
    on: vi.fn(),
  },
}))

type UpdatePayload = AppEventPayloads[typeof APP_EVENTS.updateProgress]
type UpdateListener = (payload: UpdatePayload) => void

describe('useUpdateProgressListener', () => {
  let capturedListener: UpdateListener | null = null
  const unlisten = vi.fn()

  const setup = async (platformOs: string) => {
    const store = {
      platformOs,
      updateState: { status: 'downloading' as string | undefined, progress: 0 },
      updateProgress: vi.fn(),
    }
    const message = { success: vi.fn(), error: vi.fn() }
    const t = vi.fn((key: string) => `T:${key}`)
    const { setupUpdateProgressListener, cleanupUpdateProgressListener } =
      useUpdateProgressListener({ message, updateStore: store, t })

    await setupUpdateProgressListener()

    return { store, message, t, cleanupUpdateProgressListener }
  }

  beforeEach(() => {
    capturedListener = null
    unlisten.mockReset()
    vi.mocked(eventService.on).mockReset()
    vi.mocked(eventService.on).mockImplementation(async (_event, callback) => {
      capturedListener = callback as UpdateListener
      return unlisten
    })
  })

  it('macOS 挂载安装镜像后使用拖拽安装提示文案', async () => {
    const { store, t, cleanupUpdateProgressListener } = await setup('macos')

    capturedListener?.({ status: 'installing', progress: 100, message: '挂载安装镜像' })

    expect(t).toHaveBeenCalledWith('setting.update.installStartedMacos')
    expect(store.updateProgress).toHaveBeenCalledWith(
      'installing',
      100,
      'T:setting.update.installStartedMacos',
    )

    cleanupUpdateProgressListener()
    expect(unlisten).toHaveBeenCalledTimes(1)
  })

  it('非 macOS 安装阶段仍使用通用安装提示文案', async () => {
    const { store, t, cleanupUpdateProgressListener } = await setup('windows')

    capturedListener?.({ status: 'installing', progress: 100, message: '安装程序已启动' })

    expect(t).toHaveBeenCalledWith('setting.update.installStarted')
    expect(store.updateProgress).toHaveBeenCalledWith(
      'installing',
      100,
      'T:setting.update.installStarted',
    )

    cleanupUpdateProgressListener()
  })
})
