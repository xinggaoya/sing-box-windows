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
 * | 应用内更新 | Windows / macOS（挂载 DMG 后拖拽）/ Android | 无——走应用商店 |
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
  /** 是否支持按 Wi-Fi 自动切换代理（Windows 专属） */
  supports_wifi_proxy_switch: boolean
}

/**
 * 探测失败时的兜底：**按桌面端处理**。
 *
 * 取舍的根据是「两种失败各自的后果」：
 * - 桌面端探测失败若按最保守兜底，会丢掉托盘、内核下载、更新入口——
 *   而桌面是本应用的主平台，这是真实的**功能回归**；
 * - 移动端探测失败时，`is_mobile` 也只能是 false，但此时 IPC 已经
 *   不通（能力探测本身是一条普通命令），应用本来就没有可用功能。
 *
 * 所以宁可让「移动端探测失败」显示桌面 UI，也不要让「桌面端探测失败」
 * 丢功能。探测失败真实只发生在「浏览器直连调试但桌面应用没启动」。
 *
 * `supports_in_app_update` 仍为 false：平台未知时不能假定为 true
 * （Windows / macOS 支持应用内下载，但兜底值仍需保守）。
 */
const FALLBACK: PlatformCapabilities = {
  platform: 'unknown',
  arch: 'unknown',
  is_mobile: false,
  supports_in_app_update: false,
  supports_update_check: true,
  supports_system_proxy: true,
  supports_privilege_escalation: true,
  supports_tray: true,
  // true = 需要自绘窗口按钮。平台未知时先自绘：自绘在任何平台都可用，
  // 而误判成 native 会让桌面窗口既没有原生红绿灯也没有自绘按钮。
  supports_window_controls: true,
  supports_kernel_management: true,
  supports_wifi_proxy_switch: false,
}

/**
 * 模块级单例状态。
 *
 * 平台在整个进程生命周期内不变，没必要每个组件各查一次；
 * 用模块级 ref 让所有调用方共享同一份结果与同一次请求。
 */
const capabilities = ref<PlatformCapabilities>({ ...FALLBACK })
/** 探测**结束**（成功或失败都算）——用于「别再重复请求」。 */
const loaded = ref(false)
/** 探测**成功**——能力开关是后端给的真实值，而不是兜底值。 */
const probed = ref(false)
let pending: Promise<void> | null = null

const KNOWN_PLATFORMS = ['windows', 'macos', 'linux', 'android', 'ios'] as const

/**
 * 把平台标识写到 `<html>` 的 `os-<platform>` class 上，供平台样式（如 Linux 窗口圆角）使用。
 *
 * 未知平台（探测失败 / 浏览器直连没有后端）不挂任何 `os-*` class。
 */
export function applyPlatformMarker(platform: string): void {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  for (const os of KNOWN_PLATFORMS) {
    root.classList.toggle(`os-${os}`, platform === os)
  }
}

/** 载入平台能力（并发调用只发一次请求） */
async function loadPlatformCapabilities(): Promise<void> {
  if (loaded.value) return
  if (pending) return pending

  pending = (async () => {
    try {
      const result = await systemService.getPlatformCapabilities()
      capabilities.value = { ...FALLBACK, ...result }
      applyPlatformMarker(result.platform)
      probed.value = true
    } catch {
      capabilities.value = { ...FALLBACK }
      applyPlatformMarker(FALLBACK.platform)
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
     * 平台能力是否已**成功**探测。
     *
     * 探测失败时 `isMobile` 是兜底值（false），`supports_*` 也全是 false——
     * 此时能力类 UI（系统代理卡片、TUN 卡片、更新板块）应当**隐藏**
     * （不知道就不显示），但**导航**仍应按桌面端渲染：
     * 否则桌面端在探测失败时会连侧栏都没有，用户无法在页面间导航。
     *
     * 探测失败实际只发生在「浏览器直连调试但桌面应用没启动」这类场景，
     * 那时本来就该按桌面处理。
     */
    capabilitiesLoaded: computed(() => probed.value),
    isMobile: computed(() => capabilities.value.is_mobile),
    supportsInAppUpdate: computed(() => capabilities.value.supports_in_app_update),
    /** 能否检查更新（桌面端通用；移动端隐藏整个更新板块） */
    supportsUpdateCheck: computed(() => capabilities.value.supports_update_check),
    supportsSystemProxy: computed(() => capabilities.value.supports_system_proxy),
    supportsPrivilegeEscalation: computed(() => capabilities.value.supports_privilege_escalation),
    supportsTray: computed(() => capabilities.value.supports_tray),
    supportsWindowControls: computed(() => capabilities.value.supports_window_controls),
    supportsKernelManagement: computed(() => capabilities.value.supports_kernel_management),
    supportsWifiProxySwitch: computed(() => capabilities.value.supports_wifi_proxy_switch),
    load: loadPlatformCapabilities,
  }
}

/** 仅供测试：重置单例状态 */
export function __resetPlatformCapabilitiesForTest(): void {
  capabilities.value = { ...FALLBACK }
  loaded.value = false
  probed.value = false
  pending = null
  applyPlatformMarker('')
}
