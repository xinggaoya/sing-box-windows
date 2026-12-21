import { describe, expect, it } from 'vitest'
import {
  formatAutoHideOnAutostart,
  formatCloseBehaviorDesc,
  formatCloseBehaviorHide,
  formatMinimizedToTray,
} from './useTrayAreaText'

const echo = (key: string) => key

describe('useTrayAreaText', () => {
  it('routes minimizedToTray to the OS-official term', () => {
    expect(formatMinimizedToTray(echo, 'windows')).toBe('common.minimizedToNotificationArea')
    expect(formatMinimizedToTray(echo, 'macos')).toBe('common.minimizedToMenuBar')
    expect(formatMinimizedToTray(echo, 'linux')).toBe('common.minimizedToTray')
    expect(formatMinimizedToTray(echo, 'unknown')).toBe('common.minimizedToTray')
  })

  it('routes autoHideOnAutostart to the OS-official term', () => {
    expect(formatAutoHideOnAutostart(echo, 'windows')).toBe(
      'setting.startup.autoHideToNotificationAreaOnAutostart',
    )
    expect(formatAutoHideOnAutostart(echo, 'macos')).toBe(
      'setting.startup.autoHideToMenuBarOnAutostart',
    )
    expect(formatAutoHideOnAutostart(echo, 'linux')).toBe(
      'setting.startup.autoHideToTrayOnAutostart',
    )
    expect(formatAutoHideOnAutostart(echo, 'unknown')).toBe(
      'setting.startup.autoHideToTrayOnAutostart',
    )
  })

  it('routes closeBehaviorDesc to the OS-official term', () => {
    expect(formatCloseBehaviorDesc(echo, 'windows')).toBe(
      'setting.startup.closeBehaviorNotificationAreaDesc',
    )
    expect(formatCloseBehaviorDesc(echo, 'macos')).toBe('setting.startup.closeBehaviorMenuBarDesc')
    expect(formatCloseBehaviorDesc(echo, 'linux')).toBe('setting.startup.closeBehaviorDesc')
    expect(formatCloseBehaviorDesc(echo, 'unknown')).toBe('setting.startup.closeBehaviorDesc')
  })

  it('routes closeBehaviorHide to the OS-official term', () => {
    expect(formatCloseBehaviorHide(echo, 'windows')).toBe(
      'setting.startup.closeBehaviorHideNotificationArea',
    )
    expect(formatCloseBehaviorHide(echo, 'macos')).toBe('setting.startup.closeBehaviorHideMenuBar')
    expect(formatCloseBehaviorHide(echo, 'linux')).toBe('setting.startup.closeBehaviorHide')
    expect(formatCloseBehaviorHide(echo, 'unknown')).toBe('setting.startup.closeBehaviorHide')
  })
})
