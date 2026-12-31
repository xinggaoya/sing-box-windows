import type { WifiProxyConfig } from '@/types/generated'

export function createDefaultWifiProxyConfig(): WifiProxyConfig {
  return {
    enabled: false,
    rule_mode: 'disable_on_match',
    action: 'clash_mode',
    when_disconnected: 'keep',
    ssids: [],
    proxy_clash_mode: 'rule',
  }
}

export function normalizeWifiProxyConfig(config: WifiProxyConfig): WifiProxyConfig {
  const seen = new Set<string>()
  const ssids: string[] = []
  for (const raw of config.ssids) {
    const trimmed = raw.trim()
    if (!trimmed || seen.has(trimmed)) continue
    seen.add(trimmed)
    ssids.push(trimmed)
  }

  return {
    enabled: Boolean(config.enabled),
    rule_mode: config.rule_mode,
    action: config.action,
    when_disconnected: config.when_disconnected,
    ssids,
    proxy_clash_mode: config.proxy_clash_mode === 'global' ? 'global' : 'rule',
  }
}

/**
 * 向 SSID 列表追加一个名称（自动去首尾空格并去重）。
 * 返回 `{ next, added }` 方便组件决定是否清空输入框或提示已存在。
 */
export function addSsidToList(
  current: readonly string[],
  candidate: string,
): { next: string[]; added: boolean } {
  const trimmed = candidate.trim()
  if (!trimmed) {
    return { next: [...current], added: false }
  }
  if (current.includes(trimmed)) {
    return { next: [...current], added: false }
  }
  return { next: [...current, trimmed], added: true }
}

export function removeSsidFromList(current: readonly string[], target: string): string[] {
  return current.filter((item) => item !== target)
}

/** 从本机已保存 Wi-Fi 列表中过滤出尚未加入规则的候选项 */
export function filterAvailableSavedSsids(
  savedSsids: readonly string[],
  configuredSsids: readonly string[],
): string[] {
  const configured = new Set(configuredSsids)
  return savedSsids.filter((ssid) => ssid.trim().length > 0 && !configured.has(ssid))
}

export function isWifiProxyConfigEqual(a: WifiProxyConfig, b: WifiProxyConfig): boolean {
  const na = normalizeWifiProxyConfig(a)
  const nb = normalizeWifiProxyConfig(b)
  if (
    na.enabled !== nb.enabled ||
    na.rule_mode !== nb.rule_mode ||
    na.action !== nb.action ||
    na.when_disconnected !== nb.when_disconnected ||
    na.proxy_clash_mode !== nb.proxy_clash_mode ||
    na.ssids.length !== nb.ssids.length
  ) {
    return false
  }
  return na.ssids.every((ssid, idx) => ssid === nb.ssids[idx])
}
