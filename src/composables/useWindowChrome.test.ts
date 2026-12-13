import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  TRAFFIC_LIGHT_INSET,
  shouldRenderCustomControls,
  trafficLightInset,
} from '@/composables/useWindowChrome'

/**
 * 窗口按钮模式 → 顶栏表现的映射
 *
 * macOS 用系统原生红绿灯（顶栏左侧要留出空间、右侧不再画自绘按钮）；
 * Windows / Linux 继续用自绘的最小化/最大化/关闭按钮。
 *
 * 「模式未知」时一律按「不画自绘按钮、不留白」处理：
 * 宁可顶栏右上角空一瞬，也不能在 macOS 上闪出与红绿灯重复的按钮。
 */

describe('trafficLightInset', () => {
  it('原生红绿灯模式留出左侧空间', () => {
    expect(trafficLightInset('native')).toBe(TRAFFIC_LIGHT_INSET)
  })

  it('自绘与未知模式不留白', () => {
    expect(trafficLightInset('custom')).toBe(0)
    expect(trafficLightInset(null)).toBe(0)
  })
})

describe('shouldRenderCustomControls', () => {
  it('仅自绘模式渲染窗口按钮', () => {
    expect(shouldRenderCustomControls('custom')).toBe(true)
  })

  it('原生红绿灯与未知模式都不渲染（避免重复按钮）', () => {
    expect(shouldRenderCustomControls('native')).toBe(false)
    expect(shouldRenderCustomControls(null)).toBe(false)
  })
})

/**
 * 后端模式读取
 *
 * 这一段是「用户能不能关掉窗口」的最后一道防线：后端命令失败、返回异常值，
 * 或者前端还没拿到结果时，都必须落到「自绘窗口按钮」——自绘按钮在任何平台
 * 都可用，回退成原生模式反而可能让窗口既没有红绿灯也没有关闭入口。
 */
const { getWindowControlMode } = vi.hoisted(() => ({ getWindowControlMode: vi.fn() }))

vi.mock('@/services/system-service', () => ({
  systemService: {
    getWindowControlMode: () => getWindowControlMode(),
  },
}))

/**
 * 平台能力开关。
 *
 * 默认模拟「桌面端、探测成功」——绝大多数用例关心的是窗口按钮模式的回退逻辑。
 * 需要验证移动端短路行为的用例单独覆盖（见下方）。
 */
const platformCapabilities = vi.hoisted(() => ({
  capabilitiesLoaded: { value: true },
  supportsWindowControls: { value: true },
}))

vi.mock('@/composables/usePlatformCapabilities', () => ({
  usePlatformCapabilities: () => ({
    capabilitiesLoaded: platformCapabilities.capabilitiesLoaded,
    supportsWindowControls: platformCapabilities.supportsWindowControls,
  }),
}))

/** 模块级状态在测试间需要隔离，否则前一个用例的结果会污染下一个 */
async function freshComposable() {
  vi.resetModules()
  // 默认：桌面端、探测成功
  platformCapabilities.capabilitiesLoaded.value = true
  platformCapabilities.supportsWindowControls.value = true
  return import('@/composables/useWindowChrome')
}

describe('useWindowChrome.load', () => {
  beforeEach(() => {
    getWindowControlMode.mockReset()
    vi.spyOn(console, 'warn').mockImplementation(() => {})
  })

  it('后端返回 native 时采用系统红绿灯', async () => {
    getWindowControlMode.mockResolvedValue('native')
    const { useWindowChrome } = await freshComposable()
    const { mode, load } = useWindowChrome()

    await load()

    expect(mode.value).toBe('native')
  })

  it('后端请求失败时回退为自绘窗口按钮', async () => {
    getWindowControlMode.mockRejectedValue(new Error('状态未注册'))
    const { useWindowChrome } = await freshComposable()
    const { mode, load } = useWindowChrome()

    await load()

    expect(mode.value).toBe('custom')
  })

  it('后端返回无法识别的值时回退为自绘窗口按钮', async () => {
    getWindowControlMode.mockResolvedValue('weird')
    const { useWindowChrome } = await freshComposable()
    const { mode, load } = useWindowChrome()

    await load()

    expect(mode.value).toBe('custom')
  })

  it('重复调用只请求一次', async () => {
    getWindowControlMode.mockResolvedValue('custom')
    const { useWindowChrome } = await freshComposable()
    const { load } = useWindowChrome()

    await load()
    await load()

    expect(getWindowControlMode).toHaveBeenCalledTimes(1)
  })
})

describe('移动端短路', () => {
  it('移动端（探测成功、无窗口控件能力）不请求后端，直接用原生模式', async () => {
    vi.resetModules()
    platformCapabilities.capabilitiesLoaded.value = true
    platformCapabilities.supportsWindowControls.value = false
    const { useWindowChrome } = await import('@/composables/useWindowChrome')

    const { mode, load } = useWindowChrome()
    await load()

    expect(mode.value).toBe('native')
    expect(getWindowControlMode).not.toHaveBeenCalled()
  })

  it('能力探测失败时仍走后端查询（不能因为兜底值丢掉自绘按钮）', async () => {
    vi.resetModules()
    platformCapabilities.capabilitiesLoaded.value = false
    platformCapabilities.supportsWindowControls.value = false
    getWindowControlMode.mockResolvedValue('custom')
    const { useWindowChrome } = await import('@/composables/useWindowChrome')

    const { mode, load } = useWindowChrome()
    await load()

    expect(getWindowControlMode).toHaveBeenCalled()
    expect(mode.value).toBe('custom')
  })
})
