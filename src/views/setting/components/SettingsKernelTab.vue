<template>
  <div class="setting-section">
    <div v-if="props.catalog && props.catalog.kernels.length > 0" class="kernel-selector">
      <button
        v-for="item in props.catalog.kernels"
        :key="item.id"
        type="button"
        class="kernel-card"
        :class="{
          selected: props.selectedKernel === item.id,
          active: props.activeKernel === item.id,
          busy: props.switchingKernel === item.id,
        }"
        :disabled="Boolean(props.switchingKernel) || props.downloading"
        :aria-pressed="props.selectedKernel === item.id"
        @click="props.onSelectKernel(item.id)"
      >
        <div class="kernel-card-head">
          <span class="kernel-card-name">{{ item.name }}</span>
          <span class="kernel-card-badge" :class="item.installed ? 'installed' : 'missing'">
            {{
              props.activeKernel === item.id
                ? props.t('setting.kernel.card.active')
                : item.installed
                  ? props.t('setting.kernel.card.installed')
                  : props.t('setting.kernel.card.missing')
            }}
          </span>
        </div>
        <div class="kernel-card-meta">
          {{ item.vendor }} · {{ item.config_file_name }}
          <template v-if="item.installed_version">
            · v{{ props.formatVersion(item.installed_version) }}</template
          >
        </div>
        <div class="kernel-card-desc">{{ item.description }}</div>
      </button>
    </div>

    <div class="kernel-status-row">
      <div class="kernel-version-badge" :class="versionBadgeClass">
        <n-icon :size="14">
          <CheckmarkCircleOutline v-if="isInstalled" />
          <AlertCircleOutline v-else />
        </n-icon>
        <span>{{ versionDisplay }}</span>
      </div>
      <div class="kernel-status-info">
        <div class="setting-label">
          {{
            isInstalled ? props.t('setting.kernel.title') : props.t('setting.kernel.installPrompt')
          }}
        </div>
        <div class="setting-desc">{{ installStateDesc }}</div>
      </div>
      <!-- 允许手动切换版本，但下载指定版本前由 SettingView 弹出兼容性强制确认 -->
      <n-select
        :value="props.selectedKernelVersion"
        :options="props.kernelVersionOptions"
        :loading="props.loading"
        :disabled="props.downloading"
        size="small"
        style="width: 160px"
        placeholder="Latest"
        @update:value="props.onSelectedKernelVersionChange"
      />
    </div>

    <n-alert
      v-if="installAlert"
      class="kernel-install-alert"
      :type="installAlert.tone"
      :title="installAlert.title"
    >
      <div class="install-alert-body">
        <div v-if="installAlert.hint" class="install-alert-hint">{{ installAlert.hint }}</div>
        <div v-if="installAlert.detail" class="install-alert-detail">{{ installAlert.detail }}</div>
      </div>
    </n-alert>

    <KernelDiagnosisCard class="setting-diagnosis" />

    <div v-if="props.hasNewVersion" class="setting-alert warning">
      <n-icon :size="16">
        <WarningOutline />
      </n-icon>
      <span>
        {{
          props.t('setting.update.newVersionFound', {
            version: props.kernelLatestVersion || props.t('setting.newVersionFound'),
          })
        }}
      </span>
    </div>

    <div v-if="props.downloading" class="download-progress-card">
      <div class="progress-header">
        <span class="progress-label">{{ props.t('setting.kernel.downloading') }}</span>
        <span class="progress-value">{{ props.downloadProgress.toFixed(0) }}%</span>
      </div>
      <n-progress
        type="line"
        :percentage="props.downloadProgress"
        :processing="props.downloadProgress < 100"
        indicator-placement="inside"
      />
      <div v-if="props.downloadMessage" class="progress-msg">{{ props.downloadMessage }}</div>
    </div>

    <div class="setting-row">
      <div class="setting-info">
        <div class="setting-label">
          {{
            isInstalled ? props.t('setting.kernel.redownload') : props.t('setting.kernel.download')
          }}
        </div>
      </div>
      <n-button
        :type="isInstalled ? 'default' : 'primary'"
        :loading="props.loading"
        :disabled="props.downloading || Boolean(props.switchingKernel)"
        @click="props.downloadTheKernel"
      >
        <template #icon>
          <n-icon><DownloadOutline /></n-icon>
        </template>
        {{
          props.hasNewVersion
            ? props.t('setting.kernel.update')
            : isInstalled
              ? props.t('setting.kernel.redownload')
              : props.t('setting.kernel.download')
        }}
      </n-button>
    </div>

    <div class="kernel-sub-actions">
      <n-button
        text
        size="small"
        :disabled="props.downloading"
        @click="props.showManualDownloadModal"
      >
        <template #icon
          ><n-icon :size="14"><FolderOpenOutline /></n-icon
        ></template>
        {{ props.t('setting.kernel.manualDownload') }}
      </n-button>
      <span class="sub-divider"></span>
      <n-button text size="small" :disabled="props.downloading" @click="props.checkManualInstall">
        <template #icon
          ><n-icon :size="14"><RefreshOutline /></n-icon
        ></template>
        {{ props.t('setting.kernel.checkInstall') }}
      </n-button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import {
  DownloadOutline,
  FolderOpenOutline,
  RefreshOutline,
  WarningOutline,
  CheckmarkCircleOutline,
  AlertCircleOutline,
} from '@vicons/ionicons5'
import type { useKernelStore } from '@/stores'
import type { KernelCatalog } from '@/types/generated/KernelCatalog'
import type { KernelKind } from '@/types/generated/KernelKind'
import KernelDiagnosisCard from '@/components/kernel/KernelDiagnosisCard.vue'

type KernelStoreLike = ReturnType<typeof useKernelStore>

interface Option {
  label: string
  value: string | undefined
}

const props = defineProps<{
  t: (key: string, params?: Record<string, string | number>) => string
  kernelStore: KernelStoreLike
  catalog: KernelCatalog | null
  activeKernel: KernelKind
  selectedKernel: KernelKind
  switchingKernel: KernelKind | null
  selectedKernelVersion?: string
  kernelVersionOptions: Option[]
  hasNewVersion: boolean
  kernelLatestVersion: string
  downloading: boolean
  loading: boolean
  downloadProgress: number
  downloadMessage: string
  onSelectKernel: (kernel: KernelKind) => void | Promise<void>
  onSelectedKernelVersionChange: (value: string | undefined) => void
  downloadTheKernel: () => void | Promise<void>
  showManualDownloadModal: () => void
  checkManualInstall: () => void | Promise<void>
  formatVersion: (value: string) => string
}>()

const selectedEntry = computed(
  () => props.catalog?.kernels.find((item) => item.id === props.selectedKernel) ?? null,
)

const isInstalled = computed(() => {
  if (selectedEntry.value) return selectedEntry.value.installed
  return props.selectedKernel === props.activeKernel && props.kernelStore.isKernelInstalled
})

const selectedVersionText = computed(() => {
  const entryVersion = selectedEntry.value?.installed_version || ''
  if (entryVersion) return entryVersion
  if (props.selectedKernel === props.activeKernel) return props.kernelStore.getVersionString()
  return ''
})

const versionDisplay = computed(() => {
  if (!isInstalled.value) return props.t('setting.notInstalled')
  const version = props.formatVersion(selectedVersionText.value)
  return version ? `v${version}` : '—'
})

const versionBadgeClass = computed(() => (isInstalled.value ? 'installed' : 'missing'))

const installStateDesc = computed(() => {
  if (!isInstalled.value) return props.t('setting.kernel.installState.missingHint')
  if (props.selectedKernel !== props.activeKernel) {
    return props.t('setting.kernel.installState.readyToSwitch')
  }
  if (props.kernelStore.isRunning) return props.t('setting.kernel.installState.running')
  return props.t('setting.kernel.installState.installedNotRunning')
})

interface InstallAlert {
  tone: 'error' | 'warning' | 'info'
  title: string
  hint?: string
  detail?: string
}

const installAlert = computed<InstallAlert | null>(() => {
  const state = selectedEntry.value?.install_state
  if (!state) return null

  if (state === 'file_lost') {
    return {
      tone: 'error',
      title: props.t('setting.kernel.installState.fileLost'),
      hint: props.t('setting.kernel.installState.fileLostHint'),
    }
  }
  if (state === 'unreadable') {
    return {
      tone: 'error',
      title: props.t('setting.kernel.installState.unreadable'),
      hint: props.t('setting.kernel.installState.unreadableHint'),
    }
  }
  if (state === 'missing') {
    return {
      tone: 'warning',
      title: props.t('setting.kernel.installState.missing'),
      hint: props.t('setting.kernel.installState.missingHint'),
    }
  }
  return null
})
</script>

<style scoped>
.kernel-selector {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(220px, 100%), 1fr));
  gap: var(--space-3);
  margin-bottom: var(--space-4);
}

.kernel-card {
  display: flex;
  flex-direction: column;
  align-items: stretch;
  min-width: 0;
  gap: 6px;
  padding: var(--space-3) var(--space-4);
  border-radius: var(--radius-md);
  border: 1px solid var(--panel-border);
  background: var(--bg-surface-2);
  color: inherit;
  text-align: left;
  cursor: pointer;
  transition:
    border-color 0.15s ease,
    background 0.15s ease,
    box-shadow 0.15s ease;
}

.kernel-card:hover:not(:disabled) {
  border-color: var(--primary-border, var(--primary-color));
}

.kernel-card.selected {
  border-color: var(--primary-color);
  box-shadow: 0 0 0 1px var(--primary-color) inset;
}

.kernel-card:disabled {
  cursor: not-allowed;
  opacity: 0.72;
}

.kernel-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
}

.kernel-card-name {
  font-size: var(--text-base);
  font-weight: 700;
  color: var(--text-primary);
}

.kernel-card-badge {
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  font-size: var(--text-xs);
  font-weight: 600;
}

.kernel-card-badge.installed {
  background: var(--success-soft);
  color: var(--success-color);
}

.kernel-card-badge.missing {
  background: var(--error-soft);
  color: var(--error-color);
}

.kernel-card-meta {
  font-size: var(--text-xs);
  color: var(--text-secondary);
}

.kernel-card-desc {
  font-size: var(--text-xs);
  color: var(--text-tertiary);
  line-height: 1.5;
  overflow-wrap: anywhere;
}

.kernel-status-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-3) var(--space-4);
  padding: var(--space-4) 0;
}

.kernel-version-badge {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 5px 12px;
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  font-weight: 700;
  flex-shrink: 0;
}

.kernel-version-badge.installed {
  background: var(--success-soft);
  color: var(--success-color);
}

.kernel-version-badge.missing {
  background: var(--error-soft);
  color: var(--error-color);
}

.kernel-status-info {
  flex: 1 1 150px;
  min-width: 0;
}

.kernel-status-row :deep(.n-select) {
  flex: 0 0 auto;
  max-width: 100%;
}

.download-progress-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-4);
  border-radius: var(--radius-md);
  background: var(--bg-surface-2);
  border: 1px solid var(--panel-border);
}

.progress-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.progress-label {
  font-size: var(--text-sm);
  font-weight: 500;
  color: var(--text-secondary);
}

.progress-value {
  font-size: var(--text-sm);
  font-weight: 700;
  color: var(--primary-color);
}

.progress-msg {
  font-size: var(--text-xs);
  color: var(--text-tertiary);
  text-align: center;
}

.kernel-sub-actions {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-3);
  padding: var(--space-1) 0 var(--space-2);
}

.sub-divider {
  width: 3px;
  height: 3px;
  border-radius: var(--radius-pill);
  background: var(--text-tertiary);
}

.install-alert-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.kernel-install-alert {
  border-radius: var(--radius-sm);
  margin-bottom: var(--space-2);
}

.install-alert-hint {
  white-space: pre-wrap;
  word-break: break-word;
}

.install-alert-detail {
  white-space: pre-wrap;
  word-break: break-word;
  font-family: var(--font-mono, monospace);
  font-size: var(--text-xs);
  color: var(--text-tertiary);
}

.setting-diagnosis {
  margin-top: var(--space-3);
}
</style>
