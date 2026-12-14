import { describe, expect, it } from 'vitest'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

/**
 * 移动端布局的**结构**守护。
 *
 * 这些断言不渲染组件（渲染要挂载 naive-ui 与路由，成本高且脆弱），
 * 而是直接读源码检查关键接线点是否存在——它们的失效方式都是
 * 「有人在重构时把某条接线删掉了」，读源码比渲染更直接。
 *
 * ## 为什么用正则而不是 `toContain`
 *
 * 早先用 `expect(source).toContain('v-if="!isMobile"')` 这类断言，
 * 只要源码**任意位置**出现该字符串就通过——接线被拆掉（比如条件改成
 * `v-if="false"`）测试依然绿。这里改为**在元素标签附近匹配属性**，
 * 让断言真正绑定到那一个元素上。
 */

const read = (relative: string) =>
  readFileSync(fileURLToPath(new URL(relative, import.meta.url)), 'utf8')

const layoutSource = read('./MainLayout.vue')
const homeSource = read('../../views/HomeView.vue')
const tabBarSource = read('./MobileTabBar.vue')
const proxySource = read('../../views/ProxyView.vue')

/**
 * 取某个标签起始处往后 `window` 个字符的片段。
 *
 * 用来把断言限定在「这个元素上」，而不是整份文件。
 */
const near = (source: string, tag: string, window = 400): string => {
  const index = source.indexOf(tag)
  expect(index, `源码里应存在 ${tag}`).toBeGreaterThan(-1)
  return source.slice(index, index + window)
}

describe('移动端布局接线', () => {
  it('主布局在移动端隐藏侧栏并渲染底部 Tab', () => {
    // 侧栏：条件里必须含 isMobile，且是「非移动端才显示」
    const sidebar = near(layoutSource, '<AppSidebar')
    expect(sidebar).toMatch(/v-if="[^"]*!isMobile[^"]*"/)

    // 底部 Tab：条件里必须含 isMobile
    const tabBar = near(layoutSource, '<MobileTabBar')
    expect(tabBar).toMatch(/v-if="[^"]*isMobile[^"]*"/)
  })

  it('导航按 isMobile 切换，不依赖能力探测是否成功', () => {
    // 能力探测失败时 isMobile 是兜底值（false）→ 渲染桌面侧栏。
    //
    // 这是刻意的：探测失败实际只发生在「浏览器直连调试但桌面应用没启动」
    // 这类场景，那时保持导航可用比切换到错误的导航更重要。
    // 若这里加上 `capabilitiesLoaded &&`，桌面端探测失败时会连侧栏都没有，
    // 用户无法在页面间导航 —— 那是更严重的功能不可达。
    const sidebar = near(layoutSource, '<AppSidebar')
    expect(sidebar).toMatch(/v-if="[^"]*!isMobile[^"]*"/)
    expect(sidebar).not.toMatch(/v-if="[^"]*capabilitiesLoaded[^"]*"/)

    const tabBar = near(layoutSource, '<MobileTabBar')
    expect(tabBar).toMatch(/v-if="[^"]*isMobile[^"]*"/)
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
    // 两张卡片都要按能力隐藏：系统代理与 TUN 在移动端都由 VPN 接管。
    const controlCards = homeSource.match(/<div[^>]*class="control-card"[^>]*>/g) || []
    expect(controlCards.length).toBeGreaterThanOrEqual(2)

    const gated = controlCards.filter((card) => /v-if="[^"]*supportsSystemProxy[^"]*"/.test(card))
    expect(gated.length).toBe(2)
  })

  it('首页主操作在移动端走 VPN 连接 / 断开', () => {
    expect(homeSource).toContain('toggleMobileVpn')
    expect(homeSource).toContain('mobileService.startKernel()')
    expect(homeSource).toContain('mobileService.stopKernel()')
  })
})

it('出站与规则页在移动端有入口', () => {
  // 底部 Tab 只放 6 个高频页面，出站 / 规则是低频页面 →
  // 必须另有入口，否则移动端**功能不可达**。
  // 它们本来就属于「代理」的子概念，所以从代理页进最自然。
  expect(proxySource).toContain("router.push('/outbounds')")
  expect(proxySource).toContain("router.push('/rules')")
  expect(proxySource).toContain("t('nav.outbounds')")
  expect(proxySource).toContain("t('nav.rules')")
})
