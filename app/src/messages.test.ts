// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, expect, test, vi } from 'vitest'
import { backend } from './backend'
import { questionPlan } from './answers'
import { emptyFilters, filterLabels } from './filters'
import { feedback } from './locales/feedback'
import { catalogs, locale, preference, privacyText, resolveLanguage, searchText, systemLocale } from './messages'
import { locationLabel, sourceLabel } from './preview'

afterEach(() => {
  preference.value = 'system'
  systemLocale.value = 'zh-CN'
  vi.restoreAllMocks()
})

test('系统语言按偏好顺序匹配，中文优先看文字标记，再看地区', () => {
  for (const tag of ['zh', 'zh-CN', 'zh-SG', 'zh-Hans-HK']) expect(resolveLanguage([tag])).toBe('zh-CN')
  for (const tag of ['zh-TW', 'zh-HK', 'zh_MO', 'zh-Hant-CN']) expect(resolveLanguage([tag])).toBe('zh-TW')
  expect(resolveLanguage(['?', 'fr-CA', 'ja-JP', 'en'])).toBe('ja')
  expect(resolveLanguage(['en-GB', 'ja'])).toBe('en')
  expect(resolveLanguage(['de-DE'])).toBe('en')
  expect(resolveLanguage([])).toBe('en')
})

test('手动选择优先，改回跟随系统后立即切换，嵌套的外发规则一起更新', () => {
  systemLocale.value = 'ja'
  expect(locale.value).toBe('ja')
  expect(privacyText.modes.manual).toBe('毎回確認')
  preference.value = 'en'
  systemLocale.value = 'zh-TW'
  expect(searchText.found(1)).toBe('1 file found')
  expect(searchText.found(2)).toBe('2 files found')
  expect(privacyText.modes.manual).toBe('Ask every time')
  preference.value = 'system'
  expect(privacyText.modes.manual).toBe('每次確認')
  expect(searchText.contentPrompt).toBe('搜尋檔名和內文')
})

test('四份文案的键和类型相同，缺少嵌套项或空文案时失败', () => {
  function shape(group: object): object {
    return Object.fromEntries(Object.entries(group).map(([key, value]) => {
      if (typeof value === 'object') return [key, shape(value)]
      if (typeof value === 'string') expect(value.trim()).not.toBe('')
      return [key, typeof value]
    }))
  }
  const expected = shape(catalogs['zh-CN'])
  for (const catalog of Object.values(catalogs)) expect(shape(catalog)).toEqual(expected)
})

test('筛选条件、错误和出处标签随语言切换，路径、工作表名与原文保持原样', () => {
  preference.value = 'en'
  const labels = filterLabels({ ...emptyFilters(), until: '2026-12-01', types: 'pdf', noExtension: true }, [])
  expect(labels.map(l => l.text)).toEqual(['PDF, No extension', 'Through 2026-12-01'])
  expect(sourceLabel('第 1 页')).toBe('Page 1')
  expect(sourceLabel('第 2 张幻灯片备注')).toBe('Slide 2 · Speaker notes')
  expect(sourceLabel('第 2 张 · 备注')).toBe('Slide 2 · Speaker notes')
  expect(locationLabel({ kind: 'cell', start: 0, end: 2, label: '采购!B7' })).toBe('采购!B7')
  expect(feedback('第 12 个文件夹不可用，请检查路径和读取权限')).toContain('folder 12')
  expect(feedback('正则表达式有误，请检查括号和转义符')).toContain('regular expression')
  expect(feedback('预算/项目.pdf')).toBe('预算/项目.pdf')
  preference.value = 'zh-TW'
  expect(sourceLabel('工作表 1 · 第 2 行第 3 列')).toBe('工作表 1 · 第 2 列第 3 欄')
  preference.value = 'ja'
  expect(sourceLabel('第 3 行')).toBe('3 行目')
  expect(feedback('模型请求超时')).toContain('タイムアウト')
})

test('四种语言下问答仅在模型条件无效时回退，拒绝发送时中止', async () => {
  const interpret = vi.spyOn(backend, 'interpret')
  for (const lang of ['zh-CN', 'zh-TW', 'ja', 'en'] as const) {
    preference.value = lang
    interpret.mockRejectedValueOnce('模型返回的检索条件无效').mockRejectedValueOnce('未同意本次发送')
    expect(await questionPlan('预算', '2026-12-20')).toMatchObject({ fallback: true, plan: { text: '预算' } })
    await expect(questionPlan('预算', '2026-12-20')).rejects.toBe('未同意本次发送')
  }
})

test('四种语言区分外发任务和旧版记录，保留原文中的同名文字', async () => {
  const { auditLabel } = await import('./audit')
  for (const language of ['zh-CN', 'zh-TW', 'en', 'ja'] as const) {
    preference.value = language
    const labels = ['answer', 'results', 'compare', 'summary', 'map', 'merge', 'extract', 'verify', 'rewrite', 'expansion']
      .map(task => auditLabel({ task, purpose: 'chat', files: [] }))
    expect(new Set(labels).size).toBe(10)
    expect(auditLabel({ purpose: 'chat', files: [] })).toBe(privacyText.purpose.chat)
    if (language !== 'zh-CN') for (const error of ['文件夹已关闭外发', '请选择 1 至 2000 字', '原文已变化', '无法访问证据包', '请开始新的问答']) {
      expect(feedback(error)).not.toBe(error)
    }
  }
})

test('升级、体检、识别队列与键盘提示使用当前语言，读屏计数占位符完整', () => {
  for (const lang of ['zh-CN', 'zh-TW', 'en', 'ja'] as const) {
    preference.value = lang
    const { diagnosticText, keyboardText, healthText } = catalogs[lang]
    expect(diagnosticText.steps.split('、')).toHaveLength(9)
    expect(diagnosticText.index_stale).toContain(healthText.title)
    for (const template of [keyboardText.hit, keyboardText.item]) {
      expect(template.match(/\{[in]\}/g)?.sort()).toEqual(['{i}', '{n}'])
    }
    if (lang !== 'zh-CN') {
      for (const key of ['embedded_pending', 'counting', 'legacy_index', 'resume'] as const) {
        expect(diagnosticText[key]).not.toBe(catalogs['zh-CN'].diagnosticText[key])
      }
      for (const text of ['无法读取图片识别进度', '无法读取待解析文件', '无法读取文件清单', '引导步骤无效',
        '索引体检未完成', '创建示例项目失败', '示例文件清理未完成', '项目已删除，示例文件清理未完成',
        '缺少文档图片', '修复未完成，请重试', '无法创建示例资料，请检查目录权限和磁盘空间']) {
        expect(feedback(text)).not.toBe(text)
      }
    }
  }
})
