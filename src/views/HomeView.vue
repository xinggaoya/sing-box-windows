<template>
  <div class="page-shell home-page">
    <!-- Hero 主控卡：运行状态 + 实时速率 + 操作 -->
    <section class="hero-card" :class="statusClass">
      <div class="hero-glow"></div>
      <div class="hero-inner">
        <div class="hero-status">
          <div class="hero-status-dot"></div>
          <div class="hero-info">
            <h2 class="hero-title">{{ statusTitle }}</h2>
            <p class="hero-subtitle">{{ statusDescription }}</p>
          </div>
        </div>

        <div class="hero-speeds">
          <div class="speed-metric">
            <span class="speed-icon up">
              <n-icon :size="15"><ArrowUpOutline /></n-icon>
            </span>
            <div class="speed-data">
              <span class="speed-value">{{ formatSpeed(trafficStore.traffic.up) }}</span>
              <span class="speed-label">{{ t('home.traffic.up') }}</span>
            </div>
          </div>
          <div class="speed-divider"></div>
          <div class="speed-metric">
            <span class="speed-icon down">
              <n-icon :size="15"><ArrowDownOutline /></n-icon>
            </span>
            <div class="speed-data">
              <span class="speed-value">{{ formatSpeed(trafficStore.traffic.down) }}</span>
              <span class="speed-label">{{ t('home.traffic.down') }}</span>
            </div>
          </div>
        </div>

        <div class="hero-actions">
          <n-button
            :type="kernelRunning ? 'error' : 'primary'"
            :loading="kernelLoading"
            @click="isMobile ? toggleMobileVpn() : restartKernel()"
          >
            <template #icon>
              <n-icon><PowerOutline /></n-icon>
            </template>
            {{ primaryActionLabel }}
          </n-button>
        </div>
      </div>
    </section>

    <!-- 启动诊断告警（与设置页共用同一组件，避免两处各写一遍归因） -->
    <KernelDiagnosisCard />

    <!-- 控制台：一键测速 / 系统代理 / TUN / 节点模式 -->
    <div class="control-grid">
      <button type="button" class="control-card" :disabled="quickTesting" @click="quickTestAll">
        <span class="control-icon purple">
          <n-icon :size="20" :class="{ spinning: quickTesting }"><SpeedometerOutline /></n-icon>
        </span>
        <span class="control-body">
          <span class="control-name">{{ t('home.quick.testAll') }}</span>
          <span class="control-meta">{{
            quickTesting ? t('proxy.testing') : t('home.quick.testAllDesc')
          }}</span>
        </span>
      </button>

      <div v-if="supportsSystemProxy" class="control-card" :class="{ active: systemProxyEnabled }">
        <span class="control-icon" :class="systemProxyEnabled ? 'green' : 'gray'">
          <n-icon :size="20"><GlobeOutline /></n-icon>
        </span>
        <span class="control-body">
          <span class="control-name">{{ t('home.proxyMode.system') }}</span>
          <code class="control-meta mono">{{ proxyAddress }}</code>
        </span>
        <n-switch
          :value="systemProxyEnabled"
          size="small"
          :disabled="modeSwitchPending"
          @update:value="(v: boolean) => toggleSystemProxy(v)"
        />
      </div>

      <div v-if="supportsSystemProxy" class="control-card" :class="{ active: tunProxyEnabled }">
        <span class="control-icon" :class="tunProxyEnabled ? 'green' : 'gray'">
          <n-icon :size="20"><FlashOutline /></n-icon>
        </span>
        <span class="control-body">
          <span class="control-name">{{ t('home.proxyMode.tun') }}</span>
          <span class="control-meta" :title="t('home.proxyMode.tunTip')">
            {{ t('home.proxyMode.tunTip') }}
          </span>
        </span>
        <n-switch
          :value="tunProxyEnabled"
          size="small"
          :disabled="modeSwitchPending"
          @update:value="(v: boolean) => toggleTunProxy(v)"
        />
      </div>

      <div class="control-card mode-card">
        <span class="control-icon blue">
          <n-icon :size="20"><RadioOutline /></n-icon>
        </span>
        <div class="mode-content">
          <span class="control-name">{{ t('home.proxyHeader.nodeMode') }}</span>
          <div class="mode-chips">
            <button
              v-for="mode in nodeProxyModes"
              :key="mode.value"
              type="button"
              class="mode-chip"
              :class="{ active: currentNodeProxyMode === mode.value }"
              @click="handleNodeProxyModeChange(mode.value)"
            >
              <n-icon :size="14"><component :is="mode.icon" /></n-icon>
              <span>{{ t(mode.nameKey) }}</span>
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- 主网格：流量监控 + 运行信息 -->
    <div class="main-grid">
      <SectionCard flush class="chart-panel" :title="t('home.traffic.title')">
        <div class="chart-inner">
          <TrafficChart
            :upload-speed="trafficStore.traffic.up"
            :download-speed="trafficStore.traffic.down"
          />
        </div>
      </SectionCard>

      <SectionCard class="info-panel">
        <div class="info-rows">
          <div class="info-row">
            <span class="info-label">{{ t('home.quick.proxyAddr') }}</span>
            <span class="info-value-wrap">
              <code class="info-value">{{ proxyAddress }}</code>
              <n-button size="tiny" quaternary @click="showPortModal = true">
                {{ t('common.edit') }}
              </n-button>
            </span>
          </div>
          <div class="info-row">
            <span class="info-label">{{ t('nav.connections') }}</span>
            <code class="info-value">{{ connectionStore.connections.length }}</code>
          </div>
          <div class="info-row">
            <span class="info-label">{{ t('home.traffic.uploadTotal') }}</span>
            <code class="info-value">{{ formatBytes(trafficStore.traffic.totalUp) }}</code>
          </div>
          <div class="info-row">
            <span class="info-label">{{ t('home.traffic.downloadTotal') }}</span>
            <code class="info-value">{{ formatBytes(trafficStore.traffic.totalDown) }}</code>
          </div>
          <div class="info-row">
            <span class="info-label">{{ t('home.memory') }}</span>
            <code class="info-value">{{ formatBytes(connectionStore.memory.inuse) }}</code>
          </div>
        </div>
      </SectionCard>
    </div>

    <PortSettingsDialog v-model:show="showPortModal" />
  </div>
</template>

<script lang="ts" setup>
import { computed, ref, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useMessage } from 'naive-ui'
import {
  PowerOutline,
  GlobeOutline,
  FlashOutline,
  RadioOutline,
  SpeedometerOutline,
  ArrowUpOutline,
  ArrowDownOutline,
} from '@vicons/ionicons5'
import { APP_EVENTS } from '@/constants/events'
import { eventService } from '@/services/event-service'
import { useHomeEnvironment, useNodeProxyMode } from '@/composables/useHomeDashboard'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'
import { mobileService } from '@/services/mobile-service'
import { useAppStore } from '@/stores'
import { useKernelStore } from '@/stores/kernel/KernelStore'
import { useTrafficStore } from '@/stores/kernel/TrafficStore'
import { useConnectionStore } from '@/stores/kernel/ConnectionStore'
import { useProxyStore } from '@/stores/kernel/ProxyStore'
import { systemService } from '@/services/system-service'
import PortSettingsDialog from '@/components/common/PortSettingsDialog.vue'
import KernelDiagnosisCard from '@/components/kernel/KernelDiagnosisCard.vue'
import TrafficChart from '@/components/layout/TrafficChart.vue'
import SectionCard from '@/components/common/SectionCard.vue'
import { useKernelStatus } from '@/composables/useKernelStatus'
import { useTunToggle } from '@/composables/useTunToggle'
import { formatBytes, formatSpeed } from '@/utils'
import { extractKernelErrorMessage, resolveKernelFailureText } from '@/utils/kernel-errors'

defineOptions({
  name: 'HomeView',
})

const { t } = useI18n()
const message = useMessage()

const appStore = useAppStore()
const kernelStore = useKernelStore()
const trafficStore = useTrafficStore()
const connectionStore = useConnectionStore()
const proxyStore = useProxyStore()

const {
  statusClass,
  statusState,
  isRunning: kernelRunning,
  isLoading: kernelLoading,
} = useKernelStatus(kernelStore)
// 运行环境探测（平台 / 管理员权限）与节点模式（Clash mode）逻辑已抽到 composables：
// 前者决定 TUN 可用性，后者决定 sing-box 内部路由策略，与代理开关是三件不同的事。
const { detectPlatform, checkAdmin } = useHomeEnvironment()

// 平台能力开关：移动端没有系统代理 / TUN（VPN 接管全部流量），
// 主操作也从「重启内核」变成「连接 / 断开 VPN」。
const { isMobile, supportsSystemProxy, load: loadPlatformCapabilities } = usePlatformCapabilities()

const {
  currentNodeProxyMode,
  quickTesting,
  nodeProxyModes,
  proxyAddress,
  syncCurrentNodeProxyMode,
  handleNodeProxyModeChange,
  quickTestAll,
} = useNodeProxyMode()

/** 主操作按钮文案：移动端是「连接 / 断开 VPN」，桌面端未运行时显示「启动」，运行中显示「重启」 */
const primaryActionLabel = computed(() => {
  if (!isMobile.value) return kernelRunning.value ? t('home.restart') : t('home.start')
  return kernelRunning.value ? t('home.stop') : t('home.start')
})

/** 系统代理开关进行中：与 TUN 切换互斥，避免两条状态机并发改入站 */
const proxyModePending = ref(false)
const showPortModal = ref(false)

// 平台无关的 TUN 切换状态机；平台提权与 sudo 密码交互通过回调注入。
const { pending: tunTogglePending, applyTunSwitch } = useTunToggle({
  // 用 getter 而非字面量：i18n 文案在 setup 时求值一次就会被固定在普通对象里，
  // 组件内切换语言后不会被重新求值，错误提示会停留在旧语言
  messages: {
    applyFailed: () => t('notification.proxyModeChangeFailed'),
    restartFailed: () => t('home.restartFailed'),
  },
  // 三端统一：首次开启 TUN（或服务/内核升级后）弹一次系统授权安装/更新辅助服务；
  // GUI 始终保持普通权限，不保存密码，也不重启整个应用。
  ensurePrivilege: async (target) => {
    if (!target) return 'proceed'
    try {
      await systemService.ensureTunService()
      return 'proceed'
    } catch (error) {
      const details = extractKernelErrorMessage(error)
      message.error(details || t('notification.proxyModeChangeFailed'))
      return 'escalated'
    }
  },
})

// 切换期间同时禁用两处入口（模式选择器与 TUN 开关）
const modeSwitchPending = computed(() => tunTogglePending.value || proxyModePending.value)

const statusTitle = computed(() => {
  switch (statusState.value) {
    case 'starting':
      return t('status.starting')
    case 'stopping':
      return t('status.stopping')
    case 'running':
      return t('status.running')
    case 'disconnected':
      return t('status.disconnected')
    case 'failed':
      return t('status.failed')
    case 'crashed':
      return t('status.crashed')
    default:
      return t('status.stopped')
  }
})

// 状态描述（提供比状态名更有价值的说明）
const statusDescription = computed(() => {
  switch (statusState.value) {
    case 'running':
      return t('home.statusDescriptions.runningDesc')
    case 'disconnected':
      return t('home.statusDescriptions.disconnectedDesc')
    case 'starting':
      return t('home.kernelStatusDescriptions.startingDesc')
    case 'stopping':
      return t('home.kernelStatusDescriptions.stoppingDesc')
    case 'stopped':
    case 'failed':
    case 'crashed':
      return t('home.kernelStatusDescriptions.stoppedDesc')
    default:
      return t('home.kernelStatusDescriptions.stoppedDesc')
  }
})

const systemProxyEnabled = computed(() => appStore.systemProxyEnabled)
const tunProxyEnabled = computed(() => appStore.tunEnabled)
const getKernelFailureText = (fallback: string) =>
  resolveKernelFailureText(kernelStore.startupDiagnosisSummary, kernelStore.lastError, fallback)

const toggleSystemProxy = async (value: boolean) => {
  if (modeSwitchPending.value) return

  try {
    proxyModePending.value = true
    await appStore.toggleSystemProxy(value)

    const success = await kernelStore.applyProxySettings()
    if (success) {
      message.success(t('notification.proxyModeChanged'))
    } else {
      message.error(getKernelFailureText(t('notification.proxyModeChangeFailed')))
    }
  } catch {
    message.error(t('notification.proxyModeChangeFailed'))
  } finally {
    proxyModePending.value = false
  }
}

const toggleTunProxy = async (value: boolean) => {
  if (modeSwitchPending.value) return

  const outcome = await applyTunSwitch(value)
  switch (outcome.status) {
    case 'success':
      message.success(t('notification.proxyModeChanged'))
      break
    case 'failed':
      message.error(outcome.failure.text)
      break
    default:
      // 'skipped'（状态未变）/ 'escalated'（已转交授权/服务安装流程）无需额外提示
      break
  }
}

/** 移动端主操作：已连接则断开，未连接则连接（走进程内 libbox + VPN） */
const toggleMobileVpn = async () => {
  if (kernelLoading.value) return
  try {
    if (kernelRunning.value) {
      await mobileService.stopKernel()
      message.success(t('home.disconnectSuccess'))
    } else {
      await mobileService.startKernel()
      message.success(t('home.connectSuccess'))
    }
  } catch (error) {
    // 把后端的真实原因带出来：例如「当前平台暂不支持：启动内核」、
    // 「用户未授予 VPN 权限」——只显示「连接失败」会让人无从下手。
    const details = extractKernelErrorMessage(error)
    const summary = kernelRunning.value ? t('home.disconnectFailed') : t('home.connectFailed')
    message.error(details ? `${summary}：${details}` : summary)
  }
}

const restartKernel = async () => {
  if (kernelLoading.value) return

  try {
    const result = await kernelStore.restartKernel()
    if (result) {
      message.success(t('home.restartSuccess'))
    } else {
      message.error(getKernelFailureText(t('home.restartFailed')))
    }
  } catch {
    message.error(t('home.restartFailed'))
  }
}

let wifiStatusUnlisten: (() => void) | null = null

onMounted(async () => {
  await detectPlatform()
  // 先拿到平台能力：`check_admin` 是桌面专属命令，移动端未注册。
  // 子组件的 onMounted 早于 bootstrap，这里必须自己 await。
  await loadPlatformCapabilities()
  if (!isMobile.value) checkAdmin()
  await kernelStore.initializeStore()
  await proxyStore.fetchProxies().catch(() => undefined)
  await syncCurrentNodeProxyMode()

  // 后台按 Wi-Fi 自动切换 clash_mode（直连 ↔ 代理）时实时刷新首页节点模式指示。
  wifiStatusUnlisten = await eventService
    .on(APP_EVENTS.wifiProxyStatusChanged, () => {
      void syncCurrentNodeProxyMode()
    })
    .catch(() => null)
})

onUnmounted(() => {
  wifiStatusUnlisten?.()
  wifiStatusUnlisten = null
})
</script>

<style scoped>
/* 页面样式已抽到 `@/assets/views/HomeView.css`，用 @import 而非 script import：
 * 这样外部文件里的规则仍会经过 SFC 的 scoped 变换（加上 data-v-* 属性），
 * 保持与内联 <style scoped> 完全一致的隔离语义。 */
@import '@/assets/views/HomeView.css';
</style>
