import { describe, it, expect, beforeEach, vi } from 'vitest'
import { useRouteRules } from '@/composables/useRouteRules'
import type { RouteRule } from '@/types/generated/RouteRule'

/**
 * 规则页取数逻辑的回归测试。
 *
 * 核心修复点：**「加载失败」与「没有规则」必须是两种不同的状态**。
 * 修复前两者都渲染成「暂无规则」，用户看到的是「我没配规则」，
 * 实际上可能是活动配置文件丢了 / JSON 坏了 / 用的是订阅原始配置。
 */

const getRouteRules = vi.fn()

vi.mock('@/services/proxy-service', () => ({
  proxyService: {
    getRouteRules: () => getRouteRules(),
  },
}))

const rule = (index: number, action: string): RouteRule => ({
  index,
  action,
  outbound: 'direct',
  matchers: [{ kind: 'domain', values: ['example.com'] }],
  raw: '{"action":"route"}',
})

describe('useRouteRules', () => {
  beforeEach(() => {
    getRouteRules.mockReset()
  })

  it('取到规则时填充列表且没有错误', async () => {
    getRouteRules.mockResolvedValue({ rules: [rule(0, 'route'), rule(1, 'reject')] })

    const { rules, error, loading, refresh } = useRouteRules()
    await refresh()

    expect(loading.value).toBe(false)
    expect(error.value).toBeNull()
    expect(rules.value).toHaveLength(2)
    expect(rules.value[1].action).toBe('reject')
  })

  it('取到空列表时是「没有规则」，不是错误', async () => {
    getRouteRules.mockResolvedValue({ rules: [] })

    const { rules, error, refresh } = useRouteRules()
    await refresh()

    expect(rules.value).toEqual([])
    expect(error.value).toBeNull()
  })

  it('取数失败时保留后端原因，不能退化成空列表', async () => {
    getRouteRules.mockRejectedValue(new Error('活动配置文件不存在: C:/config.json'))

    const { rules, error, loading, refresh } = useRouteRules()
    await refresh()

    expect(loading.value).toBe(false)
    expect(rules.value).toEqual([])
    expect(error.value).toContain('活动配置文件不存在')
  })

  it('刷新前会清掉上一次的错误', async () => {
    getRouteRules.mockRejectedValueOnce(new Error('boom'))
    getRouteRules.mockResolvedValueOnce({ rules: [rule(0, 'route')] })

    const { error, refresh } = useRouteRules()
    await refresh()
    expect(error.value).toContain('boom')

    await refresh()
    expect(error.value).toBeNull()
  })

  it('并发刷新时只发一次请求', async () => {
    getRouteRules.mockResolvedValue({ rules: [] })

    const { refresh } = useRouteRules()
    await Promise.all([refresh(), refresh()])

    expect(getRouteRules).toHaveBeenCalledTimes(1)
  })
})
