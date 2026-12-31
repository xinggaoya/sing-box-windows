import { describe, expect, it } from 'vitest'
import {
  addSsidToList,
  createDefaultWifiProxyConfig,
  filterAvailableSavedSsids,
  isWifiProxyConfigEqual,
  normalizeWifiProxyConfig,
  removeSsidFromList,
} from './wifi-proxy-form'

describe('wifi-proxy-form', () => {
  it('添加 SSID 时自动去空格并防止重复', () => {
    const first = addSsidToList([], '  Home_5G  ')
    expect(first.added).toBe(true)
    expect(first.next).toEqual(['Home_5G'])

    const dup = addSsidToList(first.next, 'Home_5G')
    expect(dup.added).toBe(false)
    expect(dup.next).toEqual(['Home_5G'])

    const blank = addSsidToList(first.next, '   ')
    expect(blank.added).toBe(false)
    expect(blank.next).toEqual(['Home_5G'])
  })

  it('删除 SSID 只移除目标项并保持其余顺序', () => {
    expect(removeSsidFromList(['Home_5G', 'Office', 'Cafe'], 'Office')).toEqual(['Home_5G', 'Cafe'])
  })

  it('已保存 Wi-Fi 列表过滤掉已添加项与空串', () => {
    expect(filterAvailableSavedSsids(['Home_5G', 'Office', '', 'Starbucks'], ['Home_5G'])).toEqual([
      'Office',
      'Starbucks',
    ])
  })

  it('归一化配置收敛 proxy_clash_mode 并清洗 SSID 列表', () => {
    const normalized = normalizeWifiProxyConfig({
      ...createDefaultWifiProxyConfig(),
      enabled: true,
      ssids: [' Home_5G ', '', 'Home_5G', '办公室WiFi'],
      proxy_clash_mode: 'direct',
    })

    expect(normalized.ssids).toEqual(['Home_5G', '办公室WiFi'])
    expect(normalized.proxy_clash_mode).toBe('rule')
  })

  it('脏检查在语义等价时返回 true，任意字段变化时返回 false', () => {
    const a = createDefaultWifiProxyConfig()
    const b = createDefaultWifiProxyConfig()
    expect(isWifiProxyConfigEqual(a, b)).toBe(true)

    expect(isWifiProxyConfigEqual(a, { ...b, action: 'kernel_power' })).toBe(false)
    expect(isWifiProxyConfigEqual(a, { ...b, ssids: ['Home_5G'] })).toBe(false)
  })
})
