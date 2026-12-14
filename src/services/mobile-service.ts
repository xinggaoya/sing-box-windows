import { invokeWithAppContext } from './invoke-client'

/**
 * 移动端内核控制服务。
 *
 * ## 与桌面端的差别
 *
 * 桌面端的内核是**外置进程**（`kernel_start_enhanced` / `kernel_stop_enhanced`）；
 * 移动端的内核是**进程内 libbox**，由 Kotlin 的 VPN service 持有，
 * 因此要换成移动端专属命令：
 *
 * - `mobile_start_kernel`：生成配置 → 交给 Kotlin 建立 TUN 并启动内核 → 启动事件中继；
 * - `mobile_stop_kernel`：让 Kotlin 关闭 TUN 与内核；
 * - `mobile_kernel_status`：读 VPN 与内核的当前状态。
 *
 * 这三个命令**只在移动端注册**，桌面端调用会失败——
 * 所以调用方必须先按平台能力开关分流。
 */

/** 移动端内核状态 */
export interface MobileKernelStatus {
  /** VPN 状态：idle / connecting / connected / error */
  state: string
  /** 上一次错误信息 */
  last_error: string | null
  /** 内核是否已启动 */
  kernel_running: boolean
  /** 内核命令通道（unix socket）路径 */
  command_socket: string
  /** 应用私有目录 */
  files_dir: string
}

export const mobileService = {
  /** 启动 VPN 与进程内内核 */
  startKernel() {
    return invokeWithAppContext<void>('mobile_start_kernel', undefined, { skipDataRestore: true })
  },

  /** 停止 VPN 与进程内内核 */
  stopKernel() {
    return invokeWithAppContext<void>('mobile_stop_kernel', undefined, { skipDataRestore: true })
  },

  /**
   * 读取 VPN 与内核状态。
   *
   * **预留**：目前前端没有调用点——顶栏的状态显示走的是
   * `kernel-status-changed` 事件链（与桌面端共用）。
   * 保留这条命令是因为「VPN 权限是否已授予」「内核命令通道在哪」
   * 这类信息目前只能从这里拿到，后续做移动端诊断页时会用上。
   */
  getStatus() {
    return invokeWithAppContext<MobileKernelStatus>('mobile_kernel_status', undefined, {
      skipDataRestore: true,
    })
  },

  /**
   * 若内核请求过重载配置，就用新配置重载它。
   *
   * 返回是否执行了重载。轮询时顺带调用即可。
   */
  reloadIfRequested() {
    return invokeWithAppContext<boolean>('mobile_reload_if_requested', undefined, {
      skipDataRestore: true,
    })
  },
}
