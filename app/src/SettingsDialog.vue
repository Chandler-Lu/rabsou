<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import ModelDialog from './ModelDialog.vue'
import icon from '../src-tauri/icons/icon.svg'
import { onMounted, ref } from 'vue'
import { backend, type Settings } from './backend'
import { folderText as f, settingsText as t, privacyText, modelText } from './messages'

const emit = defineEmits<{ warning: [message: string], privacy: [] }>()
const dialog = ref<HTMLDialogElement>()
const models = ref<InstanceType<typeof ModelDialog>>()
const saving = ref(false)
const message = ref('')
const draft = ref<Settings>({ background: false, shortcut: '', trayStyle: 'color', hideDock: false })
const mac = navigator.platform.includes('Mac')
const display = (s: string) => mac ? s.replace('Meta', '⌘').replace('Alt', '⌥').replace('Ctrl', '⌃').replace('Shift', '⇧') : s.replace('Meta', 'Win')

async function load() {
  const value = await backend.settings()
  draft.value = {
    background: value.background, shortcut: value.shortcut,
    trayStyle: value.trayStyle ?? 'color', hideDock: value.hideDock ?? false,
  }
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

defineExpose({ show, models: () => models.value?.show(), needModel: () => models.value?.need() })
</script>

<template>
  <dialog class="settings" ref="dialog" aria-labelledby="settings-heading">
    <div class="heading"><h2 id="settings-heading">{{ t.title }}</h2>
      <button type="button" class="open-models" @click="models?.show()">{{ modelText.title }} ›</button>
      <button type="button" @click="emit('privacy')">{{ privacyText.title }} ›</button>
    </div>
    <label class="switch">{{ t.background }}<input type="checkbox" v-model="draft.background" /></label>
    <label v-if="mac" class="switch dock">{{ t.hideDock }}<input type="checkbox" v-model="draft.hideDock" /></label>
    <div class="tray-style" role="group" :aria-label="mac ? t.menuIcon : t.trayIcon">
      <strong>{{ mac ? t.menuIcon : t.trayIcon }}</strong>
      <div class="choice">
        <label>
          <input type="radio" name="tray-style" value="color" v-model="draft.trayStyle" />
          <img :src="icon" width="19" height="19" alt="" />{{ t.color }}
        </label>
        <label>
          <input type="radio" name="tray-style" value="monochrome" v-model="draft.trayStyle" />
          <svg viewBox="0 0 128 128" aria-hidden="true">
            <path d="M44 50C14 16 38 5 52 45M60 44C60 5 89 9 68 48M75 89l20 19"/>
            <circle cx="56" cy="70" r="26"/><circle cx="66" cy="65" r="1"/>
          </svg>{{ t.monochrome }}
        </label>
      </div>
    </div>
    <p>{{ mac ? t.menu : t.tray }}</p>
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
  <ModelDialog ref="models" />
</template>

<style scoped>
.settings { width: min(440px, 92%); color: var(--ink); }
.heading { display: flex; align-items: center; justify-content: space-between; }
.open-models { margin-left: auto; margin-right: 16px; }
.heading button { color: var(--green); font-size: 13px; }
.settings label, .tray-style, .choice { display: flex; align-items: center; gap: 6px; }
.switch, .tray-style { margin-top: 14px; justify-content: space-between; }
.switch input { appearance: none; width: 33px; height: 19px; border-radius: 12px; background: var(--edge); padding: 3px; }
.switch input::after { content: ""; display: block; border-radius: 50%; background: white; width: 13px; height: 13px; box-shadow: 0 1px 2px #0002; }
.switch input:checked { background: var(--accent); }
.switch input:checked::after { transform: translateX(14px); }
.tray-style strong { font-weight: 400; }
.choice { padding: 3px; background: var(--mist); border-radius: 8px; gap: 2px; }
.choice label { position: relative; padding: 4px 11px; border-radius: 6px; font-size: 13px; }
.choice input { position: absolute; opacity: 0; width: 1px; height: 1px; }
.choice label:has(:checked) { background: var(--paper); box-shadow: 0 1px 4px #102f3224; color: var(--green); font-weight: 600; }
.choice label:has(:focus-visible) { outline: 2px solid var(--green); }
.choice svg { stroke-width: 9; width: 20px; color: var(--ink); }
.settings label[for=hotkey] { margin-top: 16px; border-top: 1px solid var(--line); padding-top: 15px; }
.settings p { font-size: 12px; }
.settings [role=alert] { color: var(--warning); }
.capture, .actions { display: flex; gap: 18px; }
.capture { margin-top: 8px; color: var(--green); }
.capture input { flex: 1; min-width: 0; padding: 7px 10px; border: 1px solid var(--edge); border-radius: 7px; }
.capture input:focus-visible { outline: 2px solid var(--green); }
.capture button:disabled { opacity: .5; }
.actions { margin-top: 23px; justify-content: flex-end; }
@media (max-height: 500px) {
  .settings { padding: 15px 20px; }
  .settings h2, .switch, .tray-style, .actions, .settings label[for=hotkey] { margin-block: 9px; }
  .settings h2 { margin-top: 0; }
  .settings label[for=hotkey] { padding-top: 10px; }
  .actions { margin-bottom: 0; }
  .capture { margin-top: 0; }
  .actions .primary { padding-block: 6px; }
}
</style>
