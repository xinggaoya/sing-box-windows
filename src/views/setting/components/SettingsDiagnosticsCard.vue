<template>
  <div class="diagnostics">
    <h3 class="setting-section-title">{{ t('setting.diagnostics.title') }}</h3>

    <!-- 网络诊断（仅 sing-box 能力集提供） -->
    <template v-if="supportsQualityTest">
      <div class="setting-row top-align">
        <div class="setting-info">
          <div class="setting-label">{{ t('setting.diagnostics.networkTest') }}</div>
          <div class="setting-desc">{{ t('setting.diagnostics.networkTestDesc') }}</div>
        </div>
        <n-button
          size="small"
          secondary
          :loading="testing"
          :disabled="!kernelRunning"
          @click="runNetworkTest"
        >
          <template #icon>
            <n-icon><PulseOutline /></n-icon>
          </template>
          {{ t('setting.diagnostics.runTest') }}
        </n-button>
      </div>

      <div v-if="!kernelRunning" class="hint">{{ t('setting.diagnostics.kernelStopped') }}</div>

      <n-alert v-else-if="networkError" type="error" :bordered="false" size="small" class="alert">
        <div class="alert-title">{{ t('setting.diagnostics.networkTestFailed') }}</div>
        <div class="alert-detail">{{ networkError }}</div>
      </n-alert>

      <div v-else-if="networkResult" class="metric-grid">
        <div class="metric-item">
          <div class="metric-label">{{ t('setting.diagnostics.tcpRtt') }}</div>
          <div class="metric-value">{{ formatLatency(networkResult.tcp_rtt_ms) }}</div>
        </div>
        <div class="metric-item">
          <div class="metric-label">{{ t('setting.diagnostics.downloadSpeed') }}</div>
          <div class="metric-value">{{ formatSpeed(networkResult.download_speed_bps) }}</div>
        </div>
        <div class="metric-item">
          <div class="metric-label">{{ t('setting.diagnostics.downloadLatency') }}</div>
          <div class="metric-value">{{ formatLatency(networkResult.download_latency_ms) }}</div>
        </div>
        <div class="metric-item">
          <div class="metric-label">{{ t('setting.diagnostics.uploadSpeed') }}</div>
          <div class="metric-value">{{ formatSpeed(networkResult.upload_speed_bps) }}</div>
        </div>
        <div class="metric-item">
          <div class="metric-label">{{ t('setting.diagnostics.uploadLatency') }}</div>
          <div class="metric-value">{{ formatLatency(networkResult.upload_latency_ms) }}</div>
        </div>
      </div>
    </template>

    <!-- 服务状态：列表由内核事件推送（services-data），没有可手动查询的命令 -->
    <template v-if="supportsServiceEndpoints">
      <div class="setting-row top-align">
        <div class="setting-info">
          <div class="setting-label">{{ t('setting.diagnostics.services') }}</div>
          <div class="setting-desc">{{ t('setting.diagnostics.servicesDesc') }}</div>
        </div>
        <n-button
          size="small"
          secondary
          :loading="servicesLoading"
          :disabled="!kernelRunning"
          @click="refreshServices"
        >
          <template #icon>
            <n-icon><RefreshOutline /></n-icon>
          </template>
          {{ t('common.refresh') }}
        </n-button>
      </div>

      <!-- 内核没运行时，上一轮的服务快照已失效：既不显示状态标签，也不显示旧列表 -->
      <div v-if="!kernelRunning" class="hint">{{ t('setting.diagnostics.kernelStopped') }}</div>

      <template v-else>
        <div v-if="serviceStatus || serviceError" class="service-status">
          <n-tag
            v-if="serviceStatus"
            size="small"
            round
            :bordered="false"
            :type="serviceStatusType"
          >
            {{ serviceStatusLabel }}
          </n-tag>
          <span v-if="serviceError" class="service-error">{{ serviceError }}</span>
        </div>

        <!-- 还没收到过推送 ≠ 内核确实没有服务：两种情况必须分开说 -->
        <div v-if="!servicesReceived" class="hint">
          {{ t('setting.diagnostics.servicesWaiting') }}
        </div>

        <div v-else-if="services.length === 0" class="hint">
          {{ t('setting.diagnostics.noServices') }}
        </div>

        <div v-else class="service-list">
          <div v-for="svc in services" :key="`${svc.type}:${svc.name}`" class="service-row">
            <span class="service-name">{{ svc.name }}</span>
            <n-tag size="tiny" round :bordered="false" type="info">{{ svc.type }}</n-tag>
            <span v-if="svc.device_count !== null" class="service-detail">
              {{ t('setting.diagnostics.deviceCount', { count: svc.device_count }) }}
            </span>
            <span v-else-if="svc.detail" class="service-detail">{{ svc.detail }}</span>
            <n-tag size="tiny" round :bordered="false" :type="svc.running ? 'success' : 'default'">
              {{
                svc.running ? t('setting.diagnostics.running') : t('setting.diagnostics.stopped')
              }}
            </n-tag>
          </div>
        </div>
      </template>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { PulseOutline, RefreshOutline } from '@vicons/ionicons5'
import { NIcon, NTag } from 'naive-ui'
import { useI18n } from 'vue-i18n'
import { proxyService } from '@/services/proxy-service'
import { useServiceStore } from '@/stores/kernel/ServiceStore'
import { useKernelStore } from '@/stores/kernel/KernelStore'
import { extractKernelErrorMessage } from '@/utils/kernel-errors'
import type { NetworkQualityResult } from '@/types/generated/NetworkQualityResult'
import type { ServiceStatus } from '@/types/generated/ServiceStatus'

defineOptions({ name: 'SettingsDiagnosticsCard' })

const { t } = useI18n()
const kernelStore = useKernelStore()
const serviceStore = useServiceStore()

const networkResult = ref<NetworkQualityResult | null>(null)
const networkError = ref('')
const testing = ref(false)
const servicesLoading = ref(false)
const serviceStatus = ref<ServiceStatus | ''>('')
const serviceError = ref('')

const kernelRunning = computed(() => kernelStore.isRunning)
const supportsQualityTest = computed(() => kernelStore.activeCapabilities?.quality_test ?? true)
const supportsServiceEndpoints = computed(
  () => kernelStore.activeCapabilities?.service_endpoints ?? true,
)

/** 服务列表来自 `services-data` 事件（后端聚合四条 server-streaming） */
const services = computed(() => serviceStore.services)
/** 是否已经收到过推送：用来区分「还没推送」与「内核确实没有服务」 */
const servicesReceived = computed(() => serviceStore.received)

const serviceStatusType = computed<'success' | 'warning' | 'error' | 'default'>(() => {
  switch (serviceStatus.value) {
    case 'started':
      return 'success'
    case 'starting':
    case 'stopping':
      return 'warning'
    case 'fatal':
      return 'error'
    default:
      return 'default'
  }
})

/**
 * 服务状态文案。
 *
 * 刻意用 `switch` + 静态 `t(...)` 调用而不是模板字符串拼 key：
 * `scripts/check-i18n.mjs` 的门禁只扫静态字面量的翻译函数调用，动态 key 会绕过校验——
 * 某个语言包漏了某个状态值时，界面会直接显示裸 key，而门禁放行。
 */
const serviceStatusLabel = computed(() => {
  switch (serviceStatus.value) {
    case 'starting':
      return t('setting.diagnostics.status.starting')
    case 'started':
      return t('setting.diagnostics.status.started')
    case 'stopping':
      return t('setting.diagnostics.status.stopping')
    case 'fatal':
      return t('setting.diagnostics.status.fatal')
    case 'idle':
    default:
      return t('setting.diagnostics.status.idle')
  }
})

const runNetworkTest = async () => {
  if (testing.value) return
  testing.value = true
  networkError.value = ''
  try {
    networkResult.value = await proxyService.networkQualityTest()
  } catch (error) {
    console.warn('[SettingsDiagnosticsCard] network_quality_test failed:', error)
    networkResult.value = null
    networkError.value = extractKernelErrorMessage(error)
  } finally {
    testing.value = false
  }
}

/**
 * 刷新服务状态。
 *
 * ⚠️ 服务**列表**不再有查询命令（上游没有 `GetServices`），只能由内核事件推送；
 * 这里的「刷新」只重新探测一次整体服务状态（`probe_service_status`），
 * 列表本身会随 `services-data` 推送自动更新。
 */
const refreshServices = async () => {
  if (servicesLoading.value) return
  servicesLoading.value = true
  try {
    const status = await proxyService.probeServiceStatus()
    serviceStatus.value = status?.status ?? ''
    serviceError.value = status?.error_message ?? ''
  } catch (error) {
    console.warn('[SettingsDiagnosticsCard] probe_service_status failed:', error)
    serviceStatus.value = ''
    serviceError.value = extractKernelErrorMessage(error)
  } finally {
    servicesLoading.value = false
  }
}

// 内核停机后，上一次探测到的服务状态立即失效：
// 内核不会再推新帧，留着旧值只会让界面显示「已启动」的假状态。
watch(
  () => kernelStore.isRunning,
  (running) => {
    if (running) return
    serviceStatus.value = ''
    serviceError.value = ''
  },
)

const formatLatency = (ms: number) => {
  if (!ms || ms < 0) return '—'
  return `${ms}ms`
}

const formatSpeed = (bps: number) => {
  if (!bps || bps <= 0) return '—'
  if (bps >= 1_000_000) return `${(bps / 1_000_000).toFixed(1)} Mbps`
  if (bps >= 1_000) return `${(bps / 1_000).toFixed(0)} Kbps`
  return `${bps} bps`
}

onMounted(() => {
  // 组件级订阅：store 内部是引用计数，这里多持一份，
  // 组件卸载时只释放自己这份（应用级那份由 bootstrap 持有）。
  void serviceStore.subscribe()
  if (kernelRunning.value) void refreshServices()
})

onUnmounted(() => {
  serviceStore.unsubscribe()
})
</script>

<style scoped>
/* 样式抽到 `@/assets/views/SettingsDiagnosticsCard.css`，与其它页面/组件保持一致。 */
@import '@/assets/views/SettingsDiagnosticsCard.css';
</style>
