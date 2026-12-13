import { describe, expect, it } from 'vitest'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

/**
 * 移动端布局的**结构**守护。
 *
 * 这些断言不渲染组件（渲染要挂载 naive-ui 与路由，成本高且脆弱），
 * 而是直接读源码检查关键接线点是否存在——它们的失效方式都是
 * 「有人在重构时把某条接线删掉了」，读源码比渲染更直接。
 */

const read = (relative: string) =>
  readFileSync(fileURLToPath(new URL(relative, import.meta.url)), 'utf8')

const layoutSource = read('./MainLayout.vue')
const homeSource = read('../../views/HomeView.vue')
const tabBarSource = read('./MobileTabBar.vue')

describe('移动端布局接线', () => {
  it('主布局在移动端隐藏侧栏并渲染底部 Tab', () => {
    expect(layoutSource).toContain('v-if="!isMobile"')
    expect(layoutSource).toContain('<AppSidebar')
    expect(layoutSource).toContain('<MobileTabBar v-if="isMobile"')
  })

  it('主布局加载平台能力', () => {
    expect(layoutSource).toContain('usePlatformCapabilities')
    expect(layoutSource).toContain('loadPlatformCapabilities')
  })

  it('底部 Tab 只保留高频页面', () => {
    // 出站 / 规则是低频页面，手机上放不下 8 个入口
    expect(tabBarSource).toContain("key: 'home'")
    expect(tabBarSource).toContain("key: 'subscription'")
    expect(tabBarSource).toContain("key: 'proxy'")
    expect(tabBarSource).toContain("key: 'connections'")
    expect(tabBarSource).toContain("key: 'logs'")
    expect(tabBarSource).toContain("key: 'settings'")
    expect(tabBarSource).not.toContain("key: 'outbounds'")
    expect(tabBarSource).not.toContain("key: 'rules'")
  })

  it('首页在移动端隐藏系统代理与 TUN 卡片（VPN 接管全部流量）', () => {
    expect(homeSource).toContain('v-if="supportsSystemProxy"')
  })

  it('首页主操作在移动端走 VPN 连接 / 断开', () => {
    expect(homeSource).toContain('toggleMobileVpn')
    expect(homeSource).toContain('mobileService.startKernel()')
    expect(homeSource).toContain('mobileService.stopKernel()')
  })
})
