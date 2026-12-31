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
  supports_wifi_proxy_switch: true,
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
  supports_wifi_proxy_switch: false,
}

describe('usePlatformCapabilities', () => {
  beforeEach(() => {
    __resetPlatformCapabilitiesForTest()
    mockGet.mockReset()
  })

  it('桌面端保留全部桌面能力', async () => {
    mockGet.mockResolvedValue(DESKTOP)
    const {
      load,
      isMobile,
      supportsSystemProxy,
      supportsTray,
      supportsWindowControls,
      supportsWifiProxySwitch,
    } = usePlatformCapabilities()

    await load()

    expect(isMobile.value).toBe(false)
    expect(supportsSystemProxy.value).toBe(true)
    expect(supportsTray.value).toBe(true)
    expect(supportsWindowControls.value).toBe(true)
    expect(supportsWifiProxySwitch.value).toBe(true)
  })

  it('移动端关闭桌面专属能力', async () => {
    mockGet.mockResolvedValue(MOBILE)
    const {
      load,
      isMobile,
      supportsSystemProxy,
      supportsTray,
      supportsWindowControls,
      supportsWifiProxySwitch,
    } = usePlatformCapabilities()

    await load()

    expect(isMobile.value).toBe(true)
    expect(supportsSystemProxy.value).toBe(false)
    expect(supportsTray.value).toBe(false)
    expect(supportsWindowControls.value).toBe(false)
    expect(supportsWifiProxySwitch.value).toBe(false)
  })

  it('探测失败时按桌面端兜底（不丢桌面功能）', async () => {
    // 取舍：桌面是本应用主平台，探测失败只可能是 IPC 异常。
    // 若按「什么能力都没有」兜底，桌面用户会丢失托盘、内核下载、更新入口，
    // 这是真实的功能回归；而移动端探测失败时 IPC 已经不通，应用本就没有可用功能。
    mockGet.mockRejectedValue(new Error('invoke failed'))
    const { load, isMobile, supportsSystemProxy, supportsTray, capabilitiesLoaded } =
      usePlatformCapabilities()

    await load()

    expect(isMobile.value).toBe(false)
    expect(supportsSystemProxy.value).toBe(true)
    expect(supportsTray.value).toBe(true)
    // 探测「结束」与探测「成功」是两件事：失败也算结束（不再重复请求），
    // 但 `capabilitiesLoaded` 必须保持 false，让需要真实能力的 UI 走保守分支。
    expect(capabilitiesLoaded.value).toBe(false)
  })

  it('把平台标识写到 html 的 os-* class 上（供平台样式使用）', async () => {
    mockGet.mockResolvedValue({ ...DESKTOP, platform: 'linux' })
    const { load } = usePlatformCapabilities()

    await load()

    expect(document.documentElement.classList.contains('os-linux')).toBe(true)
    expect(document.documentElement.classList.contains('os-windows')).toBe(false)
  })

  it('探测失败时不挂任何 os-* class', async () => {
    mockGet.mockRejectedValue(new Error('invoke failed'))
    const { load } = usePlatformCapabilities()

    await load()

    for (const os of ['windows', 'macos', 'linux', 'android', 'ios']) {
      expect(document.documentElement.classList.contains(`os-${os}`)).toBe(false)
    }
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
