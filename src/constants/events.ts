import type { KernelStatus, KernelDownloadPayload } from '@/services/kernel-service'
import type { Group as GroupsDataProxyGroup } from '@/types/generated/Group'
import type {
  TrafficDataPayload,
  ConnectionsDataPayload,
  LogEventPayload,
  MemoryStatsPayload,
  KernelLifecyclePayload,
  KernelOperationEventPayload,
  KernelHealthPayload,
  UpdateAvailablePayload,
  UpgradeSubscriptionRefreshFailedPayload,
  KernelFailurePayload,
  KernelOperationFailedPayload,
  ServicesDataPayload,
  TrayNavigatePayload,
  TrayToggleProxyFeaturePayload,
  WifiProxyStatusChangedPayload,
} from '@/types/events'

export const APP_EVENTS = {
  trafficData: 'traffic-data',
  memoryData: 'memory-data',
  logData: 'log-data',
  connectionsData: 'connections-data',
  groupsData: 'groups-data',
  servicesData: 'services-data',
  kernelHealth: 'kernel-health',
  kernelStatusChanged: 'kernel-status-changed',
  kernelReady: 'kernel-ready',
  kernelError: 'kernel-error',
  kernelStarting: 'kernel-starting',
  kernelStarted: 'kernel-started',
  kernelStopped: 'kernel-stopped',
  kernelOperationStarted: 'kernel-operation-started',
  kernelOperationFinished: 'kernel-operation-finished',
  kernelOperationFailed: 'kernel-operation-failed',
  kernelDownloadProgress: 'kernel-download-progress',
  updateProgress: 'update-progress',
  updateAvailable: 'update-available',
  subscriptionUpdated: 'subscription-updated',
  upgradeSubscriptionRefreshFailed: 'upgrade-subscription-refresh-failed',
  trayActionShowWindow: 'tray-action-show-window',
  trayActionHideWindow: 'tray-action-hide-window',
  trayActionNavigateLastRoute: 'tray-action-navigate-last-route',
  trayActionExitRequested: 'tray-action-exit-requested',
  trayActionRestartKernel: 'tray-action-restart-kernel',
  trayActionSwitchProxyMode: 'tray-action-switch-proxy-mode',
  trayRuntimeStateUpdated: 'tray-runtime-state-updated',
  wifiProxyStatusChanged: 'wifi-proxy-status-changed',
} as const

export type AppEventName = (typeof APP_EVENTS)[keyof typeof APP_EVENTS]

export type AppEventPayloads = {
  [APP_EVENTS.trafficData]: TrafficDataPayload
  [APP_EVENTS.memoryData]: MemoryStatsPayload
  [APP_EVENTS.logData]: LogEventPayload
  [APP_EVENTS.connectionsData]: ConnectionsDataPayload
  // groups-data 推送:对应后端 gRPC SubscribeGroups 的 Groups 结构
  [APP_EVENTS.groupsData]: { group: GroupsDataProxyGroup[] }
  // services-data 推送:后端把四条服务状态流（Tailscale/USB-IP/OpenConnect/OpenVPN）聚合成一份列表
  [APP_EVENTS.servicesData]: ServicesDataPayload
  [APP_EVENTS.kernelHealth]: KernelHealthPayload
  [APP_EVENTS.kernelStatusChanged]: KernelStatus
  [APP_EVENTS.kernelReady]: void
  [APP_EVENTS.kernelError]: KernelFailurePayload
  [APP_EVENTS.kernelStarting]: KernelLifecyclePayload
  [APP_EVENTS.kernelStarted]: KernelLifecyclePayload
  [APP_EVENTS.kernelStopped]: KernelLifecyclePayload
  [APP_EVENTS.kernelOperationStarted]: KernelOperationEventPayload
  [APP_EVENTS.kernelOperationFinished]: KernelOperationEventPayload
  [APP_EVENTS.kernelOperationFailed]: KernelOperationFailedPayload
  [APP_EVENTS.kernelDownloadProgress]: KernelDownloadPayload
  [APP_EVENTS.updateProgress]: {
    status: 'downloading' | 'completed' | 'error' | 'installing'
    progress: number
    message?: string
  }
  [APP_EVENTS.updateAvailable]: UpdateAvailablePayload
  [APP_EVENTS.subscriptionUpdated]: string
  [APP_EVENTS.upgradeSubscriptionRefreshFailed]: UpgradeSubscriptionRefreshFailedPayload
  [APP_EVENTS.trayActionShowWindow]: unknown
  [APP_EVENTS.trayActionHideWindow]: unknown
  [APP_EVENTS.trayActionNavigateLastRoute]: TrayNavigatePayload
  [APP_EVENTS.trayActionExitRequested]: unknown
  [APP_EVENTS.trayActionRestartKernel]: unknown
  [APP_EVENTS.trayActionSwitchProxyMode]: TrayToggleProxyFeaturePayload
  [APP_EVENTS.trayRuntimeStateUpdated]: unknown
  [APP_EVENTS.wifiProxyStatusChanged]: WifiProxyStatusChangedPayload
}
