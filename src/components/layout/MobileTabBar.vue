<template>
  <nav class="mobile-tabbar" role="navigation" :aria-label="t('nav.navigation')">
    <button
      v-for="item in items"
      :key="item.key"
      type="button"
      class="tab-item"
      :class="{ active: currentMenu === item.key }"
      :aria-current="currentMenu === item.key ? 'page' : undefined"
      @click="emit('select', item.key)"
    >
      <n-icon :size="22" class="tab-icon">
        <component :is="item.icon" />
      </n-icon>
      <span class="tab-label">{{ item.label }}</span>
    </button>
  </nav>
</template>

<script lang="ts" setup>
import { computed, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  HomeOutline,
  FolderOutline,
  SwapHorizontalOutline,
  LinkOutline,
  DocumentTextOutline,
  SettingsOutline,
} from '@vicons/ionicons5'

defineOptions({
  name: 'MobileTabBar',
})

export interface MobileTabItem {
  label: string
  key: string
  icon: Component
}

defineProps<{
  currentMenu: string
}>()

const emit = defineEmits<{
  (e: 'select', key: string): void
}>()

const { t } = useI18n()

/**
 * 移动端底部导航项。
 *
 * 只放**高频**页面：手机屏幕放不下 8 个入口，
 * 出站 / 规则这类低频页面从首页与设置页进入。
 */
const items = computed<MobileTabItem[]>(() => [
  // 用短标签：窄屏每项只有 ~65px，`Subscription` / `Connections` 会被截成
  // 「Subscrip…」「Connecti…」，六个 Tab 一起变成省略号。
  { label: t('nav.homeShort'), key: 'home', icon: HomeOutline },
  { label: t('nav.subscriptionShort'), key: 'subscription', icon: FolderOutline },
  { label: t('nav.proxyShort'), key: 'proxy', icon: SwapHorizontalOutline },
  { label: t('nav.connectionsShort'), key: 'connections', icon: LinkOutline },
  { label: t('nav.logsShort'), key: 'logs', icon: DocumentTextOutline },
  { label: t('nav.settingsShort'), key: 'settings', icon: SettingsOutline },
])
</script>

<style scoped>
.mobile-tabbar {
  display: flex;
  align-items: stretch;
  /* 全局是 `box-sizing: border-box`：高度必须把安全区**加进去**，
     否则 `height: 56px` 里的 padding 会吃掉内容区，
     手势导航条下的文字只剩一半（实机现象）。 */
  height: calc(56px + env(safe-area-inset-bottom, 0px));
  padding-bottom: env(safe-area-inset-bottom, 0px);
  /* 横屏时刘海可能出现在左右两侧 */
  padding-left: env(safe-area-inset-left, 0px);
  padding-right: env(safe-area-inset-right, 0px);
  background: var(--bg-surface);
  border-top: 1px solid var(--border-color);
  flex-shrink: 0;
  /* 阻挡滚动链，避免内容区滚到底时把整页带起来 */
  overscroll-behavior: contain;
}

.tab-item {
  flex: 1;
  min-width: 0;
  /* 触摸目标 ≥ 44px（Android Material / WCAG 2.5.5） */
  min-height: 44px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 3px;
  border: none;
  background: transparent;
  cursor: pointer;
  color: var(--text-tertiary);
  transition: color var(--transition-fast);
  -webkit-tap-highlight-color: transparent;
}

.tab-item:active {
  opacity: 0.6;
}

.tab-item.active {
  color: var(--primary-color);
}

.tab-icon {
  flex-shrink: 0;
}

.tab-label {
  font-size: var(--text-xs);
  line-height: 1.2;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
