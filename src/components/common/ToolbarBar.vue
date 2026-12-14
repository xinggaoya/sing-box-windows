<template>
  <div class="toolbar-bar">
    <div class="toolbar-left">
      <div v-if="$slots.tabs" class="toolbar-tabs">
        <slot name="tabs"></slot>
      </div>
      <div v-if="$slots.filters" class="toolbar-filters">
        <slot name="filters"></slot>
      </div>
    </div>
    <div v-if="$slots.stats" class="toolbar-stats">
      <slot name="stats"></slot>
    </div>
  </div>
</template>

<script lang="ts" setup>
/**
 * 工具栏容器：左侧 tabs + filters，右侧统计区。
 * 用于日志/连接/规则页统一顶部条结构。
 */
</script>

<style scoped>
.toolbar-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  flex-wrap: wrap;
  padding: var(--space-3) var(--space-4);
  background: var(--panel-bg);
  border: 1px solid var(--panel-border);
  border-radius: var(--radius-lg);
  box-shadow: var(--panel-shadow);
}

.toolbar-left {
  display: flex;
  align-items: center;
  gap: var(--space-4);
  flex-wrap: wrap;
  min-width: 0;
}

.toolbar-tabs {
  display: flex;
  align-items: center;
  /* tabs 与 filters 之间的视觉分隔 */
  padding-right: var(--space-4);
  border-right: 1px solid var(--border-color);
}

/* 当 tabs 为空（不传该插槽）时不显示多余分隔线 */
.toolbar-tabs:empty {
  display: none;
}

/* 压缩 naive-ui n-tabs(segment) 自带内边距，避免挤占 filters 空间 */
.toolbar-tabs :deep(.n-tabs) {
  --n-tab-padding: 5px 12px;
}

.toolbar-tabs :deep(.n-tabs-tab) {
  padding: 5px 12px !important;
}

.toolbar-tabs :deep(.n-tabs-nav--segment-type) {
  padding: 2px;
}

.toolbar-filters {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
}

.toolbar-stats {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
}

@media (max-width: 768px) {
  .toolbar-bar {
    flex-direction: column;
    align-items: stretch;
    gap: var(--space-2);
  }

  .toolbar-tabs {
    padding-right: 0;
    border-right: none;
    padding-bottom: var(--space-3);
    border-bottom: 1px solid var(--border-color);
  }

  .toolbar-left {
    /* flex 子项的默认 min-width:auto 会让 nowrap 的筛选条撑破父容器，
       表现为内容溢出卡片右边缘、被页面裁掉 */
    min-width: 0;
    max-width: 100%;
  }

  /* 筛选器保持**一行**横向滚动：
     桌面端的自动换行在手机上会把搜索框 + 3 个下拉 + 排序堆成 3~4 行，
     首屏直接被吃掉一半。 */
  .toolbar-filters {
    flex-wrap: nowrap;
    overflow-x: auto;
    -webkit-overflow-scrolling: touch;
    padding-bottom: 2px;
    scrollbar-width: none;
    min-width: 0;
    max-width: 100%;
  }

  /* 全局 `::-webkit-scrollbar` 会被部分组件库的选择器抢先命中，
     这里对准滚动容器本体再关一次 */
  .toolbar-filters::-webkit-scrollbar {
    display: none;
  }

  .toolbar-filters > * {
    flex-shrink: 0;
  }

  /* 搜索框在滚动条里给个固定且够用的宽度 */
  .toolbar-filters :deep(.n-input) {
    width: 180px;
  }

  .toolbar-filters :deep(.n-base-selection) {
    min-width: 120px;
  }

  .toolbar-stats {
    justify-content: flex-start;
    flex-wrap: wrap;
    min-width: 0;
    max-width: 100%;
  }
}
</style>
