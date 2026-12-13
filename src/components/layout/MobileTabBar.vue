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
  { label: t('nav.home'), key: 'home', icon: HomeOutline },
  { label: t('nav.subscription'), key: 'subscription', icon: FolderOutline },
  { label: t('nav.proxy'), key: 'proxy', icon: SwapHorizontalOutline },
  { label: t('nav.connections'), key: 'connections', icon: LinkOutline },
  { label: t('nav.logs'), key: 'logs', icon: DocumentTextOutline },
  { label: t('nav.settings'), key: 'settings', icon: SettingsOutline },
])
</script>

<style scoped>
.mobile-tabbar {
  display: flex;
  align-items: stretch;
  height: 56px;
  padding-bottom: env(safe-area-inset-bottom, 0);
  background: var(--bg-surface);
  border-top: 1px solid var(--border-color);
  flex-shrink: 0;
}

.tab-item {
  flex: 1;
  min-width: 0;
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
