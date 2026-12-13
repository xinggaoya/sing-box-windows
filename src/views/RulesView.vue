<template>
  <div class="page-shell rules-page">
    <PageHeader :title="t('rules.title')" :subtitle="t('rules.subtitle')" />

    <n-space vertical :size="12">
      <!-- 路由规则（来自当前活动配置文件，只读） -->
      <n-card :title="t('rules.routeRules')" size="small">
        <template #header-extra>
          <n-space :size="8" align="center">
            <n-tag :type="kernelRunning ? 'success' : 'default'" size="small" :bordered="false">
              {{ kernelRunning ? t('common.running') : t('common.stopped') }}
            </n-tag>
            <n-button size="small" secondary :loading="loading" @click="refresh">
              <template #icon>
                <n-icon :size="14"><ReloadOutline /></n-icon>
              </template>
              {{ t('common.refresh') }}
            </n-button>
          </n-space>
        </template>

        <!-- 加载中 -->
        <div v-if="loading" class="rules-loading">
          <span class="rules-spinner" />
          <span>{{ t('rules.loadingRules') }}</span>
        </div>

        <!-- 加载失败：如实展示后端原因，不伪装成「暂无规则」 -->
        <n-alert v-else-if="error" type="error" :bordered="false" size="small" class="rules-error">
          <div class="rules-error-title">{{ t('rules.loadFailed') }}</div>
          <div class="rules-error-detail">{{ error }}</div>
        </n-alert>

        <!-- 加载成功，但活动配置里确实没有路由规则 -->
        <n-empty v-else-if="rules.length === 0" :description="t('rules.emptyNoRules')" />

        <n-data-table
          v-else
          :columns="columns"
          :data="rules"
          :pagination="pagination"
          :bordered="false"
          :max-height="520"
          :scroll-x="680"
          size="small"
        />

        <p class="rules-hint">
          {{ aboutHint.before }}<strong v-if="aboutHint.source">{{ aboutHint.source }}</strong
          >{{ aboutHint.after }}
        </p>
      </n-card>

      <!-- 自定义规则（本地持久化 + 写配置文件 + 重启内核生效） -->
      <n-card :title="t('rules.custom.title')" size="small">
        <template #header-extra>
          <n-tag type="info" size="small" :bordered="false">
            {{ t('rules.custom.badge') }}
          </n-tag>
        </template>
        <CustomRulePanel />
      </n-card>
    </n-space>
  </div>
</template>

<script setup lang="ts">
import { computed, h, onMounted, ref } from 'vue'
import { ReloadOutline } from '@vicons/ionicons5'
import { NTag, NTooltip, type DataTableColumns } from 'naive-ui'
import PageHeader from '@/components/common/PageHeader.vue'
import CustomRulePanel from '@/components/rules/CustomRulePanel.vue'
import { useI18n } from 'vue-i18n'
import { useRouteRules, splitSourceHint, SOURCE_HINT_SENTINEL } from '@/composables/useRouteRules'
import { useKernelStore } from '@/stores/kernel/KernelStore'
import type { RouteMatcher } from '@/types/generated/RouteMatcher'
import type { RouteRule } from '@/types/generated/RouteRule'

defineOptions({ name: 'RulesView' })
const { t } = useI18n()
const kernelStore = useKernelStore()

const { rules, loading, error, refresh } = useRouteRules()

/** 内核真实运行状态（与内核 store 共用同一份来源，不另造轮询） */
const kernelRunning = computed(() => kernelStore.isRunning)

/** 卡片说明：数据来源如实描述（活动配置文件 route.rules），来源短语加粗 */
const aboutHint = computed(() =>
  // 用哨兵插值：vue-i18n 会把未提供的 `{source}` 吃成空串，
  // 那样就再也切不出「当前活动配置文件」这段要加粗的文本了。
  splitSourceHint(
    t('rules.aboutBody', { source: SOURCE_HINT_SENTINEL }),
    t('rules.aboutBodySource'),
  ),
)

const pagination = ref({ pageSize: 20 })

/** 单元格最多直接展示的匹配条件数量，超出部分收进 tooltip */
const MAX_VISIBLE_MATCHERS = 3

type TagType = 'default' | 'info' | 'success' | 'warning' | 'error'

/** 动作 → 标签配色 */
const ACTION_TAG_TYPE: Record<string, TagType> = {
  route: 'info',
  reject: 'error',
  sniff: 'warning',
  'hijack-dns': 'warning',
  resolve: 'default',
}

const actionTagType = (action: string): TagType => ACTION_TAG_TYPE[action] ?? 'default'

/** 原始 JSON 美化：后端给的是压缩后的字符串，格式化后再展示 */
const formatRaw = (raw: string): string => {
  if (!raw) return ''
  try {
    return JSON.stringify(JSON.parse(raw), null, 2)
  } catch {
    return raw
  }
}

/** 单条匹配条件：`kind: v1, v2`（kind 用等宽字体） */
const renderMatcher = (matcher: RouteMatcher) =>
  h('span', { class: 'rule-matcher' }, [
    h('code', { class: 'rule-matcher-kind' }, matcher.kind),
    h('span', { class: 'rule-matcher-values' }, matcher.values.join(', ')),
  ])

/** 匹配条件列：最多直出 3 条，hover 显示全部 */
const renderMatchers = (row: RouteRule) => {
  const matchers = Array.isArray(row.matchers) ? row.matchers : []
  if (matchers.length === 0) {
    return h('span', { class: 'rules-cell-empty' }, '—')
  }

  const visible = matchers.slice(0, MAX_VISIBLE_MATCHERS)
  const overflow = matchers.length > visible.length

  const content = h('span', { class: 'rule-matchers' }, [
    ...visible.map(renderMatcher),
    overflow ? h('span', { class: 'rule-matchers-more' }, '…') : null,
  ])

  if (!overflow) return content

  return h(
    NTooltip,
    { trigger: 'hover', placement: 'top' },
    {
      trigger: () => content,
      default: () => h('div', { class: 'rule-matchers-tip' }, matchers.map(renderMatcher)),
    },
  )
}

const columns = computed<DataTableColumns<RouteRule>>(() => [
  {
    title: t('rules.columnIndex'),
    key: 'index',
    width: 60,
    render(row: RouteRule) {
      // 序号列同时承载「原始 JSON」入口：sing-box 的规则是顺序匹配，raw 能看出完整条件
      return h(
        NTooltip,
        { trigger: 'hover', placement: 'top' },
        {
          trigger: () => h('span', { class: 'rule-index' }, String(row.index + 1)),
          default: () => h('pre', { class: 'rule-raw' }, formatRaw(row.raw)),
        },
      )
    },
  },
  {
    title: t('rules.columnAction'),
    key: 'action',
    width: 120,
    render(row: RouteRule) {
      const action = row.action || 'route'
      return h(
        NTag,
        { size: 'small', type: actionTagType(action), bordered: false },
        { default: () => action },
      )
    },
  },
  {
    title: t('rules.columnMatchers'),
    key: 'matchers',
    render(row: RouteRule) {
      return renderMatchers(row)
    },
  },
  {
    title: t('rules.columnOutbound'),
    key: 'outbound',
    width: 180,
    render(row: RouteRule) {
      return h('span', { class: 'rules-cell-outbound' }, row.outbound || '—')
    },
  },
])

onMounted(() => {
  void refresh()
})
</script>

<style scoped>
/* 页面样式抽到 `@/assets/views/RulesView.css`，与其它页面保持一致。 */
@import '@/assets/views/RulesView.css';
</style>
