import { describe, expect, it, vi, beforeEach } from 'vitest'
import {
  usePlatformCapabilities,
  __resetPlatformCapabilitiesForTest,
} from './usePlatformCapabilities'
import { systemService } from '@/services/system-service'

vi.mock('@/services/system-service', () => ({
  systemService: {
    getPlatformCapabilities: vi.fn(),
  },
}))

const mockGet = vi.mocked(systemService.getPlatformCapabilities)

const DESKTOP = {
  platform: 'windows',
  arch: 'amd64',
  is_mobile: false,
  supports_in_app_update: true,
  supports_update_check: true,
  supports_system_proxy: true,
  supports_privilege_escalation: true,
  supports_tray: true,
  supports_window_controls: true,
  supports_kernel_management: true,
}

const MOBILE = {
  platform: 'android',
  arch: 'arm64',
  is_mobile: true,
  supports_in_app_update: false,
  supports_update_check: false,
  supports_system_proxy: false,
  supports_privilege_escalation: false,
  supports_tray: false,
  supports_window_controls: false,
  supports_kernel_management: false,
}

describe('usePlatformCapabilities', () => {
  beforeEach(() => {
    __resetPlatformCapabilitiesForTest()
    mockGet.mockReset()
  })

  it('桌面端保留全部桌面能力', async () => {
    mockGet.mockResolvedValue(DESKTOP)
    const { load, isMobile, supportsSystemProxy, supportsTray, supportsWindowControls } =
      usePlatformCapabilities()

    await load()

    expect(isMobile.value).toBe(false)
    expect(supportsSystemProxy.value).toBe(true)
    expect(supportsTray.value).toBe(true)
    expect(supportsWindowControls.value).toBe(true)
  })

  it('移动端关闭桌面专属能力', async () => {
    mockGet.mockResolvedValue(MOBILE)
    const { load, isMobile, supportsSystemProxy, supportsTray, supportsWindowControls } =
      usePlatformCapabilities()

    await load()

    expect(isMobile.value).toBe(true)
    expect(supportsSystemProxy.value).toBe(false)
    expect(supportsTray.value).toBe(false)
    expect(supportsWindowControls.value).toBe(false)
  })

  it('探测失败时按最保守能力兜底（不渲染桌面入口）', async () => {
    mockGet.mockRejectedValue(new Error('invoke failed'))
    const { load, isMobile, supportsSystemProxy } = usePlatformCapabilities()

    await load()

    expect(isMobile.value).toBe(false)
    expect(supportsSystemProxy.value).toBe(false)
  })

  it('并发调用只发一次请求', async () => {
    mockGet.mockResolvedValue(DESKTOP)
    const { load } = usePlatformCapabilities()

    await Promise.all([load(), load(), load()])

    expect(mockGet).toHaveBeenCalledTimes(1)
  })

  it('已加载后重复调用不再发请求', async () => {
    mockGet.mockResolvedValue(DESKTOP)
    const { load } = usePlatformCapabilities()

    await load()
    await load()

    expect(mockGet).toHaveBeenCalledTimes(1)
  })
})
