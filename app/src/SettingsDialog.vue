<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import FormatDialog from './FormatDialog.vue'
import HealthDialog from './HealthDialog.vue'
import AboutSection from './AboutSection.vue'
import BackupDialog from './BackupDialog.vue'
import ModelDialog from './ModelDialog.vue'
import { onUnmounted, ref, watchEffect } from 'vue'
import { previewAppearance, readAppearance, savedAppearance, themeIcon } from './appearance'
import AppearancePicker from './AppearancePicker.vue'
import McpDialog from './McpDialog.vue'
import { backend, searchPreferences, type LoginStatus, type Project, type Settings } from './backend'
import SynonymDialog from './SynonymDialog.vue'
import { automaticEnabled, updates } from './updates'
import {
  languageNames, preference, systemLocale, folderText as f, settingsText as t, answerText, mcpText as m,
  privacyText, modelText, aboutText, formatsText, guideText, healthText, keyboardText, toolsText,
} from './messages'

const health = ref<InstanceType<typeof HealthDialog>>()
const formatDialog = ref<InstanceType<typeof FormatDialog>>()
const synonyms = ref<InstanceType<typeof SynonymDialog>>()
defineProps<{ projects: Project[], activeId: number | null }>()
const emit = defineEmits<{ guide: [], shortcuts: [], warning: [message: string], privacy: [tab: 'chat'], dictionary: [], imported: [], saved: [] }>()
const dialog = ref<HTMLDialogElement>()
const models = ref<InstanceType<typeof ModelDialog>>()
const saving = ref(false)
const shown = ref(false)
const backup = ref<InstanceType<typeof BackupDialog>>()
const success = ref<(() => string) | null>(null)

async function completed(text: () => string, imported: boolean) {
  success.value = text
  message.value = ''
  if (imported) {
    emit('imported')
    emit('warning', '')
    try {
      message.value = await load() ?? ''
      updates.configure(draft.value)
    } catch { message.value = t.readFailed }
  }
}
const message = ref('')
const mcpOpen = ref(false)
const login = ref<LoginStatus>()
const autoStart = ref(false)
const draft = ref<Settings>({ ...savedAppearance.value, answers: { verify: true }, search: { ...searchPreferences }, language: 'system', background: false, silentStart: false, shortcut: '', trayStyle: 'color', hideDock: false, systemProxy: false, disableUpdateChecks: false, autoUpdateChecks: true })
watchEffect(() => {
  previewAppearance.value = shown.value ? readAppearance(draft.value) : undefined
})
onUnmounted(() => { previewAppearance.value = undefined })
const mac = navigator.platform.includes('Mac')
const display = (s: string) => mac ? s.replace('Meta', '⌘').replace('Alt', '⌥').replace('Ctrl', '⌃').replace('Shift', '⇧') : s.replace('Meta', 'Win')

async function load() {
  const [value, status] = await Promise.all([backend.settings(), backend.loginStatus().catch(() => undefined)])
  login.value = status
  autoStart.value = status === 'enabled' || status === 'approval'
  preference.value = value.language ?? 'system'
  savedAppearance.value = readAppearance(value)
  Object.assign(searchPreferences, value.search)
  draft.value = {
    ...savedAppearance.value,
    answers: { verify: value.answers?.verify ?? true },
    search: { ...searchPreferences },
    language: preference.value, background: value.background, shortcut: value.shortcut,
    silentStart: value.silentStart ?? false,
    trayStyle: value.trayStyle ?? 'color', hideDock: value.hideDock ?? false,
    systemProxy: value.systemProxy ?? false,
    disableUpdateChecks: value.disableUpdateChecks ?? false,
    autoUpdateChecks: automaticEnabled(value),
  }
  return value.warning
}

async function show() {
  success.value = null
  try {
    message.value = await load() ?? ''
    shown.value = true
    dialog.value?.showModal()
  } catch { emit('warning', t.readFailed) }
}

// macOS WebKit 点击按钮时焦点可能落在外层对话框。打开子窗口前让浏览器记住入口。
function focusAction(event: MouseEvent) {
  if (event.target instanceof Element) {
    event.target.closest('button')?.focus({ preventScroll: true })
  }
}

function showUpdate() {
  dialog.value?.querySelector<HTMLElement>('.check-update')?.focus()
  dialog.value?.querySelector('.about')?.scrollIntoView({ block: 'nearest' })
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

async function clearHistory() {
  if (!window.confirm(t.clearConfirm)) return
  try { await backend.historyClear() }
  catch (error) { message.value = String(error) }
}

async function save() {
  saving.value = true
  try {
    const changed = login.value !== undefined && autoStart.value !== (login.value !== 'disabled')
    const saved = await backend.saveSettings(changed ? { ...draft.value, autoStart: autoStart.value } : draft.value)
    const stopped = searchPreferences.history && !draft.value.search.history
    Object.assign(searchPreferences, saved.search ?? draft.value.search)
    preference.value = saved.language
    savedAppearance.value = readAppearance(saved)
    updates.configure(saved)
    if (stopped) await clearHistory()
    emit('saved')
    emit('warning', saved.warning ?? '')
    dialog.value?.close()
  } catch (e) {
    message.value = typeof e === 'string' ? e : t.saveFailed
  } finally { saving.value = false }
}

defineExpose({ show, health: () => health.value?.show(), formats: () => formatDialog.value?.show(), models: () => models.value?.show(), needModel: () => models.value?.need() })
</script>

<template>
  <HealthDialog ref="health" />
  <FormatDialog ref="formatDialog" />
  <SynonymDialog ref="synonyms" @changed="emit('dictionary')" />
  <dialog class="settings sheet" ref="dialog" aria-labelledby="settings-heading" @close="shown = false"
    @cancel="saving && $event.preventDefault()">
    <div class="heading">
      <h2 id="settings-heading">{{ t.title }}</h2>
      <button v-if="updates.available.value" type="button" class="link update-available" @click="showUpdate">
        {{ aboutText.available(updates.available.value) }} ↓
      </button>
    </div>
    <div class="scroll" @click.capture="focusAction">
      <div class="stack">
        <label class="line language">{{ t.language }}
          <select id="language" autofocus v-model="draft.language" :disabled="saving">
            <option value="system">{{ t.system }} · {{ languageNames[systemLocale] }}</option>
            <option v-for="(name, code) in languageNames" :key="code" :value="code" :lang="code">{{ name }}</option>
          </select>
        </label>
        <AppearancePicker v-model:theme-color="draft.themeColor" v-model:color-mode="draft.colorMode" :disabled="saving" />
      </div>
      <div class="stack divider">
        <label class="line switch background">{{ t.background }}<input type="checkbox" v-model="draft.background" /></label>
        <label class="line switch auto-start">{{ t.autoStart }}
          <input type="checkbox" v-model="autoStart" :disabled="saving || !login" />
        </label>
        <p v-if="!login" class="caution">{{ t.loginUnavailable }}</p>
        <p v-else-if="login === 'approval' && autoStart" class="caution">{{ t.loginApproval }}</p>
        <label class="line switch silent-start">{{ t.silentStart }}
          <input type="checkbox" v-model="draft.silentStart" :disabled="saving" />
        </label>
        <label v-if="mac" class="line switch dock">{{ t.hideDock }}<input type="checkbox" v-model="draft.hideDock" /></label>
        <div class="line tray-style" role="group" :aria-label="mac ? t.menuIcon : t.trayIcon">
          <strong>{{ mac ? t.menuIcon : t.trayIcon }}</strong>
          <div class="choice segmented">
            <label>
              <input type="radio" name="tray-style" value="color" v-model="draft.trayStyle" />
              <img :src="themeIcon(draft.themeColor)" width="19" height="19" alt="" />{{ t.color }}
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
        <!-- <p>{{ mac ? t.menu : t.tray }}</p> -->
      </div>
      <div class="stack divider search-settings">
        <strong>{{ t.searchSettings }}</strong>
        <label class="line switch">{{ t.history }}<input type="checkbox" v-model="draft.search.history" /></label>
        <label class="line switch verify">{{ answerText.verify }}<input type="checkbox" v-model="draft.answers.verify" /></label>
        <label class="line">{{ t.distance }}
          <input type="number" min="1" max="100" v-model.number="draft.search.nearDefault" />
        </label>
        <button class="open-synonyms" @click="synonyms?.show()">{{ toolsText.edit }}</button>
      </div>
      <div class="stack divider">
        <label for="hotkey">{{ t.shortcut }}</label>
        <div class="line capture">
          <input id="hotkey" readonly :placeholder="t.prompt" :value="display(draft.shortcut)" @keydown="record" />
          <button :disabled="!draft.shortcut" @click="draft.shortcut = ''; message = ''">{{ t.clear }}</button>
        </div>
        <!-- <p>{{ t.hint }}</p> -->
      </div>
      <div class="links divider">
        <button type="button" class="open-api" @click="emit('privacy', 'chat')">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-5 3v-3a2 2 0 0 1-1-2V6a2 2 0 0 1 2-2ZM8 9h8m-8 4h5"/></svg>
          {{ privacyText.title }}<span aria-hidden="true">›</span>
        </button>
        <button type="button" class="open-models" @click="models?.show()">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 8V4h4m10 0h4v4M3 16v4h4m10 0h4v-4M8 9V8h8v1m-4 0v7m-2 0h4"/></svg>
          {{ modelText.title }}<span aria-hidden="true">›</span>
        </button>
        <button type="button" class="open-formats" @click="formatDialog?.show()">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 3h9l5 5v13H5ZM14 3v6h5M9 13h6m-6 4h4"/></svg>
          {{ formatsText.title }}<span aria-hidden="true">›</span>
        </button>
        <button type="button" class="open-mcp" :disabled="saving" @click="mcpOpen = true">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 3v5m6-5v5M5 8h14m-12 0v4a5 5 0 0 0 10 0V8m-5 9v4"/></svg>
          {{ m.title }}<span aria-hidden="true">›</span>
        </button>
      </div>
      <section class="stack divider utilities" aria-labelledby="utilities-heading">
        <h3 id="utilities-heading">{{ t.utilities }}</h3>
        <div class="utility-buttons">
          <button type="button" class="open-health" :disabled="saving" @click="health?.show()">
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 5h16v14H4zM2 12h5l2-4 4 8 2-4h7"/></svg>
            {{ healthText.title }}
          </button>
          <button type="button" class="show-shortcuts" :disabled="saving" @click="emit('shortcuts')">
            <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="2" y="5" width="20" height="14" rx="2"/><path d="M6 9h.1m3.9 0h.1m3.9 0h.1m3.9 0h.1M6 12h.1m3.9 0h.1m3.9 0h.1m3.9 0h.1M8 15h8"/></svg>
            {{ keyboardText.title }}
          </button>
          <button type="button" class="restart-guide" :disabled="saving" @click="dialog?.close(); emit('guide')">
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 4v6h6M3 10a9 9 0 1 1 2 8M11 8v5l3 2"/></svg>
            {{ guideText.restart }}
          </button>
        </div>
      </section>
      <div class="stack divider network-settings">
        <label class="line switch proxy">{{ t.proxy }}<input type="checkbox" v-model="draft.systemProxy" /></label>
        <label class="line switch auto-update">{{ t.automatic }}
          <input v-model="draft.autoUpdateChecks" type="checkbox" :disabled="draft.disableUpdateChecks || saving" />
        </label>
      </div>
      <div class="line divider transfer">
        <span>{{ t.backup }}</span>
        <div>
          <button class="link import" @click="backup?.show(false)">{{ t.import }}</button>
          <button class="link export" @click="backup?.show(true)">{{ t.export }}</button>
        </div>
      </div>
      <AboutSection v-if="shown" :disabled="draft.disableUpdateChecks" />
    </div>
    <p v-if="success" role="status">{{ success() }}</p>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div class="actions">
      <button :disabled="saving" @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="saving" @click="save">{{ f.save }}</button>
    </div>
  </dialog>
  <McpDialog v-if="mcpOpen" :projects="projects" :active-id="activeId" @close="mcpOpen = false" />
  <ModelDialog ref="models" />
  <BackupDialog ref="backup" @completed="completed" @failed="message = $event; success = null" />
</template>

<style scoped>
dialog.settings:focus { outline: none; }
.transfer { flex-wrap: wrap; }
.transfer div { display: flex; gap: 8px; }
.transfer button { padding: 4px 10px; background: var(--mist); }
.settings > [role=status] { padding: 8px var(--inset); background: var(--active); color: var(--green); }
.settings .stack > .line { min-height: var(--control); }
.language select { min-width: 47%; cursor: pointer; }
.tray-style strong { font-weight: 400; }
.choice label { white-space: nowrap; }
.choice svg { stroke-width: 9; width: 19px; color: var(--ink); }
.capture input { flex: 1; }
.capture button { color: var(--green); padding-inline: 10px; }
.links { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--row-gap); }
:is(.links, .utility-buttons) button { display: flex; gap: 8px; align-items: center; min-height: var(--control); padding: 7px 10px; background: var(--mist); font-size: 13px; }
:is(.links, .utility-buttons) svg { width: 18px; flex-shrink: 0; color: var(--green); }
.utilities h3 { margin: 0; font-size: 14px; }
.utility-buttons { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--row-gap); }
.utility-buttons button { justify-content: center; text-wrap: balance; }
.utility-buttons:is(:lang(en), :lang(ja)) button { flex-direction: column; gap: 4px; }
@media (max-width: 465px) {
  .utility-buttons { grid-template-columns: 1fr; }
  .utilities .utility-buttons button { flex-direction: row; gap: 8px; justify-content: flex-start; }
}
.links span { margin-left: auto; color: var(--muted); font-size: 20px; line-height: 1; }
@media (max-width: 475px) { .links { grid-template-columns: 1fr; } }
@media (max-width: 360px) { .tray-style { flex-wrap: wrap; } }
</style>
