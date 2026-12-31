<template>
  <h3 class="setting-section-title">{{ t('setting.wifiProxy.title') }}</h3>

  <div class="setting-group-card wifi-proxy-card">
    <div class="setting-row">
      <div class="setting-info">
        <div class="setting-label">{{ t('setting.wifiProxy.enabled') }}</div>
        <div class="setting-desc">{{ t('setting.wifiProxy.enabledDesc') }}</div>
      </div>
      <n-switch v-model:value="form.enabled" :disabled="loading" />
    </div>

    <div class="wifi-status-block">
      <div class="wifi-status-bar">
        <div class="wifi-status-main">
          <n-icon :size="16" class="wifi-status-icon" :class="statusToneClass">
            <WifiOutline />
          </n-icon>
          <span class="wifi-status-text">{{ statusSummaryText }}</span>
          <span v-if="lastAppliedText" class="wifi-status-meta">{{ lastAppliedText }}</span>
        </div>

        <div class="wifi-status-actions">
          <n-button
            v-if="canAddCurrentSsid"
            size="tiny"
            secondary
            type="primary"
            @click="addCurrentSsid"
          >
            {{ t('setting.wifiProxy.addCurrent') }}
          </n-button>
          <n-button size="tiny" quaternary :loading="refreshingStatus" @click="refreshStatus">
            <template #icon>
              <n-icon :size="14"><RefreshOutline /></n-icon>
            </template>
            {{ t('common.refresh') }}
          </n-button>
        </div>
      </div>

      <div v-if="wifiStatus.state === 'access_denied'" class="setting-alert warning">
        <n-icon :size="16"><WarningOutline /></n-icon>
        <span>{{ t('setting.wifiProxy.locationPermissionHint') }}</span>
      </div>

      <div v-else-if="wifiStatus.state === 'unavailable'" class="setting-alert info">
        <n-icon :size="16"><InformationCircleOutline /></n-icon>
        <span>{{ t('setting.wifiProxy.unavailableHint') }}</span>
      </div>

      <div v-if="form.enabled && form.ssids.length === 0" class="setting-alert info">
        <n-icon :size="16"><InformationCircleOutline /></n-icon>
        <span>{{ t('setting.wifiProxy.emptyListHint') }}</span>
      </div>
    </div>

    <div class="wifi-form-body">
      <n-form label-placement="top" class="wifi-proxy-form">
        <div class="setting-form-grid">
          <n-form-item :label="t('setting.wifiProxy.ruleMode')">
            <n-select v-model:value="form.rule_mode" :options="ruleModeOptions" />
          </n-form-item>

          <n-form-item :label="t('setting.wifiProxy.action')">
            <n-select v-model:value="form.action" :options="actionOptions" />
          </n-form-item>
        </div>

        <div class="setting-form-grid">
          <n-form-item
            v-if="form.action === 'clash_mode'"
            :label="t('setting.wifiProxy.proxyClashMode')"
          >
            <n-select v-model:value="form.proxy_clash_mode" :options="proxyClashModeOptions" />
          </n-form-item>

          <n-form-item :label="t('setting.wifiProxy.whenDisconnected')">
            <n-select v-model:value="form.when_disconnected" :options="disconnectedOptions" />
          </n-form-item>
        </div>

        <n-form-item :label="t('setting.wifiProxy.ssidList')">
          <div class="ssid-editor">
            <div v-if="form.ssids.length > 0" class="ssid-tags">
              <n-tag
                v-for="ssid in form.ssids"
                :key="ssid"
                closable
                round
                size="small"
                type="info"
                @close="handleRemoveSsid(ssid)"
              >
                {{ ssid }}
              </n-tag>
            </div>
            <div v-else class="setting-hint">{{ t('setting.wifiProxy.ssidListEmpty') }}</div>

            <div class="ssid-input-row">
              <n-input
                v-model:value="newSsidInput"
                size="small"
                :placeholder="t('setting.wifiProxy.ssidInputPlaceholder')"
                @keyup.enter="handleAddManualSsid"
              />
              <n-button size="small" secondary @click="handleAddManualSsid">
                {{ t('common.add') }}
              </n-button>
            </div>

            <div v-if="savedSsidOptions.length > 0" class="ssid-saved-row">
              <n-select
                v-model:value="selectedSavedSsid"
                size="small"
                clearable
                filterable
                :options="savedSsidOptions"
                :placeholder="t('setting.wifiProxy.savedSsidPlaceholder')"
                @update:value="handlePickSavedSsid"
              />
            </div>
          </div>
        </n-form-item>

        <div class="wifi-action-bar">
          <n-button
            type="primary"
            size="small"
            :loading="saving"
            :disabled="loading"
            @click="handleSave"
          >
            {{ t('setting.wifiProxy.saveAndApply') }}
          </n-button>
          <n-button
            size="small"
            secondary
            :loading="applying"
            :disabled="loading || !savedSnapshot.enabled || isDirty"
            @click="handleApplyNow"
          >
            {{ t('setting.wifiProxy.applyNow') }}
          </n-button>
          <span v-if="isDirty" class="wifi-dirty-hint">{{
            t('setting.wifiProxy.unsavedHint')
          }}</span>
        </div>
      </n-form>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useMessage } from 'naive-ui'
import {
  InformationCircleOutline,
  RefreshOutline,
  WarningOutline,
  WifiOutline,
} from '@vicons/ionicons5'
import { APP_EVENTS } from '@/constants/events'
import { eventService } from '@/services/event-service'
import { wifiProxyService } from '@/services/wifi-proxy-service'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'
import type {
  WifiDisconnectedAction,
  WifiProxyAction,
  WifiProxyConfig,
  WifiRuleMode,
  WifiStatus,
} from '@/types/generated'
import {
  addSsidToList,
  createDefaultWifiProxyConfig,
  filterAvailableSavedSsids,
  isWifiProxyConfigEqual,
  normalizeWifiProxyConfig,
  removeSsidFromList,
} from '@/views/setting/wifi-proxy-form'

const { t } = useI18n()
const message = useMessage()
const { supportsWifiProxySwitch } = usePlatformCapabilities()

const loading = ref(true)
const refreshingStatus = ref(false)
const saving = ref(false)
const applying = ref(false)
const newSsidInput = ref('')
const selectedSavedSsid = ref<string | null>(null)

const form = reactive<WifiProxyConfig>(createDefaultWifiProxyConfig())
const savedSnapshot = ref<WifiProxyConfig>(createDefaultWifiProxyConfig())

const wifiStatus = ref<WifiStatus>({
  state: 'unsupported',
  current_ssid: null,
  saved_ssids: [],
  last_applied_target: null,
  last_applied_ssid: null,
  message: null,
})

let statusEventUnlisten: (() => void) | null = null

const ruleModeOptions = computed<{ label: string; value: WifiRuleMode }[]>(() => [
  { label: t('setting.wifiProxy.ruleDisableOnMatch'), value: 'disable_on_match' },
  { label: t('setting.wifiProxy.ruleEnableOnMatch'), value: 'enable_on_match' },
])

const actionOptions = computed<{ label: string; value: WifiProxyAction }[]>(() => [
  { label: t('setting.wifiProxy.actionClashMode'), value: 'clash_mode' },
  { label: t('setting.wifiProxy.actionKernelPower'), value: 'kernel_power' },
  { label: t('setting.wifiProxy.actionSystemProxy'), value: 'system_proxy' },
])

const proxyClashModeOptions = computed<{ label: string; value: 'rule' | 'global' }[]>(() => [
  { label: t('setting.advanced.clashRule'), value: 'rule' },
  { label: t('setting.advanced.clashGlobal'), value: 'global' },
])

const disconnectedOptions = computed<{ label: string; value: WifiDisconnectedAction }[]>(() => [
  { label: t('setting.wifiProxy.disconnectedKeep'), value: 'keep' },
  { label: t('setting.wifiProxy.disconnectedEnable'), value: 'enable_proxy' },
  { label: t('setting.wifiProxy.disconnectedDisable'), value: 'disable_proxy' },
])

const isDirty = computed(() => !isWifiProxyConfigEqual(form, savedSnapshot.value))

const canAddCurrentSsid = computed(() => {
  const ssid = wifiStatus.value.current_ssid?.trim()
  return Boolean(ssid && !form.ssids.includes(ssid))
})

const savedSsidOptions = computed(() =>
  filterAvailableSavedSsids(wifiStatus.value.saved_ssids, form.ssids).map((ssid) => ({
    label: ssid,
    value: ssid,
  })),
)

const statusToneClass = computed(() => {
  switch (wifiStatus.value.state) {
    case 'connected':
      return 'connected'
    case 'access_denied':
      return 'warning'
    default:
      return 'muted'
  }
})

const statusSummaryText = computed(() => {
  switch (wifiStatus.value.state) {
    case 'connected':
      return t('setting.wifiProxy.statusConnected', {
        ssid: wifiStatus.value.current_ssid || '',
      })
    case 'disconnected':
      return t('setting.wifiProxy.statusDisconnected')
    case 'access_denied':
      return t('setting.wifiProxy.statusAccessDenied')
    case 'unavailable':
      return t('setting.wifiProxy.statusUnavailable')
    default:
      return t('setting.wifiProxy.statusUnsupported')
  }
})

const lastAppliedText = computed(() => {
  const target = wifiStatus.value.last_applied_target
  if (target === 'enable') {
    return t('setting.wifiProxy.lastAppliedEnable')
  }
  if (target === 'disable') {
    return t('setting.wifiProxy.lastAppliedDisable')
  }
  return ''
})

const applyConfigToForm = (cfg: WifiProxyConfig) => {
  const normalized = normalizeWifiProxyConfig(cfg)
  form.enabled = normalized.enabled
  form.rule_mode = normalized.rule_mode
  form.action = normalized.action
  form.when_disconnected = normalized.when_disconnected
  form.ssids = [...normalized.ssids]
  form.proxy_clash_mode = normalized.proxy_clash_mode
  savedSnapshot.value = {
    ...normalized,
    ssids: [...normalized.ssids],
  }
}

const loadInitialData = async () => {
  if (!supportsWifiProxySwitch.value) {
    loading.value = false
    return
  }

  loading.value = true
  try {
    const [config, status] = await Promise.all([
      wifiProxyService.getWifiProxyConfig(),
      wifiProxyService.getWifiStatus(),
    ])
    applyConfigToForm(config)
    wifiStatus.value = status
  } catch (error) {
    console.error('加载 Wi-Fi 自动切换配置失败:', error)
    message.error(t('setting.wifiProxy.loadFailed'))
  } finally {
    loading.value = false
  }
}

const refreshStatus = async () => {
  if (!supportsWifiProxySwitch.value || refreshingStatus.value) return
  refreshingStatus.value = true
  try {
    wifiStatus.value = await wifiProxyService.getWifiStatus()
  } catch (error) {
    console.error('刷新 Wi-Fi 状态失败:', error)
    message.error(t('setting.wifiProxy.loadFailed'))
  } finally {
    refreshingStatus.value = false
  }
}

const addSsid = (candidate: string) => {
  const { next, added } = addSsidToList(form.ssids, candidate)
  if (!added) {
    if (candidate.trim()) {
      message.info(t('setting.wifiProxy.ssidAlreadyExists'))
    }
    return false
  }
  form.ssids = next
  return true
}

const addCurrentSsid = () => {
  if (wifiStatus.value.current_ssid) {
    addSsid(wifiStatus.value.current_ssid)
  }
}

const handleAddManualSsid = () => {
  if (addSsid(newSsidInput.value)) {
    newSsidInput.value = ''
  }
}

const handlePickSavedSsid = (value: string | null) => {
  if (value) {
    addSsid(value)
    selectedSavedSsid.value = null
  }
}

const handleRemoveSsid = (ssid: string) => {
  form.ssids = removeSsidFromList(form.ssids, ssid)
}

const handleSave = async () => {
  if (!supportsWifiProxySwitch.value || saving.value) return
  saving.value = true
  try {
    const payload = normalizeWifiProxyConfig({
      enabled: form.enabled,
      rule_mode: form.rule_mode,
      action: form.action,
      when_disconnected: form.when_disconnected,
      ssids: [...form.ssids],
      proxy_clash_mode: form.proxy_clash_mode,
    })
    const status = await wifiProxyService.saveWifiProxyConfig(payload)
    applyConfigToForm(payload)
    wifiStatus.value = status
    message.success(t('common.saveSuccess'))
  } catch (error) {
    console.error('保存 Wi-Fi 自动切换配置失败:', error)
    message.error(t('common.saveFailed'))
  } finally {
    saving.value = false
  }
}

const handleApplyNow = async () => {
  if (!supportsWifiProxySwitch.value || applying.value) return
  applying.value = true
  try {
    const status = await wifiProxyService.applyWifiProxyPolicy()
    wifiStatus.value = status
    message.success(t('setting.wifiProxy.applySuccess'))
  } catch (error) {
    console.error('立即应用 Wi-Fi 规则失败:', error)
    message.error(t('setting.wifiProxy.applyFailed'))
  } finally {
    applying.value = false
  }
}

onMounted(async () => {
  await loadInitialData()
  if (!supportsWifiProxySwitch.value) return

  statusEventUnlisten = await eventService
    .on(APP_EVENTS.wifiProxyStatusChanged, (payload) => {
      // 后台通知事件为了轻量不带完整 saved_ssids，沿用已有已保存列表。
      wifiStatus.value = {
        ...payload,
        saved_ssids:
          payload.saved_ssids.length > 0 ? payload.saved_ssids : wifiStatus.value.saved_ssids,
      }
    })
    .catch(() => null)
})

onUnmounted(() => {
  statusEventUnlisten?.()
  statusEventUnlisten = null
})
</script>

<style scoped>
.wifi-proxy-card {
  overflow: hidden;
}

.wifi-status-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-3) var(--space-4);
  border-top: 1px solid var(--border-color);
}

.wifi-status-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  flex-wrap: wrap;
}

.wifi-status-main {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
  min-width: 0;
}

.wifi-status-icon {
  flex-shrink: 0;
}

.wifi-status-icon.connected {
  color: var(--success-color);
}

.wifi-status-icon.warning {
  color: var(--warning-color);
}

.wifi-status-icon.muted {
  color: var(--text-tertiary);
}

.wifi-status-text {
  font-size: var(--text-sm);
  font-weight: 500;
  color: var(--text-primary);
}

.wifi-status-meta {
  font-size: var(--text-xs);
  color: var(--text-tertiary);
}

.wifi-status-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.wifi-form-body {
  padding: var(--space-3) var(--space-4) var(--space-4);
  border-top: 1px solid var(--border-color);
}

.ssid-editor {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.ssid-tags {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.ssid-input-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.ssid-saved-row {
  width: 100%;
}

.wifi-action-bar {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
  margin-top: var(--space-2);
}

.wifi-dirty-hint {
  font-size: var(--text-xs);
  color: var(--warning-color);
}
</style>
