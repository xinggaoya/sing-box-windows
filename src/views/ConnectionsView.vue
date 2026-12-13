<template>
  <div class="page-shell connections-page">
    <PageHeader :title="t('connections.title')" :subtitle="t('connections.subtitle')">
      <template #actions>
        <n-space>
          <n-button secondary @click="refreshConnections">
            <template #icon>
              <n-icon><RefreshOutline /></n-icon>
            </template>
            {{ t('common.refresh') }}
          </n-button>
          <n-button secondary @click="connectionStore.togglePaused()">
            <template #icon>
              <n-icon>
                <PauseOutline v-if="!connectionStore.paused" />
                <PlayOutline v-else />
              </n-icon>
            </template>
            {{ connectionStore.paused ? proxyLabels.resume : proxyLabels.pause }}
          </n-button>
          <n-button
            type="error"
            secondary
            :loading="connectionStore.isClosingAll"
            @click="closeAll"
          >
            <template #icon>
              <n-icon><CloseOutline /></n-icon>
            </template>
            {{ proxyLabels.closeAll }}
          </n-button>
        </n-space>
      </template>
    </PageHeader>

    <ToolbarBar>
      <template #tabs>
        <n-tabs
          :value="connectionStore.activeTab"
          type="segment"
          size="small"
          @update:value="updateActiveTab"
        >
          <n-tab-pane name="active" :tab="proxyLabels.active" />
          <n-tab-pane name="closed" :tab="proxyLabels.closed" />
        </n-tabs>
      </template>
      <template #filters>
        <n-input
          v-model:value="connectionStore.searchQuery"
          :placeholder="t('connections.searchPlaceholder')"
          clearable
          size="small"
          class="search-input"
        >
          <template #prefix>
            <n-icon><SearchOutline /></n-icon>
          </template>
        </n-input>
        <n-select
          v-model:value="connectionStore.sourceIPFilter"
          :options="sourceIpOptions"
          clearable
          size="small"
          :placeholder="proxyLabels.sourceFilter"
          class="source-select"
        />
        <n-select
          v-model:value="connectionStore.sortKey"
          :options="sortOptions"
          size="small"
          class="sort-select"
        />
        <n-select
          v-model:value="connectionStore.groupingKey"
          :options="groupingOptions"
          clearable
          size="small"
          class="sort-select"
          :placeholder="proxyLabels.grouping"
        />
        <n-button
          size="small"
          quaternary
          @click="connectionStore.sortDesc = !connectionStore.sortDesc"
        >
          <template #icon>
            <n-icon>
              <ArrowDownOutline v-if="connectionStore.sortDesc" />
              <ArrowUpOutline v-else />
            </n-icon>
          </template>
          {{ proxyLabels.sortOrder }}
        </n-button>
      </template>
      <template #stats>
        <n-tag size="small" round :bordered="false" type="primary">
          {{ t('connections.activeConnections') }}: {{ connectionStore.activeConnections.length }}
        </n-tag>
        <n-tag size="small" round :bordered="false">
          {{ proxyLabels.closed }}: {{ connectionStore.closedConnections.length }}
        </n-tag>
        <n-tag size="small" round :bordered="false" type="warning">
          ↑ {{ formatBytes(connectionStore.connectionsTotal.upload) }}
        </n-tag>
        <n-tag size="small" round :bordered="false" type="success">
          ↓ {{ formatBytes(connectionStore.connectionsTotal.download) }}
        </n-tag>
        <n-tag size="small" round :bordered="false" type="default">
          {{ proxyLabels.quickFilter }}:
          {{ connectionStore.quickFilterEnabled ? labelsOnOff.on : labelsOnOff.off }}
        </n-tag>
      </template>
    </ToolbarBar>

    <div v-if="!isMobile && groupedRows.length" class="table-card">
      <div class="connection-table-wrap">
        <table class="connection-table">
          <thead>
            <tr>
              <th>{{ t('connections.destination') }}</th>
              <th>{{ t('connections.download') }}</th>
              <th>{{ t('connections.upload') }}</th>
              <th>{{ t('connections.downloadSpeed') }}</th>
              <th>{{ t('connections.uploadSpeed') }}</th>
              <th>{{ t('connections.chain') }}</th>
              <th>{{ t('connections.rule') }}</th>
              <th>{{ t('connections.process') }}</th>
              <th class="action-column">{{ t('connections.actions') }}</th>
            </tr>
          </thead>
          <tbody v-for="group in groupedRows" :key="group.key || 'all'">
            <tr v-if="group.key" class="group-row">
              <td colspan="9">
                <div class="group-title">
                  <span>{{ group.key }}</span>
                  <n-tag size="tiny" round>{{ group.count }}</n-tag>
                </div>
              </td>
            </tr>
            <tr
              v-for="connection in group.items"
              :key="connection.id"
              class="connection-row"
              tabindex="0"
              @click="selectedConnection = connection"
              @keydown.enter="selectedConnection = connection"
              @keydown.space.prevent="selectedConnection = connection"
            >
              <td class="destination-cell">
                <span class="primary-cell">{{ getDestinationText(connection) }}</span>
                <span class="secondary-cell">{{ getSourceText(connection) }}</span>
              </td>
              <td>{{ formatBytes(connection.download) }}</td>
              <td>{{ formatBytes(connection.upload) }}</td>
              <td>{{ formatSpeed(connection.downloadSpeed || 0) }}</td>
              <td>{{ formatSpeed(connection.uploadSpeed || 0) }}</td>
              <td class="truncate-cell" :title="getChainText(connection)">
                {{ getChainText(connection) }}
              </td>
              <td class="truncate-cell" :title="getRuleText(connection)">
                {{ getRuleText(connection) }}
              </td>
              <td class="truncate-cell" :title="getProcessText(connection)">
                {{ getProcessText(connection) }}
              </td>
              <td class="action-cell">
                <n-button
                  v-if="connectionStore.activeTab === 'active'"
                  text
                  size="small"
                  type="error"
                  :loading="connectionStore.closingMap[connection.id]"
                  @click.stop="closeOne(connection.id)"
                  @keydown.stop
                >
                  {{ proxyLabels.close }}
                </n-button>
                <span v-else>-</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <!-- 移动端卡片列表：手机上横滚 9 列表格几乎不可读 -->
    <div v-else-if="isMobile && groupedRows.length" class="connection-cards">
      <template v-for="group in groupedRows" :key="group.key || 'all'">
        <div v-if="group.key" class="group-head">
          <span>{{ group.key }}</span>
          <n-tag size="tiny" round>{{ group.count }}</n-tag>
        </div>
        <button
          v-for="connection in group.items"
          :key="connection.id"
          type="button"
          class="conn-card"
          @click="selectedConnection = connection"
        >
          <span class="conn-card-top">
            <span class="conn-dest">{{ getDestinationText(connection) }}</span>
            <n-tag size="tiny" round :bordered="false" type="success">
              ↓ {{ formatBytes(connection.download) }}
            </n-tag>
          </span>
          <span class="conn-card-meta">
            <span class="conn-source">{{ getSourceText(connection) }}</span>
            <span class="conn-speed">
              ↑ {{ formatSpeed(connection.uploadSpeed || 0) }} · ↓
              {{ formatSpeed(connection.downloadSpeed || 0) }}
            </span>
          </span>
          <span class="conn-card-foot">
            <span class="conn-chain">{{ getChainText(connection) }}</span>
            <span
              v-if="connectionStore.activeTab === 'active'"
              class="conn-close"
              role="button"
              tabindex="0"
              :aria-label="proxyLabels.close"
              @click.stop="closeOne(connection.id)"
              @keydown.enter.stop="closeOne(connection.id)"
            >
              <n-icon :size="16"><CloseOutline /></n-icon>
            </span>
          </span>
        </button>
      </template>
    </div>

    <EmptyState
      v-else
      :title="
        connectionStore.activeTab === 'active'
          ? t('connections.noActiveConnections')
          : proxyLabels.noClosed
      "
      :icon="LinkOutline"
    />

    <n-modal
      v-model:show="detailVisible"
      preset="card"
      :title="proxyLabels.detailTitle"
      style="width: 720px"
    >
      <div v-if="selectedConnection" class="detail-grid">
        <div>
          <strong>ID</strong><span>{{ selectedConnection.id }}</span>
        </div>
        <div>
          <strong>{{ t('connections.rule') }}</strong
          ><span>{{ getRuleText(selectedConnection) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.source') }}</strong
          ><span>{{ getSourceText(selectedConnection) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.destination') }}</strong
          ><span>{{ getDestinationText(selectedConnection) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.process') }}</strong
          ><span>{{ getProcessText(selectedConnection) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.inbound') }}</strong
          ><span>{{
            selectedConnection.metadata.inboundName ||
            selectedConnection.metadata.inboundUser ||
            '-'
          }}</span>
        </div>
        <div>
          <strong>{{ t('connections.network') }}</strong
          ><span>{{ selectedConnection.metadata.network || '-' }}</span>
        </div>
        <div>
          <strong>{{ t('connections.type') }}</strong
          ><span>{{ selectedConnection.metadata.type || '-' }}</span>
        </div>
        <div>
          <strong>{{ t('connections.sniffHost') }}</strong
          ><span>{{ selectedConnection.metadata.sniffHost || '-' }}</span>
        </div>
        <div>
          <strong>{{ t('connections.remote') }}</strong
          ><span>{{ selectedConnection.metadata.remoteDestination || '-' }}</span>
        </div>
        <div>
          <strong>{{ t('connections.upload') }}</strong
          ><span>{{ formatBytes(selectedConnection.upload) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.download') }}</strong
          ><span>{{ formatBytes(selectedConnection.download) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.uploadSpeed') }}</strong
          ><span>{{ formatSpeed(selectedConnection.uploadSpeed || 0) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.downloadSpeed') }}</strong
          ><span>{{ formatSpeed(selectedConnection.downloadSpeed || 0) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.chain') }}</strong
          ><span>{{ getChainText(selectedConnection) }}</span>
        </div>
        <div>
          <strong>{{ t('connections.started') }}</strong
          ><span>{{ formatTimeAgo(selectedConnection.start) }}</span>
        </div>
      </div>
    </n-modal>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useMessage } from 'naive-ui'
import {
  ArrowDownOutline,
  ArrowUpOutline,
  CloseOutline,
  LinkOutline,
  PauseOutline,
  PlayOutline,
  RefreshOutline,
  SearchOutline,
} from '@vicons/ionicons5'
import PageHeader from '@/components/common/PageHeader.vue'
import ToolbarBar from '@/components/common/ToolbarBar.vue'
import EmptyState from '@/components/common/EmptyState.vue'
import { useConnectionStore } from '@/stores/kernel/ConnectionStore'
import { useSortableGroupedList } from '@/composables/useSortableGroupedList'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'
import { useI18n } from 'vue-i18n'

/** 连接排序/分组字段（与 ConnectionStore 中持久化的 sortKey 取值一致） */
type ConnectionSortKey =
  | 'start'
  | 'download'
  | 'upload'
  | 'downloadSpeed'
  | 'uploadSpeed'
  | 'host'
  | 'process'
  | 'rule'
  | 'sourceIP'
import type { ConnectionItem } from '@/types/events'
import { formatBytes, formatRelativeTime, formatSpeed } from '@/utils'

defineOptions({
  name: 'ConnectionsView',
})

const { t } = useI18n()
const { isMobile } = usePlatformCapabilities()
const message = useMessage()
const connectionStore = useConnectionStore()
const selectedConnection = ref<ConnectionItem | null>(null)

const proxyLabels = computed(() => ({
  active: t('connections.active'),
  closed: t('connections.closed'),
  pause: t('connections.pause'),
  resume: t('connections.resume'),
  close: t('connections.close'),
  closeAll: t('connections.closeAll'),
  sourceFilter: t('connections.sourceFilter'),
  sortOrder: t('connections.sortOrder'),
  grouping: t('connections.grouping'),
  quickFilter: t('connections.quickFilter'),
  detailTitle: t('connections.detailTitle'),
  noClosed: t('connections.noClosed'),
}))

const labelsOnOff = computed(() => ({
  on: t('connections.on'),
  off: t('connections.off'),
}))

const detailVisible = computed({
  get: () => !!selectedConnection.value,
  set: (value: boolean) => {
    if (!value) {
      selectedConnection.value = null
    }
  },
})

const sourceIpOptions = computed(() => {
  const values = new Set<string>()
  connectionStore.searchableConnections.forEach((connection) => {
    if (connection.metadata.sourceIP) {
      values.add(connection.metadata.sourceIP)
    }
  })
  return Array.from(values).map((value) => ({ label: value, value }))
})

const sortOptions = computed(() => {
  const labels: Record<string, string> = {
    start: t('connections.startTime'),
    download: t('connections.download'),
    upload: t('connections.upload'),
    downloadSpeed: t('connections.downloadSpeed'),
    uploadSpeed: t('connections.uploadSpeed'),
    host: t('connections.destinationAddress'),
    process: t('connections.process'),
    rule: t('connections.rule'),
  }

  return Object.entries(labels).map(([value, label]) => ({ label, value }))
})

const groupingOptions = computed(() => [
  { label: t('connections.groupByRule'), value: 'rule' },
  { label: t('connections.groupByProcess'), value: 'process' },
  { label: t('connections.groupByDestination'), value: 'host' },
  { label: t('connections.groupBySourceIP'), value: 'sourceIP' },
])

const filteredConnections = computed(() => {
  const query = connectionStore.searchQuery.trim().toLowerCase()
  return connectionStore.searchableConnections.filter((connection) => {
    const matchesQuery =
      !query ||
      connection.id.toLowerCase().includes(query) ||
      getDestinationText(connection).toLowerCase().includes(query) ||
      getSourceText(connection).toLowerCase().includes(query) ||
      getRuleText(connection).toLowerCase().includes(query) ||
      (connection.metadata.process || connection.metadata.processPath || '')
        .toLowerCase()
        .includes(query)

    const matchesSource =
      !connectionStore.sourceIPFilter ||
      connection.metadata.sourceIP === connectionStore.sourceIPFilter

    const matchesQuickFilter =
      !connectionStore.quickFilterEnabled ||
      !getRuleText(connection).toLowerCase().includes('direct')

    return matchesQuery && matchesSource && matchesQuickFilter
  })
})

// 排序/分组逻辑与日志页共用同一实现（见 useSortableGroupedList）
const { groups: groupedRows } = useSortableGroupedList<ConnectionItem, ConnectionSortKey>({
  source: filteredConnections,
  state: {
    // store 上是解包后的普通值，需包一层 computed 供 composable 响应式读取
    sortKey: computed(() => connectionStore.sortKey as ConnectionSortKey),
    sortDesc: computed(() => connectionStore.sortDesc),
    groupingKey: computed(() => (connectionStore.groupingKey ?? '') as ConnectionSortKey | ''),
  },
  getSortValue: (connection, key) => getSortValue(connection, key),
  // getGroupValue 的兜底分支会返回 start 时间戳(number)，统一转字符串
  getGroupKey: (connection, key) => {
    const value = getGroupValue(connection, key)
    return value === null || value === undefined ? undefined : String(value)
  },
})

const refreshConnections = async () => {
  await connectionStore.setupEventListeners()
  message.success(t('connections.refreshSuccess'))
}

const closeAll = async () => {
  try {
    await connectionStore.closeAllConnections()
    message.success(proxyLabels.value.closeAll)
  } catch (error) {
    message.error(String(error))
  }
}

const closeOne = async (id: string) => {
  try {
    await connectionStore.closeConnection(id)
    message.success(proxyLabels.value.close)
  } catch (error) {
    message.error(String(error))
  }
}

const updateActiveTab = (value: string) => {
  if (value === 'active' || value === 'closed') {
    connectionStore.activeTab = value
  }
}

const getSortValue = (connection: ConnectionItem, key: string) => {
  switch (key) {
    case 'download':
      return connection.download
    case 'upload':
      return connection.upload
    case 'downloadSpeed':
      return connection.downloadSpeed || 0
    case 'uploadSpeed':
      return connection.uploadSpeed || 0
    case 'host':
      return getDestinationText(connection)
    case 'process':
      return connection.metadata.process || connection.metadata.processPath || ''
    case 'rule':
      return getRuleText(connection)
    default:
      return new Date(connection.start).getTime()
  }
}

const getGroupValue = (connection: ConnectionItem, key: string) => {
  switch (key) {
    case 'rule':
      return connection.rule
    case 'process':
      return connection.metadata.process || connection.metadata.processPath
    case 'host':
      return getDestinationText(connection)
    case 'sourceIP':
      return connection.metadata.sourceIP
    default:
      return getSortValue(connection, key)
  }
}

const getSourceText = (connection: ConnectionItem) =>
  `${connection.metadata.sourceIP || '-'}:${connection.metadata.sourcePort || '-'}`

const getDestinationText = (connection: ConnectionItem) =>
  connection.metadata.remoteDestination ||
  connection.metadata.host ||
  `${connection.metadata.destinationIP || '-'}:${connection.metadata.destinationPort || '-'}`

const getRuleText = (connection: ConnectionItem) =>
  connection.rulePayload ? `${connection.rule} : ${connection.rulePayload}` : connection.rule || '-'

const getChainText = (connection: ConnectionItem) => connection.chains.join(' > ') || '-'

const getProcessText = (connection: ConnectionItem) =>
  connection.metadata.process || connection.metadata.processPath || '-'

// 1s 本地心跳：连接推送为事件驱动（仅变化时到达），用于让时长文案持续走动
const nowTick = ref(Date.now())
let nowTickTimer: ReturnType<typeof setInterval> | null = null
onMounted(() => {
  nowTickTimer = setInterval(() => {
    nowTick.value = Date.now()
  }, 1000)
})
onBeforeUnmount(() => {
  if (nowTickTimer) {
    clearInterval(nowTickTimer)
    nowTickTimer = null
  }
})

// 相对时间统一走 @/utils；nowTick 让「x 秒前」持续走动
const formatTimeAgo = (time: string) => formatRelativeTime(time, t, nowTick.value)

watch(
  () => connectionStore.activeTab,
  () => {
    selectedConnection.value = null
  },
)
</script>

<style scoped>
.connections-page {
  max-width: var(--content-max-width, 1440px);
  margin: 0 auto;
}

/* 工具栏内的输入/选择框固定宽度，避免 flex 布局下被挤压 */
.search-input {
  flex: 1 1 220px;
  min-width: 180px;
}

.source-select {
  width: 160px;
}

.sort-select {
  width: 150px;
}

.table-card {
  background: var(--panel-bg);
  border: 1px solid var(--panel-border);
  border-radius: var(--radius-lg);
  box-shadow: var(--panel-shadow);
  padding: var(--space-3) var(--space-4);
}

.connection-table-wrap {
  overflow-x: auto;
}

.connection-table {
  width: 100%;
  min-width: 1200px;
  border-collapse: collapse;
  table-layout: fixed;
}

.connection-table th {
  padding: 0 var(--space-3) var(--space-3);
  color: var(--text-tertiary);
  font-size: var(--text-xs);
  font-weight: 600;
  text-align: left;
  white-space: nowrap;
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.connection-table td {
  padding: var(--space-3);
  border-top: 1px solid var(--border-color);
  color: var(--text-secondary);
  vertical-align: middle;
  font-size: var(--text-sm);
}

.connection-table th:nth-child(1),
.connection-table td:nth-child(1) {
  width: 22%;
}

.connection-table th:nth-child(2),
.connection-table td:nth-child(2),
.connection-table th:nth-child(3),
.connection-table td:nth-child(3),
.connection-table th:nth-child(4),
.connection-table td:nth-child(4),
.connection-table th:nth-child(5),
.connection-table td:nth-child(5) {
  width: 9%;
}

.connection-table th:nth-child(6),
.connection-table td:nth-child(6),
.connection-table th:nth-child(7),
.connection-table td:nth-child(7),
.connection-table th:nth-child(8),
.connection-table td:nth-child(8) {
  width: 11.333%;
}

.connection-table th:nth-child(9),
.connection-table td:nth-child(9) {
  width: 8%;
}

.group-row td {
  padding: var(--space-4) var(--space-3) var(--space-2);
  border-top: 0;
  background: transparent;
}

.group-title {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  font-weight: 600;
  color: var(--text-primary);
  font-size: var(--text-sm);
}

.connection-row {
  cursor: pointer;
  outline: none;
  transition: background-color var(--transition-fast);
}

.connection-row:hover,
.connection-row:focus-visible {
  background: var(--bg-surface-2);
}

.destination-cell {
  min-width: 0;
}

.primary-cell,
.secondary-cell {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.primary-cell {
  color: var(--text-primary);
  font-weight: 600;
}

.secondary-cell {
  margin-top: 3px;
  color: var(--text-tertiary);
  font-size: var(--text-xs);
  font-family: var(--font-mono);
}

.truncate-cell {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.action-column,
.action-cell {
  text-align: right;
}

.detail-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-3);
}

.detail-grid div {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}

.detail-grid strong {
  font-size: var(--text-xs);
  color: var(--text-tertiary);
  font-weight: 600;
}

.detail-grid span {
  word-break: break-all;
  font-size: var(--text-sm);
  color: var(--text-primary);
}

/* ---------- 移动端：卡片列表 ---------- */
.connection-cards {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.group-head {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-1) 0;
  font-size: var(--text-xs);
  font-weight: 600;
  color: var(--text-tertiary);
}

.conn-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  width: 100%;
  /* 整卡可点，触摸目标远大于 44px */
  min-height: 76px;
  padding: var(--space-3) var(--space-4);
  text-align: left;
  border: 1px solid var(--panel-border);
  border-radius: var(--radius-md);
  background: var(--panel-bg);
  cursor: pointer;
  -webkit-tap-highlight-color: transparent;
}

.conn-card:active {
  background: var(--bg-surface-2);
}

.conn-card-top,
.conn-card-meta,
.conn-card-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  min-width: 0;
}

.conn-dest {
  font-size: var(--text-sm);
  font-weight: 600;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.conn-card-meta {
  font-size: var(--text-xs);
  color: var(--text-tertiary);
}

.conn-source,
.conn-chain {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.conn-speed {
  flex-shrink: 0;
  font-variant-numeric: tabular-nums;
}

.conn-card-foot {
  padding-top: var(--space-2);
  border-top: 1px solid var(--border-color);
}

.conn-chain {
  font-size: var(--text-xs);
  color: var(--text-secondary);
}

.conn-close {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  margin: -8px -8px -8px 0;
  border-radius: var(--radius-sm);
  color: var(--error-color);
}

.conn-close:active {
  background: var(--red-500-soft);
}

@media (max-width: 960px) {
  .detail-grid {
    grid-template-columns: 1fr;
  }
}
</style>
