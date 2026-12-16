import { Window } from '@tauri-apps/api/window'

export interface WindowShapeState {
  maximized: boolean
  fullscreen: boolean
}

/**
 * 把窗口形状状态写到 `<html>` 的 class 上。
 *
 * Linux 的圆角窗口由页面 CSS 裁出来（`html.os-linux body { clip-path: ... }`），
 * 最大化或全屏时必须去掉裁剪，否则屏幕四角会露出透明缺口。
 */
export function applyWindowShapeClasses(root: HTMLElement, state: WindowShapeState): void {
  root.classList.toggle('window-maximized', state.maximized)
  root.classList.toggle('window-fullscreen', state.fullscreen)
}

/**
 * 监听窗口尺寸变化（最大化 / 还原 / 全屏 / 退出全屏）并同步 class。
 *
 * 返回取消监听的函数；在浏览器调试等拿不到 Tauri 窗口的环境里返回空函数。
 */
export async function watchWindowShape(): Promise<() => void> {
  const root = document.documentElement
  let active = true

  try {
    const appWindow = Window.getCurrent()
    const sync = async () => {
      try {
        const [maximized, fullscreen] = await Promise.all([
          appWindow.isMaximized(),
          appWindow.isFullscreen(),
        ])
        if (active) applyWindowShapeClasses(root, { maximized, fullscreen })
      } catch (error) {
        console.warn('读取窗口形状状态失败:', error)
      }
    }

    await sync()
    const unlisten = await appWindow.onResized(() => {
      void sync()
    })
    return () => {
      active = false
      unlisten()
    }
  } catch (error) {
    console.warn('监听窗口形状变化失败:', error)
    return () => {
      active = false
    }
  }
}
