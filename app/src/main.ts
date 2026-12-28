// SPDX-License-Identifier: AGPL-3.0-only
import { createPinia } from 'pinia'
import { createApp, watch, watchEffect } from 'vue'
import { fadeTheme, installMotion, windowShown } from './motion'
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
  // 读取设置期间也可能从托盘唤醒。先接收通知，静默启动时保留已收到的显示状态。
  window.addEventListener('rabsou-show', () => { windowShown.value = true }, { once: true })
  let silentStart = false
  readSystemLanguage()
  window.addEventListener('languagechange', readSystemLanguage)
  let warning = ''
  let hideDeepPrompt = false
  let initialGuide: GuideState | undefined
  if (window.__TAURI__) {
    try {
      const settings = await backend.settings()
      silentStart = settings.silentStart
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
  if (!silentStart) windowShown.value = true
  installMotion()
  applyAppearance(document.documentElement, appearance.value)
  watch([() => appearance.value.colorMode, () => appearance.value.themeColor], () => {
    fadeTheme(() => applyAppearance(document.documentElement, appearance.value))
  })
  watchEffect(() => {
    document.documentElement.lang = locale.value
    document.title = displayName.value
  })
  createApp(App, { warning, hideDeepPrompt, initialGuide }).use(createPinia()).mount('#app')
}
void start()
