import { describe, expect, it } from 'vitest'
import { createI18n } from 'vue-i18n'
import { splitSourceHint, SOURCE_HINT_SENTINEL } from '@/composables/useRouteRules'
import zhCN from '@/locales/zh-CN'
import enUS from '@/locales/en-US'
import jaJP from '@/locales/ja-JP'
import ruRU from '@/locales/ru-RU'

/**
 * 规则页说明文案的回归测试。
 *
 * 说明文字里有一段需要加粗（「当前活动配置文件」），而四种语言的语序不同，
 * 不能把句子拆成三段拼接——语言包在句子里留一个 `{source}` 槽位，
 * 前端按槽位切开再把强调片段套上 `<strong>`。
 *
 * 这条测试保证：占位符在四个语言包里都存在（漏了就退化成整段展示、没有强调），
 * 且拼接后的文本与原文一致（没有丢字、没有多出 `{source}`）。
 */

const MESSAGES = { 'zh-CN': zhCN, 'en-US': enUS, 'ja-JP': jaJP, 'ru-RU': ruRU }

describe('规则页说明文案', () => {
  it.each(['zh-CN', 'en-US', 'ja-JP', 'ru-RU'] as const)(
    '%s：文案里有 {source} 槽位，且如实描述数据来源',
    (locale) => {
      const message = MESSAGES[locale].rules.aboutBody

      expect(message).toContain('{source}')
      expect(message).toContain('GetRules')
      expect(MESSAGES[locale].rules.aboutBodySource.length).toBeGreaterThan(0)
    },
  )

  it.each(['zh-CN', 'en-US', 'ja-JP', 'ru-RU'] as const)('%s：拼接后的文本与原文一致', (locale) => {
    const { aboutBody, aboutBodySource } = MESSAGES[locale].rules
    const hint = splitSourceHint(aboutBody, aboutBodySource)

    expect(hint.source).toBe(aboutBodySource)
    expect(`${hint.before}${hint.source}${hint.after}`).toBe(
      aboutBody.replace('{source}', aboutBodySource),
    )
    expect(hint.before + hint.after).not.toContain('{source}')
  })

  it('语言包漏掉占位符时整段展示，不渲染 undefined', () => {
    const hint = splitSourceHint('没有占位符的文案', '来源')

    expect(hint.before).toBe('没有占位符的文案')
    expect(hint.source).toBe('')
    expect(hint.after).toBe('')
  })

  it.each(['zh-CN', 'en-US', 'ja-JP', 'ru-RU'] as const)(
    '%s：经 vue-i18n 插值后仍能拆出强调片段（回归：未提供参数时占位符会被吃成空串）',
    (locale) => {
      const i18n = createI18n({
        legacy: false,
        locale,
        messages: { [locale]: MESSAGES[locale] },
      })
      const t = i18n.global.t

      // 真实渲染路径：先插值哨兵，再切分
      const hint = splitSourceHint(
        t('rules.aboutBody', { source: SOURCE_HINT_SENTINEL }),
        t('rules.aboutBodySource'),
      )

      expect(hint.source).toBe(MESSAGES[locale].rules.aboutBodySource)
      expect(hint.source.length).toBeGreaterThan(0)
      expect(`${hint.before}${hint.source}${hint.after}`).toBe(
        MESSAGES[locale].rules.aboutBody.replace(
          '{source}',
          MESSAGES[locale].rules.aboutBodySource,
        ),
      )
    },
  )
})
