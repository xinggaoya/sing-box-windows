import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import AppHeader from '@/components/layout/AppHeader.vue'

/**
 * 顶栏窗口按钮的呈现规则
 *
 * macOS 用系统原生红绿灯：顶栏左侧要让出空间，右侧不再画自绘按钮；
 * Windows / Linux 保持自绘的最小化/最大化/关闭按钮。
 *
 * 「模式未知」时一律不画自绘按钮：宁可右上角空一瞬，
 * 也不能在 macOS 上闪出与红绿灯重复的一组按钮。
 */

const baseProps = {
  appName: 'sing-box',
  kernelStatusClass: 'running',
  appStatusLabel: '运行中',
  uploadSpeed: 0,
  downloadSpeed: 0,
  connectionCount: 0,
  isMobile: false,
}

describe('AppHeader 窗口按钮', () => {
  it('自绘模式渲染三个窗口按钮', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'custom' } })
    expect(wrapper.findAll('.window-controls button')).toHaveLength(3)
  })

  it('原生红绿灯模式不渲染窗口按钮', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'native' } })
    expect(wrapper.findAll('.window-controls button')).toHaveLength(0)
  })

  it('模式未知时不渲染窗口按钮（等后端确认后再显示）', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: null } })
    expect(wrapper.findAll('.window-controls button')).toHaveLength(0)
  })

  it('原生红绿灯模式给顶栏左侧留出空间', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'native' } })
    expect(wrapper.attributes('style')).toContain('--traffic-light-inset: 64px')
  })

  it('自绘模式不留白', () => {
    const wrapper = mount(AppHeader, { props: { ...baseProps, controlMode: 'custom' } })
    expect(wrapper.attributes('style')).toContain('--traffic-light-inset: 0px')
  })

  it('移动端即便 controlMode 是 native 也不留红绿灯空白', () => {
    // 移动端没有红绿灯，`native` 只表示「系统不提供窗口按钮」；
    // 若沿用 macOS 的留白语义，标题会被平白挤掉一截。
    const wrapper = mount(AppHeader, {
      props: { ...baseProps, controlMode: 'native', isMobile: true },
    })
    expect(wrapper.attributes('style')).toContain('--traffic-light-inset: 0px')
  })
})
