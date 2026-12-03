import { ref } from 'vue'
import { proxyService } from '@/services/proxy-service'
import type { RouteRule } from '@/types/generated/RouteRule'

/**
 * 说明文案里的占位符。
 *
 * 说明文字需要把「当前活动配置文件」这几个字加粗，而四种语言的语序不同，
 * 不能把句子拆成三段拼接，只能让语言包在句子里留一个 `{source}` 槽位。
 */
export const SOURCE_HINT_PLACEHOLDER = '{source}'

/**
 * 哨兵字符：vue-i18n 在**没有提供**命名参数时，会把 `{source}` 直接替换成空串，
 * 于是「拿到已插值的文案再按 `{source}` 切开」这条路根本走不通
 * （实测表现为强调片段消失，文案变成「路由规则来自 的 route.rules」）。
 *
 * 正确做法是插值时先塞一个**不可能出现在文案里**的哨兵，拿到结果再按哨兵切开。
 * 选 ``（SOH 控制符）是因为它不在 HTML 转义范围内，vue-i18n 的
 * `escapeParameter` 不会动它。
 */
export const SOURCE_HINT_SENTINEL = 'source'

/**
 * 把带占位符的说明文案拆成「前段 / 强调片段 / 后段」。
 *
 * 之所以自己拆而不用 vue-i18n 的 `<i18n-t>`：`<i18n-t>` 会去父组件找 i18n scope，
 * 本项目没有组件级 `<i18n>` 块，它每次渲染都会在控制台打一条
 * "Not found parent scope" 警告。
 *
 * 同时兼容两种输入：
 * - 已用哨兵插值过的文案（渲染路径）
 * - 语言包原文里仍是 `{source}` 字面量（测试与直接调用）
 *
 * 语言包里漏掉占位符时不抛错也不渲染 `undefined`：直接整段展示原文（只是没有强调）。
 */
export const splitSourceHint = (template: string, source: string) => {
  const bySentinel = template.split(SOURCE_HINT_SENTINEL)
  if (bySentinel.length === 2) {
    return { before: bySentinel[0], source, after: bySentinel[1] }
  }
  const byPlaceholder = template.split(SOURCE_HINT_PLACEHOLDER)
  if (byPlaceholder.length === 2) {
    return { before: byPlaceholder[0], source, after: byPlaceholder[1] }
  }
  return { before: template, source: '', after: '' }
}

/**
 * 规则页「路由规则」的数据逻辑。
 *
 * ## 数据来源
 *
 * sing-box 1.14.4 官方 gRPC API **没有** `GetRules` 方法，后端的 `get_rules` 命令已被删除。
 * 现在读的是**当前活动配置文件**里的 `route.rules`（`get_route_rules`）——
 * 那正是内核启动时加载的那份配置。
 *
 * ## 为什么必须区分「加载失败」和「没有规则」
 *
 * 后端在读不到配置 / 解析失败 / 配置里没有 `route.rules` 时一律返回 **Err**，
 * 前端如果把 catch 里也渲染成「暂无规则」，用户就会以为是自己没配规则，
 * 实际上可能是配置文件路径丢了、JSON 坏了、或者用的是订阅原始配置。
 * 所以这里把「错误」与「空列表」分成两个独立状态，由页面分别渲染。
 */
export function useRouteRules() {
  /** 规则列表 */
  const rules = ref<RouteRule[]>([])
  /** 加载中 */
  const loading = ref(false)
  /** 加载失败时的后端错误文案（null = 没有失败） */
  const error = ref<string | null>(null)

  const refresh = async () => {
    if (loading.value) return
    loading.value = true
    error.value = null
    try {
      const result = await proxyService.getRouteRules()
      rules.value = Array.isArray(result?.rules) ? result.rules : []
    } catch (e) {
      console.warn('[useRouteRules] get_route_rules failed:', e)
      rules.value = []
      error.value = e instanceof Error ? e.message : String(e)
    } finally {
      loading.value = false
    }
  }

  return { rules, loading, error, refresh }
}
