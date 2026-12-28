// SPDX-License-Identifier: AGPL-3.0-only
import { computed, ref, shallowReactive, watchSyncEffect } from 'vue'
import { app, productName } from '../src-tauri/tauri.conf.json'
import * as simplified from './locales/zh-CN'
import * as traditional from './locales/zh-TW'
import * as english from './locales/en'
import * as japanese from './locales/ja'

export const appName = app.windows[0].title
export const product = productName
export const languageNames = { 'zh-CN': '简体中文', 'zh-TW': '繁體中文', en: 'English', ja: '日本語' }
export type Locale = keyof typeof languageNames
export type Language = 'system' | Locale
type Messages = typeof simplified
export const catalogs: Record<Locale, Messages> = {
  'zh-CN': simplified, 'zh-TW': traditional, en: english, ja: japanese,
}

export function resolveLanguage(languages: readonly string[]): Locale {
  for (const tag of languages) {
    try {
      const { language, script, region } = new Intl.Locale(tag.replaceAll('_', '-'))
      if (language === 'zh') {
        if (script === 'Hans') return 'zh-CN'
        return script === 'Hant' || ['TW', 'HK', 'MO'].includes(region ?? '') ? 'zh-TW' : 'zh-CN'
      }
      if (language === 'en' || language === 'ja') return language
    } catch { /* 跳过无效的系统语言标签。 */ }
  }
  return 'en'
}

export const preference = ref<Language>('system')
export const systemLocale = ref<Locale>('zh-CN')
export const locale = computed(() => preference.value === 'system' ? systemLocale.value : preference.value)
export const displayName = computed(() => locale.value.startsWith('zh') ? appName : product)

// 保持各组件持有的文案对象引用，切换语言时只更新显示，保留正在执行的搜索和预览。
function section<K extends keyof Messages>(key: K): Messages[K] {
  const group = shallowReactive({ ...simplified[key] })
  watchSyncEffect(() => { Object.assign(group, catalogs[locale.value][key]) })
  return group
}

export const interfaceText = section('interfaceText')
export const evidenceText = section('evidenceText')
export const answerText = section('answerText')
export const naturalText = section('naturalText')
export const regexHelp = section('regexHelp')
export const filterText = section('filterText')
export const formatsText = section('formatsText')
export const failureText: Record<string, string> = section('failureText')
export const searchText = section('searchText')
export const folderText = section('folderText')
export const previewText = section('previewText')
export const mcpText = section('mcpText')
export const aboutText = section('aboutText')
export const settingsText = section('settingsText')
export const guideText = section('guideText')
export const healthText = section('healthText')
export const privacyText = section('privacyText')
export const vectorText = section('vectorText')
export const modelText = section('modelText')
export const backupText = section('backupText')
export const duplicatesText = section('duplicatesText')
export const toolsText = section('toolsText')
export const diagnosticText = section('diagnosticText')
export const keyboardText = section('keyboardText')
