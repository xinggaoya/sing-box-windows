import { ref, type Ref } from 'vue'
import { systemService } from '@/services/system-service'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'

/**
 * 窗口控制按钮（最小化 / 最大化 / 关闭）由谁提供。
 *
 * `native` = 系统原生（macOS 红绿灯），`custom` = 前端自绘（Windows / Linux）。
 * 与后端 `window_control_mode_label()` 的取值一一对应。
 */
export type WindowControlMode = 'native' | 'custom'

/**
 * macOS 原生红绿灯额外需要的左侧留白（px）。
 *
 * 红绿灯占窗口左侧约 13~65px，顶栏基础内边距为 16px，因此额外让出 64px，
 * 合计 80px，给 logo 与应用名留出足够余量（红绿灯位置可被系统调整，
 * 余量宁多勿少）。
 */
export const TRAFFIC_LIGHT_INSET = 64

/** 模式 → 顶栏左侧额外留白；未知模式按 0 处理 */
export function trafficLightInset(mode: WindowControlMode | null): number {
  return mode === 'native' ? TRAFFIC_LIGHT_INSET : 0
}

/**
 * 是否渲染自绘窗口按钮。
 *
 * 未知模式不渲染：后端命令失败或尚未返回时，顶栏右上角空一瞬即可，
 * 绝不能在 macOS 上闪出与系统红绿灯重复的按钮。
 */
export function shouldRenderCustomControls(mode: WindowControlMode | null): boolean {
  return mode === 'custom'
}

// 窗口控制模式在运行期不会变化，全应用共用一份。
// 注意：这是模块级状态，测试里需要 `vi.resetModules()` 做隔离。
const mode = ref<WindowControlMode | null>(null)

export function useWindowChrome(): {
  mode: Ref<WindowControlMode | null>
  load: () => Promise<void>
} {
  const {
    capabilitiesLoaded,
    supportsWindowControls,
    load: loadPlatformCapabilities,
  } = usePlatformCapabilities()
  /**
   * 读取后端给出的窗口控制模式。
   *
   * 失败一律回退为「自绘窗口按钮」—— 自绘按钮在任何平台都可用，
   * 回退成原生模式反而可能让窗口既没有红绿灯也没有关闭入口。
   */
  const load = async () => {
    if (mode.value !== null) return

    // 必须**先等能力探测结束**再判断。
    //
    // 这个函数由 `MainLayout.onMounted` 调用，而子组件的 onMounted 早于
    // `App.onMounted` 里的 bootstrap —— 调用点就算把探测写在前面，
    // 也只是「发起了请求」而不是「拿到了结果」。少了这一行，
    // `capabilitiesLoaded` 恒为 false，短路判断形同虚设，
    // 移动端每次启动都会去调桌面专属的 `get_window_control_mode`。
    await loadPlatformCapabilities()

    // 移动端没有桌面窗口控制按钮，系统直接提供返回/关闭。
    // 「get_window_control_mode」是桌面专属命令，移动端未注册——
    // 这里必须先按能力短路，否则每次启动都会打一条「命令不存在」的错误。
    //
    // 注意要**同时**要求「探测成功」：探测失败时能力开关是保守兜底值，
    // 此时直接判成 native 会让 Windows / Linux 桌面端丢掉自绘的窗口按钮。
    if (capabilitiesLoaded.value && !supportsWindowControls.value) {
      mode.value = 'native'
      return
    }

    try {
      const raw = await systemService.getWindowControlMode()
      mode.value = raw === 'native' ? 'native' : 'custom'
    } catch (error) {
      console.warn('获取窗口控制模式失败，回退为自绘窗口按钮:', error)
      mode.value = 'custom'
    }
  }

  return { mode, load }
}
