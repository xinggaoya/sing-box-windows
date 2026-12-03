import { describe, expect, it } from 'vitest'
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
