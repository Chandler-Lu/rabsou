<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { backend, type Settings } from './backend'
import { folderText as f, settingsText as t } from './messages'

const emit = defineEmits<{ warning: [message: string] }>()
const dialog = ref<HTMLDialogElement>()
const saving = ref(false)
const message = ref('')
const draft = ref<Settings>({ background: false, shortcut: '' })
const mac = navigator.platform.includes('Mac')
const display = (s: string) => mac ? s.replace('Meta', '⌘').replace('Alt', '⌥').replace('Ctrl', '⌃').replace('Shift', '⇧') : s.replace('Meta', 'Win')

async function load() {
  const value = await backend.settings()
  draft.value = { background: value.background, shortcut: value.shortcut }
  return value.warning
}

onMounted(async () => {
  if (!window.__TAURI__) return
  try {
    const warning = await load()
    if (warning) emit('warning', warning)
  } catch { emit('warning', t.readFailed) }
})

async function show() {
  try {
    message.value = await load() ?? ''
    dialog.value?.showModal()
  } catch { emit('warning', t.readFailed) }
}

function record(event: KeyboardEvent) {
  if (event.key === 'Tab' || event.key === 'Escape') return
  event.preventDefault()
  if (event.repeat || ['Control', 'Alt', 'Meta', 'Shift'].includes(event.key)) return
  message.value = ''
  if (event.key === 'Backspace' || event.key === 'Delete') {
    draft.value.shortcut = ''
    return
  }
  if ((!event.metaKey && !event.altKey && !event.ctrlKey) || !/^(Key[A-Z]|Digit\d|Space)$/.test(event.code)) {
    message.value = t.invalid
    return
  }
  const key = event.code.replace(/^(Key|Digit)/, '')
  draft.value.shortcut = [event.ctrlKey && 'Ctrl', event.altKey && 'Alt', event.shiftKey && 'Shift',
    event.metaKey && 'Meta', key].filter(Boolean).join('+')
}

async function save() {
  saving.value = true
  try {
    await backend.saveSettings({ ...draft.value })
    emit('warning', '')
    dialog.value?.close()
  } catch (e) {
    message.value = typeof e === 'string' ? e : t.saveFailed
  } finally { saving.value = false }
}

defineExpose({ show })
</script>

<template>
  <dialog class="settings" ref="dialog" aria-labelledby="settings-heading">
    <h2 id="settings-heading">{{ t.title }}</h2>
    <label class="background"><input type="checkbox" v-model="draft.background" />{{ t.background }}</label>
    <p>{{ t.tray }}</p>
    <label for="hotkey">{{ t.shortcut }}</label>
    <div class="capture">
      <input id="hotkey" readonly :placeholder="t.prompt" :value="display(draft.shortcut)" @keydown="record" />
      <button :disabled="!draft.shortcut" @click="draft.shortcut = ''; message = ''">{{ t.clear }}</button>
    </div>
    <p>{{ t.hint }}</p>
    <p v-if="message" role="alert">{{ message }}</p>
    <div class="actions">
      <button @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="saving" @click="save">{{ f.save }}</button>
    </div>
  </dialog>
</template>

<style scoped>
.settings label { display: flex; gap: 9px; margin-top: 18px; align-items: center; font-weight: 600; }
.settings p { font-size: 13px; }
.settings [role=alert] { color: var(--warning); }
.capture, .actions { display: flex; gap: 18px; }
.capture { margin-top: 8px; color: var(--green); }
.capture input { flex: 1; min-width: 0; padding: 7px 10px; border: 1px solid var(--edge); border-radius: 7px; }
.capture input:focus-visible { outline: 2px solid var(--green); }
.capture button:disabled { opacity: .5; }
.actions { margin-top: 23px; justify-content: flex-end; }
</style>
