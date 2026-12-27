// SPDX-License-Identifier: AGPL-3.0-only
import { ref } from 'vue'
import { version } from '../package.json'
import { backend, type ReleaseCheck, type Settings } from './backend'

const day = 24 * 60 * 60 * 1000
const key = 'rabsou.update'
type Preferences = Partial<Pick<Settings, 'autoUpdateChecks' | 'disableUpdateChecks'>>

export function automaticEnabled(settings: Preferences) {
  return !settings.disableUpdateChecks && (settings.autoUpdateChecks ?? true)
}

export function createUpdates() {
  const available = ref('')
  const checking = ref(false)
  let enabled = false
  let attempted = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let pending: Promise<ReleaseCheck> | undefined

  function remember() {
    try {
      localStorage.setItem(key, JSON.stringify({ version, attempted, tag: available.value }))
    } catch { /* 存储不可用时，只在本次运行中计时。 */ }
  }

  function check() {
    if (enabled) {
      // 请求发出时就计时，断网后重启也遵守检查间隔。
      attempted = Date.now()
      remember()
      schedule()
    }
    if (pending) return pending
    checking.value = true
    pending = backend.checkUpdate().then(result => {
      if (enabled) {
        available.value = result.status === 'available' ? result.tag : ''
        remember()
      }
      return result
    }).finally(() => {
      checking.value = false
      pending = undefined
    })
    return pending
  }

  function schedule() {
    clearTimeout(timer)
    const elapsed = Date.now() - attempted
    const delay = elapsed >= 0 && elapsed < day && attempted ? day - elapsed : 3000
    timer = setTimeout(() => {
      // 后台失败保持安静，手动检查时才显示错误。
      void check().catch(() => {})
    }, delay)
  }

  function configure(settings: Preferences) {
    const active = automaticEnabled(settings)
    if (active === enabled) return
    enabled = active
    if (!enabled) {
      clearTimeout(timer)
      available.value = ''
      return
    }
    try {
      const saved = JSON.parse(localStorage.getItem(key) ?? 'null')
      if (saved?.version === version && Number.isSafeInteger(saved.attempted)) {
        attempted = saved.attempted
        if (typeof saved.tag === 'string') available.value = saved.tag
      }
    } catch { /* 没有可用记录时按首次启用处理。 */ }
    schedule()
  }

  return { available, checking, configure, check }
}

export const updates = createUpdates()
