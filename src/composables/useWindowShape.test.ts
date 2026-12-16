import { describe, expect, it } from 'vitest'
import { applyWindowShapeClasses } from './useWindowShape'

describe('applyWindowShapeClasses', () => {
  it('最大化 / 全屏时挂上对应 class', () => {
    const root = document.createElement('html')
    applyWindowShapeClasses(root, { maximized: true, fullscreen: true })
    expect(root.classList.contains('window-maximized')).toBe(true)
    expect(root.classList.contains('window-fullscreen')).toBe(true)
  })

  it('还原时去掉对应 class', () => {
    const root = document.createElement('html')
    applyWindowShapeClasses(root, { maximized: true, fullscreen: true })
    applyWindowShapeClasses(root, { maximized: false, fullscreen: false })
    expect(root.classList.contains('window-maximized')).toBe(false)
    expect(root.classList.contains('window-fullscreen')).toBe(false)
  })
})
