// SPDX-License-Identifier: AGPL-3.0-only
import { createPinia } from 'pinia'
import { createApp } from 'vue'
import App from './App.vue'
import { appName } from './messages'

// 文本输入框在鼠标点击时也可能匹配 :focus-visible。设置页只给键盘导航显示焦点环。
window.addEventListener('pointerdown', () => document.documentElement.removeAttribute('data-keyboard'), true)
window.addEventListener('keydown', event => {
  if (event.key === 'Tab' || event.key.startsWith('Arrow')) document.documentElement.setAttribute('data-keyboard', '')
}, true)

document.title = appName
createApp(App).use(createPinia()).mount('#app')
