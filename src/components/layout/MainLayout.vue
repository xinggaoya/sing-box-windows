<template>
  <n-config-provider :theme="theme" :theme-overrides="themeOverrides">
    <div class="app-layout">
      <!-- 顶栏 -->
      <AppHeader
        :app-name="isMobile ? t('common.appNameShort') : t('common.appName')"
        :kernel-status-class="kernelStatusClass"
        :app-status-label="appStatusLabel"
        :upload-speed="trafficStore.traffic.up"
        :download-speed="trafficStore.traffic.down"
        :connection-count="connectionStore.activeConnections.length"
        :control-mode="windowControlMode"
        :is-mobile="isMobile"
        @home="onSelect('home')"
        @minimize="windowStore.minimizeWindow"
        @toggle-maximize="windowStore.toggleMaximize"
        @close="() => windowStore.closeToTray(router)"
      />

      <!-- 侧栏 + 内容 -->
      <div class="app-body">
        <!-- 桌面端用侧栏；移动端屏幕放不下 8 个入口，改用底部 Tab -->
        <!-- 导航按 isMobile 切：探测失败时兜底为桌面端，
             保证「桌面应用没启动、只用浏览器调试」时仍有侧栏可导航。 -->
        <AppSidebar
          v-if="!isMobile"
          :collapsed="collapsed"
          :current-menu="currentMenu"
          :menu-items="menuItems"
          :is-dark="themeStore.isDark"
          @select="onSelect"
          @toggle-theme="themeStore.toggleTheme"
          @toggle-collapse="collapsed = !collapsed"
        />

        <main class="app-content">
          <div class="content-container">
            <router-view v-slot="{ Component }">
              <transition name="page-fade" mode="out-in">
                <component :is="Component" :key="$route.path" />
              </transition>
            </router-view>
          </div>
        </main>
      </div>

      <!-- 移动端底部导航 -->
      <MobileTabBar v-if="isMobile" :current-menu="currentMenu" @select="onSelect" />
    </div>

    <!-- 更新弹窗 -->
    <UpdateModal
      v-model:show="showUpdateModal"
      :latest-version="updateInfo.latestVersion"
      :current-version="updateInfo.currentVersion"
      :download-url="updateInfo.downloadUrl"
      :release-page-url="updateInfo.releasePageUrl"
      :release-notes="updateInfo.releaseNotes"
      :release-date="updateInfo.releaseDate"
      :file-size="updateInfo.fileSize"
      :supports-in-app-update="updateInfo.supportsInAppUpdate"
      :platform-os="updateStore.platformOs"
      @update="handleUpdate"
      @cancel="handleUpdateCancel"
      @skip="handleUpdateSkip"
    />
  </n-config-provider>
</template>

<script lang="ts" setup>
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { useThemeStore } from '@/stores/app/ThemeStore'
import { useWindowStore } from '@/stores/app/WindowStore'
import { useUpdateStore } from '@/stores/app/UpdateStore'
import { useKernelStore } from '@/stores/kernel/KernelStore'
import { useTrafficStore } from '@/stores/kernel/TrafficStore'
import { useConnectionStore } from '@/stores/kernel/ConnectionStore'
import { useI18n } from 'vue-i18n'
import {
  HomeOutline,
  SwapHorizontalOutline,
  LinkOutline,
  DocumentTextOutline,
  SettingsOutline,
  FolderOutline,
  LayersOutline,
  AnalyticsOutline,
} from '@vicons/ionicons5'
import { useMessage } from 'naive-ui'
import UpdateModal from '@/components/UpdateModal.vue'
import AppHeader from './AppHeader.vue'
import AppSidebar, { type NavItem } from './AppSidebar.vue'
import MobileTabBar from './MobileTabBar.vue'
import { useKernelStatus } from '@/composables/useKernelStatus'
import { useWindowChrome } from '@/composables/useWindowChrome'
import { usePlatformCapabilities } from '@/composables/usePlatformCapabilities'
import { watchWindowShape } from '@/composables/useWindowShape'

defineOptions({
  name: 'MainLayout',
})

const router = useRouter()
const route = useRoute()
const collapsed = ref(false)
const message = useMessage()

// 窗口按钮由系统提供（macOS 红绿灯）还是需要自绘，由后端在启动时决定
const { mode: windowControlMode, load: loadWindowChrome } = useWindowChrome()

// 平台能力开关：移动端用底部 Tab 导航，并隐藏桌面专属入口
const { isMobile, load: loadPlatformCapabilities } = usePlatformCapabilities()

let stopWindowShapeSync: (() => void) | null = null

onMounted(async () => {
  // 先拿平台能力再读窗口模式：`get_window_control_mode` 是桌面专属命令，
  // 移动端未注册，顺序反了会先打一条「命令不存在」并把 mode 粘成 custom。
  await loadPlatformCapabilities()
  await loadWindowChrome()
  // Linux 圆角窗口最大化 / 全屏时要通过 class 去掉页面裁剪
  if (!isMobile.value) {
    stopWindowShapeSync = await watchWindowShape()
  }
})

onBeforeUnmount(() => {
  stopWindowShapeSync?.()
  stopWindowShapeSync = null
})

// Stores
const themeStore = useThemeStore()
const windowStore = useWindowStore()
const updateStore = useUpdateStore()
const kernelStore = useKernelStore()
const trafficStore = useTrafficStore()
const connectionStore = useConnectionStore()
const { t } = useI18n()
const { statusState: kernelStatusState, statusClass: kernelStatusClass } =
  useKernelStatus(kernelStore)

const appStatusLabel = computed(() => {
  switch (kernelStatusState.value) {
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

// 更新弹窗状态
const showUpdateModal = ref(false)
const updateInfo = ref({
  latestVersion: '',
  currentVersion: '',
  downloadUrl: '',
  releasePageUrl: '',
  releaseNotes: '',
  releaseDate: '',
  fileSize: 0,
  supportsInAppUpdate: false,
})

// 主题配置
const theme = computed(() => themeStore.naiveTheme)
const themeOverrides = computed(() => themeStore.themeOverrides)

// 菜单
const currentMenu = computed(() => {
  const path = route.path
  if (path === '/' || path === '/home') return 'home'

  const pathToMenuMap: Record<string, string> = {
    '/log': 'logs',
    '/sub': 'subscription',
    '/setting': 'settings',
    '/connections': 'connections',
    '/proxy': 'proxy',
    '/outbounds': 'outbounds',
    '/rules': 'rules',
  }
  return pathToMenuMap[path] || path.slice(1)
})

const menuItems = computed<NavItem[]>(() => [
  { label: t('nav.home'), key: 'home', icon: HomeOutline },
  { label: t('nav.subscription'), key: 'subscription', icon: FolderOutline },
  { label: t('nav.proxy'), key: 'proxy', icon: SwapHorizontalOutline },
  { label: t('nav.outbounds'), key: 'outbounds', icon: LayersOutline },
  { label: t('nav.connections'), key: 'connections', icon: LinkOutline },
  { label: t('nav.logs'), key: 'logs', icon: DocumentTextOutline },
  // 规则页：路由规则来自**活动配置文件**的 route.rules（sing-box 1.14.4 官方 gRPC
  // 并没有 GetRules）；自定义规则走「写配置文件 + 重启内核」路径（issue #62），
  // 不依赖 API。
  // 曾因「官方 API 未暴露规则管理接口」被注释掉，实际同一次迁移就已接好规则读取，
  // 入口一直没恢复（issue #69）—— 现恢复，并由 vitest 守护入口不得再消失。
  { label: t('nav.rules'), key: 'rules', icon: AnalyticsOutline },
  { label: t('nav.settings'), key: 'settings', icon: SettingsOutline },
])

// 导航
const onSelect = (key: string) => {
  if (key === 'home') {
    router.push('/')
  } else {
    const routeMap: Record<string, string> = {
      logs: '/log',
      subscription: '/sub',
      settings: '/setting',
      connections: '/connections',
      proxy: '/proxy',
      outbounds: '/outbounds',
      rules: '/rules',
    }
    router.push(routeMap[key] || `/${key}`)
  }
}

// 更新处理
const handleUpdate = async () => {
  try {
    if (updateInfo.value.supportsInAppUpdate) {
      message.info(t('setting.update.preparingDownload'))
      await updateStore.downloadAndInstallUpdate()
    } else {
      await updateStore.openReleasePage()
      showUpdateModal.value = false
    }
    showUpdateModal.value = false
  } catch (error) {
    const errMsg = error instanceof Error ? error.message : String(error)
    message.error(errMsg)
  }
}

const handleUpdateCancel = () => {
  showUpdateModal.value = false
}

const handleUpdateSkip = async () => {
  showUpdateModal.value = false
  await updateStore.skipCurrentVersion()
  message.success(t('setting.update.skipSuccess'))
}
</script>

<style scoped>
.app-layout {
  /* `dvh` 跟随移动端实际可视区域（地址栏 / 手势区变化时不会裁掉底部） */
  height: 100vh;
  height: 100dvh;
  display: flex;
  flex-direction: column;
  background: var(--bg-base);
  overflow: hidden;
}

.app-body {
  flex: 1;
  display: flex;
  min-height: 0;
}

.app-content {
  flex: 1;
  background: var(--bg-base);
  position: relative;
  min-width: 0;
}

.content-container {
  height: 100%;
  overflow-y: auto;
  overflow-x: hidden;
}

/* 页面过渡 */
.page-fade-enter-active,
.page-fade-leave-active {
  transition:
    opacity var(--transition-fast),
    transform var(--transition-fast);
}

.page-fade-enter-from {
  opacity: 0;
  transform: translateY(8px);
}

.page-fade-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}
</style>
