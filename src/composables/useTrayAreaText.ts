import { computed } from 'vue'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'

export type TranslateFn = (key: string, params?: Record<string, string | number>) => string

/**
 * 按当前操作系统返回「最小化到驻留区域」文案。
 *
 * 所有 key 必须以静态字面量传给 `t(...)`，便于 `scripts/check-i18n.mjs` 静态抽取校验。
 */
export function formatMinimizedToTray(t: TranslateFn, platform: string): string {
  if (platform === 'windows') return t('common.minimizedToNotificationArea')
  if (platform === 'macos') return t('common.minimizedToMenuBar')
  return t('common.minimizedToTray')
}

export function formatAutoHideOnAutostart(t: TranslateFn, platform: string): string {
  if (platform === 'windows') return t('setting.startup.autoHideToNotificationAreaOnAutostart')
  if (platform === 'macos') return t('setting.startup.autoHideToMenuBarOnAutostart')
  return t('setting.startup.autoHideToTrayOnAutostart')
}

export function formatCloseBehaviorDesc(t: TranslateFn, platform: string): string {
  if (platform === 'windows') return t('setting.startup.closeBehaviorNotificationAreaDesc')
  if (platform === 'macos') return t('setting.startup.closeBehaviorMenuBarDesc')
  return t('setting.startup.closeBehaviorDesc')
}

export function formatCloseBehaviorHide(t: TranslateFn, platform: string): string {
  if (platform === 'windows') return t('setting.startup.closeBehaviorHideNotificationArea')
  if (platform === 'macos') return t('setting.startup.closeBehaviorHideMenuBar')
  return t('setting.startup.closeBehaviorHide')
}

/**
 * 响应式读取平台能力并返回对应的驻留区域文案。
 *
 * - Windows: 通知区域 / Notification Area
 * - macOS: 菜单栏 / Menu Bar
 * - Linux / 兜底: 系统托盘 / System Tray
 */
export function useTrayAreaText(t: TranslateFn) {
  const { capabilities, load } = usePlatformCapabilities()

  return {
    minimizedToTrayText: computed(() => formatMinimizedToTray(t, capabilities.value.platform)),
    autoHideOnAutostartText: computed(() =>
      formatAutoHideOnAutostart(t, capabilities.value.platform),
    ),
    closeBehaviorDescText: computed(() => formatCloseBehaviorDesc(t, capabilities.value.platform)),
    closeBehaviorHideText: computed(() => formatCloseBehaviorHide(t, capabilities.value.platform)),
    loadPlatformCapabilities: load,
  }
}
