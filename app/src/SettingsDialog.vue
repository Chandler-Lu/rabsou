<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import ShortcutsDialog from './ShortcutsDialog.vue'
import { interfaceText as ui } from './messages'
import Icon from './Icon.vue'
import { feedback } from './locales/feedback'
import FormatDialog from './FormatDialog.vue'
import HealthDialog from './HealthDialog.vue'
import AboutSection from './AboutSection.vue'
import BackupDialog from './BackupDialog.vue'
import ModelDialog from './ModelDialog.vue'
import { computed, nextTick, onUnmounted, ref, watchEffect } from 'vue'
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

const shortcuts = ref<InstanceType<typeof ShortcutsDialog>>()
const groups = [
  ['general', 'filter'], ['appearance', 'system'], ['search', 'search'], ['models', 'plug'], ['tools', 'pulse'],
] as const
type Group = typeof groups[number][0]
const group = ref<Group>('general')
const health = ref<InstanceType<typeof HealthDialog>>()
const formatDialog = ref<InstanceType<typeof FormatDialog>>()
const synonyms = ref<InstanceType<typeof SynonymDialog>>()
defineProps<{ projects: Project[], activeId: number | null }>()
const emit = defineEmits<{ guide: [], warning: [message: string], privacy: [tab: 'chat'], dictionary: [], imported: [], saved: [] }>()
const dialog = ref<InstanceType<typeof Sheet>>()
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
// 分组只决定显示和改动标记，保存仍提交完整草稿。
const snapshot = computed(() => {
  const d = draft.value
  return {
    general: JSON.stringify([d.language, d.background, autoStart.value, d.silentStart, d.hideDock, d.trayStyle, d.shortcut]),
    appearance: JSON.stringify([d.themeColor, d.colorMode]),
    search: JSON.stringify([d.search, d.answers]),
    models: String(d.systemProxy),
    tools: String(d.autoUpdateChecks),
  }
})
const initial = ref(snapshot.value)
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
  initial.value = snapshot.value
  return value.warning
}

async function show(start: Group = 'general') {
  group.value = start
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

async function showUpdate() {
  group.value = 'tools'
  await nextTick()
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

async function openPage(section: Group, open: () => void) {
  if (!shown.value) await show(section)
  if (shown.value) {
    group.value = section
    await nextTick()
    open()
  }
}
defineExpose({
  show, health: () => openPage('tools', () => health.value?.show()),
  formats: () => openPage('search', () => formatDialog.value?.show()),
  models: () => openPage('models', () => models.value?.show()),
  needModel: () => models.value?.need(),
})
</script>

<template>
  <Sheet size="settings" class="settings" ref="dialog" label="settings-heading" @close="shown = false"
    @cancel="saving && $event.preventDefault()">
    <template #title>{{ t.title }}</template>
    <template #tools>
      <button v-if="updates.available.value" type="button" class="link update-available" @click="showUpdate">
        {{ aboutText.available(updates.available.value) }} ↓
      </button>
    </template>
    <div class="settings-layout" @click.capture="focusAction">
      <div class="settings-groups" role="group" :aria-label="t.title">
        <button v-for="[key, icon] in groups" :key="key" :data-group="key" :aria-pressed="group === key" @click="group = key">
          <Icon :name="icon" />{{ ui[key] }}
          <span v-if="initial[key] !== snapshot[key]" class="dirty" :aria-label="ui.unsaved" :title="ui.unsaved">●</span>
        </button>
      </div>
      <div v-show="group === 'general'" class="scroll" :aria-label="ui.general" role="group">
        <div class="stack">
          <label class="line language">{{ t.language }}
            <select id="language" autofocus v-model="draft.language" :disabled="saving">
              <option value="system">{{ t.system }} · {{ languageNames[systemLocale] }}</option>
              <option v-for="(name, code) in languageNames" :key="code" :value="code" :lang="code">{{ name }}</option>
            </select>
          </label>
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
                <Icon name="rabbit" />{{ t.monochrome }}
              </label>
            </div>
          </div>
        </div>
        <div class="stack divider">
          <label for="hotkey">{{ t.shortcut }}</label>
          <div class="line capture">
            <input id="hotkey" readonly :placeholder="t.prompt" :value="display(draft.shortcut)" @keydown="record" />
            <button :disabled="!draft.shortcut" @click="draft.shortcut = ''; message = ''">{{ t.clear }}</button>
          </div>
        </div>
        <div class="line divider transfer">
          <span>{{ t.backup }}</span>
          <div>
            <button class="link import" @click="backup?.show(false)">{{ t.import }}</button>
            <button class="link export" @click="backup?.show(true)">{{ t.export }}</button>
          </div>
        </div>
      </div>
      <div v-show="group === 'appearance'" class="scroll" :aria-label="ui.appearance" role="group">
          <AppearancePicker v-model:theme-color="draft.themeColor" v-model:color-mode="draft.colorMode" :disabled="saving" />
      </div>
      <div v-show="group === 'search'" class="scroll" :aria-label="ui.search" role="group">
        <div class="stack search-settings">
          <strong>{{ t.searchSettings }}</strong>
          <label class="line switch">{{ t.history }}<input type="checkbox" v-model="draft.search.history" /></label>
          <label class="line switch verify">{{ answerText.verify }}<input type="checkbox" v-model="draft.answers.verify" /></label>
          <label class="line">{{ t.distance }}
            <input type="number" min="1" max="100" v-model.number="draft.search.nearDefault" />
          </label>
        </div>
        <div class="links divider">
          <button class="open-synonyms" @click="synonyms?.show()">{{ toolsText.edit }}</button>
          <button type="button" class="open-formats" @click="formatDialog?.show()">
            <Icon name="document" />
            {{ formatsText.title }}<span aria-hidden="true">›</span>
          </button>
        </div>
      </div>
      <div v-show="group === 'models'" class="scroll" :aria-label="ui.models" role="group">
        <div class="links">
          <button type="button" class="open-api" @click="emit('privacy', 'chat')">
            <Icon name="chat" />
            {{ privacyText.title }}<span aria-hidden="true">›</span>
          </button>
          <button type="button" class="open-models" @click="models?.show()">
            <Icon name="ocr" />
            {{ modelText.title }}<span aria-hidden="true">›</span>
          </button>
          <button type="button" class="open-mcp" :disabled="saving" @click="mcpOpen = true">
            <Icon name="plug" />
            {{ m.title }}<span aria-hidden="true">›</span>
          </button>
        </div>
        <div class="stack divider network-settings">
          <label class="line switch proxy">{{ t.proxy }}<input type="checkbox" v-model="draft.systemProxy" /></label>
        </div>
      </div>
      <div v-show="group === 'tools'" class="scroll" :aria-label="ui.tools" role="group">
        <section class="stack utilities" aria-labelledby="utilities-heading">
          <h3 id="utilities-heading">{{ t.utilities }}</h3>
          <div class="utility-buttons">
            <button type="button" class="open-health" :disabled="saving" @click="health?.show()">
              <Icon name="pulse" />
              {{ healthText.title }}
            </button>
            <button type="button" class="show-shortcuts" :disabled="saving" @click="shortcuts?.show()">
              <Icon name="keyboard" />
              {{ keyboardText.title }}
            </button>
            <button type="button" class="restart-guide" :disabled="saving" @click="dialog?.close(); emit('guide')">
              <Icon name="history" />
              {{ guideText.restart }}
            </button>
          </div>
        </section>
          <label class="line switch auto-update">{{ t.automatic }}
            <input v-model="draft.autoUpdateChecks" type="checkbox" :disabled="draft.disableUpdateChecks || saving" />
          </label>
        <AboutSection v-if="shown" :disabled="draft.disableUpdateChecks" />
      </div>
    </div>
    <p v-if="success" role="status">{{ success() }}</p>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div class="actions">
      <button :disabled="saving" @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="saving" @click="save">{{ f.save }}</button>
    </div>
    <HealthDialog ref="health" />
    <FormatDialog ref="formatDialog" />
    <SynonymDialog ref="synonyms" @changed="emit('dictionary')" />
    <McpDialog v-if="mcpOpen" :projects="projects" :active-id="activeId" @close="mcpOpen = false" />
    <ModelDialog ref="models" />
    <BackupDialog ref="backup" @completed="completed" @failed="message = $event; success = null" />
    <ShortcutsDialog v-if="shown" ref="shortcuts" embedded />
  </Sheet>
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
:is(.links, .utility-buttons) button { display: flex; gap: 8px; align-items: center; min-height: var(--control); padding: 7px 10px; background: var(--mist); font-size: var(--text-base); }
:is(.links, .utility-buttons) svg { width: 18px; flex-shrink: 0; color: var(--green); }
.utilities h3 { margin: 0; font-size: var(--text-base); }
.utility-buttons { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--row-gap); }
.utility-buttons button { justify-content: center; text-wrap: balance; }
.utility-buttons:is(:lang(en), :lang(ja)) button { flex-direction: column; gap: 4px; }
@media (max-width: 465px) {
  .utility-buttons { grid-template-columns: 1fr; }
  .utilities .utility-buttons button { flex-direction: row; gap: 8px; justify-content: flex-start; }
}
.links span { margin-left: auto; color: var(--muted); font-size: var(--text-2xl); line-height: 1; }
@media (max-width: 475px) { .links { grid-template-columns: 1fr; } }
@media (max-width: 360px) { .tray-style { flex-wrap: wrap; } }
.settings-layout { display: grid; grid-template-columns: 158px minmax(0, 1fr); grid-template-rows: minmax(0, 1fr); min-height: 0; flex: 1; }
.settings-groups { padding: var(--space-3); overflow: auto; background: var(--mist); border-right: 1px solid var(--line); }
.settings-groups button { width: 100%; display: flex; align-items: center; padding: var(--space-2); gap: var(--space-2); text-align: left; }
.settings-groups button[aria-pressed=true] { background: var(--active); color: var(--green); font-weight: 650; }
.settings-groups svg { width: 16px; }
.dirty { margin-left: auto; font-size: var(--text-xs); color: var(--green); }
.settings .utilities { flex: none; }
@media (max-width: 559px) {
  .settings-layout { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr); }
  .settings-groups { display: flex; padding: var(--space-1) var(--space-3); border-right: 0; }
  .settings-groups button { width: auto; flex: none; white-space: nowrap; }
  .settings-groups svg { display: none; }
}
</style>
