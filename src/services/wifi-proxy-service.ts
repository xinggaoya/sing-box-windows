import { invokeWithAppContext } from './invoke-client'
import type { WifiProxyConfig, WifiStatus } from '@/types/generated'

/**
 * Windows Wi-Fi 自动切换代理服务封装。
 *
 * 所有命令仅在桌面端注册，前端通过 `usePlatformCapabilities().supportsWifiProxySwitch`
 * 决定是否挂载对应设置入口。
 */
export const wifiProxyService = {
  getWifiProxyConfig() {
    return invokeWithAppContext<WifiProxyConfig>('get_wifi_proxy_config', undefined, {
      skipDataRestore: true,
    })
  },

  saveWifiProxyConfig(config: WifiProxyConfig) {
    return invokeWithAppContext<WifiStatus>(
      'save_wifi_proxy_config',
      { config },
      { skipDataRestore: true },
    )
  },

  getWifiStatus() {
    return invokeWithAppContext<WifiStatus>('get_wifi_status', undefined, {
      skipDataRestore: true,
    })
  },

  applyWifiProxyPolicy() {
    return invokeWithAppContext<WifiStatus>('apply_wifi_proxy_policy', undefined, {
      skipDataRestore: true,
    })
  },
}
