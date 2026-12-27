// SPDX-License-Identifier: AGPL-3.0-only
import { createPinia } from 'pinia'
import { createApp, watch, watchEffect } from 'vue'
import App from './App.vue'
import { updates } from './updates'
import { appearance, applyAppearance, readAppearance, savedAppearance } from './appearance'
import { backend, searchPreferences, type GuideState } from './backend'
import { displayName, locale, preference, resolveLanguage, settingsText, systemLocale } from './messages'

// 文本输入框在鼠标点击时也可能匹配 :focus-visible。设置页只给键盘导航显示焦点环。
window.addEventListener('pointerdown', () => document.documentElement.removeAttribute('data-keyboard'), true)
window.addEventListener('keydown', event => {
  if (event.key === 'Tab' || event.key.startsWith('Arrow')) document.documentElement.setAttribute('data-keyboard', '')
}, true)

function readSystemLanguage() {
  systemLocale.value = resolveLanguage(navigator.languages?.length ? navigator.languages : [navigator.language])
  if (window.__TAURI__) void backend.systemLanguage(systemLocale.value).catch(() => {})
}

async function start() {
  readSystemLanguage()
  window.addEventListener('languagechange', readSystemLanguage)
  let warning = ''
  let hideDeepPrompt = false
  let initialGuide: GuideState | undefined
  if (window.__TAURI__) {
    try {
      const settings = await backend.settings()
      initialGuide = settings.guide
      updates.configure(settings)
      Object.assign(searchPreferences, settings.search)
      preference.value = settings.language ?? 'system'
      savedAppearance.value = readAppearance(settings)
      hideDeepPrompt = settings.hideDeepPrompt ?? false
      warning = settings.warning ?? ''
    } catch { warning = settingsText.readFailed }
  }
  watch(() => appearance.value.colorMode, mode => {
    if (window.__TAURI__) void backend.previewColorMode(mode).catch(() => {})
  })
  watchEffect(() => {
    applyAppearance(document.documentElement, appearance.value)
    document.documentElement.lang = locale.value
    document.title = displayName.value
  })
  createApp(App, { warning, hideDeepPrompt, initialGuide }).use(createPinia()).mount('#app')
}
void start()
