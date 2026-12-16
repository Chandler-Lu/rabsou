// SPDX-License-Identifier: AGPL-3.0-only
import { createPinia } from 'pinia'
import { createApp } from 'vue'
import App from './App.vue'
import { appName } from './messages'

document.title = appName
createApp(App).use(createPinia()).mount('#app')
