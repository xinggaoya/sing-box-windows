import { computed, ref } from 'vue'
import { systemService } from '@/services/system-service'

/**
 * 平台能力开关
 *
 * ## 为什么需要它
 *
 * 同一套前端要同时跑在桌面（Windows / macOS / Linux）与移动端（安卓 / iOS），
 * 而两者的能力差异不是「样式差异」，而是**功能差异**：
 *
 * | 能力 | 桌面 | 移动端 |
 * | --- | --- | --- |
 * | 系统代理开关 | 有（写注册表 / 网络设置） | 无——VPN 接管全部流量 |
 * | 提权（管理员 / sudo） | 有 | 无 |
 * | 托盘 | 有 | 无 |
 * | 窗口最小化 / 最大化 / 关闭 | 有 | 无——系统提供 |
 * | 应用内更新 | 仅 Windows | 无——走应用商店 |
 * | 内核控制 | 外置进程 | 进程内 libbox + VPN |
 *
 * 这些开关由**后端**给出（`get_platform_capabilities`），前端只按开关显隐，
 * 不用在前端里写 `platform === 'android' ? ... : ...` 的平台分支判断。
 */

/**
 * 后端返回的平台能力集合。
 *
 * 字段名沿用项目跨语言类型的 snake_case 约定（与 ts-rs 生成的类型一致）。
 */
export interface PlatformCapabilities {
  /** 平台标识（windows / macos / linux / android / ios） */
  platform: string
  /** CPU 架构 */
  arch: string
  /** 是否移动端 */
  is_mobile: boolean
  /** 是否支持应用内更新 */
  supports_in_app_update: boolean
  supports_update_check: boolean
  /** 是否支持系统代理开关 */
  supports_system_proxy: boolean
  /** 是否支持提权 */
  supports_privilege_escalation: boolean
  /** 是否支持托盘 */
  supports_tray: boolean
  /** 是否支持窗口控制按钮 */
  supports_window_controls: boolean
  /** 是否支持下载 / 导入内核 */
  supports_kernel_management: boolean
}

/**
 * 探测失败时的兜底。
 *
 * 取「最保守」的一组（即假设什么桌面能力都没有）——宁可少显示入口，
 * 也不要给移动端渲染出点了没反应的桌面按钮。
 */
const FALLBACK: PlatformCapabilities = {
  platform: 'unknown',
  arch: 'unknown',
  is_mobile: false,
  supports_in_app_update: false,
  supports_update_check: false,
  supports_system_proxy: false,
  supports_privilege_escalation: false,
  supports_tray: false,
  supports_window_controls: false,
  supports_kernel_management: false,
}

/**
 * 模块级单例状态。
 *
 * 平台在整个进程生命周期内不变，没必要每个组件各查一次；
 * 用模块级 ref 让所有调用方共享同一份结果与同一次请求。
 */
const capabilities = ref<PlatformCapabilities>({ ...FALLBACK })
const loaded = ref(false)
let pending: Promise<void> | null = null

/** 载入平台能力（并发调用只发一次请求） */
async function loadPlatformCapabilities(): Promise<void> {
  if (loaded.value) return
  if (pending) return pending

  pending = (async () => {
    try {
      const result = await systemService.getPlatformCapabilities()
      capabilities.value = { ...FALLBACK, ...result }
    } catch {
      capabilities.value = { ...FALLBACK }
    } finally {
      loaded.value = true
      pending = null
    }
  })()

  return pending
}

/**
 * 平台能力开关。
 *
 * ```ts
 * const { isMobile, supportsSystemProxy, load } = usePlatformCapabilities()
 * ```
 */
export function usePlatformCapabilities() {
  return {
    capabilities,
    loaded,
    /**
     * 平台能力是否已成功探测。
     *
     * 探测失败时 `isMobile` 会是 `false`（兜底值）——此时**不能**据此渲染
     * 桌面侧栏：移动端探测失败会渲染出一排点了没反应的桌面按钮。
     * 调用方应据此「不渲染任何平台特定导航」。
     */
    capabilitiesLoaded: computed(() => loaded.value),
    isMobile: computed(() => capabilities.value.is_mobile),
    supportsInAppUpdate: computed(() => capabilities.value.supports_in_app_update),
    /** 能否检查更新（桌面端通用；移动端隐藏整个更新板块） */
    supportsUpdateCheck: computed(() => capabilities.value.supports_update_check),
    supportsSystemProxy: computed(() => capabilities.value.supports_system_proxy),
    supportsPrivilegeEscalation: computed(() => capabilities.value.supports_privilege_escalation),
    supportsTray: computed(() => capabilities.value.supports_tray),
    supportsWindowControls: computed(() => capabilities.value.supports_window_controls),
    supportsKernelManagement: computed(() => capabilities.value.supports_kernel_management),
    load: loadPlatformCapabilities,
  }
}

/** 仅供测试：重置单例状态 */
export function __resetPlatformCapabilitiesForTest(): void {
  capabilities.value = { ...FALLBACK }
  loaded.value = false
  pending = null
}
