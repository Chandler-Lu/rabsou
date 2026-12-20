<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import FormatDialog from './FormatDialog.vue'
import { formatsText } from './messages'
import AboutSection from './AboutSection.vue'
import BackupDialog from './BackupDialog.vue'
import ModelDialog from './ModelDialog.vue'
import icon from '../src-tauri/icons/icon.svg'
import { computed, ref, watch } from 'vue'
import { mcpConfig, mcpPatch } from './mcp'
import { backend, searchPreferences, type McpSettings, type Project, type Settings } from './backend'
import { languageNames, preference, systemLocale, folderText as f, settingsText as t, mcpText as m, privacyText, modelText } from './messages'

import SynonymDialog from './SynonymDialog.vue'
import { toolsText } from './messages'
const formatDialog = ref<InstanceType<typeof FormatDialog>>()
const synonyms = ref<InstanceType<typeof SynonymDialog>>()
const props = defineProps<{ projects: Project[], activeId: number | null }>()
const emit = defineEmits<{ warning: [message: string], privacy: [tab?: 'chat'], dictionary: [], imported: [] }>()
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
    try { message.value = await load() ?? ''; await loadMcp() } catch { message.value = t.readFailed }
  }
}
const message = ref('')
const checksDisabled = ref(false)
const draft = ref<Settings>({ search: { ...searchPreferences }, language: 'system', background: false, shortcut: '', trayStyle: 'color', hideDock: false, systemProxy: false, disableUpdateChecks: false })
const mac = navigator.platform.includes('Mac')
const mcp = ref<McpSettings>()
const mcpProjects = ref<number[]>([])
const enabled = ref(false)
const asJson = ref(false)
const copyMessage = ref('')
const windows = navigator.platform.startsWith('Win')
const selected = computed(() => props.projects.filter(p => mcpProjects.value.includes(p.id)).map(p => p.id))
const config = computed(() => mcp.value?.command && selected.value.length
  ? mcpConfig(mcp.value.command, asJson.value, windows) : '')
watch(config, () => { copyMessage.value = '' })

async function copyConfig() {
  const text = config.value
  try {
    await navigator.clipboard.writeText(text)
    if (config.value === text) copyMessage.value = m.copied
  } catch { copyMessage.value = m.copyFailed }
}

async function loadMcp() {
  mcp.value = await backend.mcpSettings().catch(() => undefined)
  const ids = mcp.value?.projectIds ?? []
  enabled.value = ids.length > 0
  mcpProjects.value = ids.length ? [...ids] : props.activeId === null ? [] : [props.activeId]
  asJson.value = false
  copyMessage.value = ''
}

const display = (s: string) => mac ? s.replace('Meta', '⌘').replace('Alt', '⌥').replace('Ctrl', '⌃').replace('Shift', '⇧') : s.replace('Meta', 'Win')

async function load() {
  const value = await backend.settings()
  checksDisabled.value = value.disableUpdateChecks ?? false
  preference.value = value.language ?? 'system'
  Object.assign(searchPreferences, value.search)
  draft.value = {
    search: { ...searchPreferences },
    language: preference.value, background: value.background, shortcut: value.shortcut,
    trayStyle: value.trayStyle ?? 'color', hideDock: value.hideDock ?? false,
    systemProxy: value.systemProxy ?? false,
    disableUpdateChecks: checksDisabled.value,
  }
  return value.warning
}

async function show() {
  success.value = null
  try {
    message.value = await load() ?? ''
    await loadMcp()
    shown.value = true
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

async function clearHistory() {
  if (!window.confirm(t.clearConfirm)) return
  try { await backend.historyClear() }
  catch (error) { message.value = String(error) }
}

async function save() {
  if (enabled.value && !selected.value.length) return
  saving.value = true
  try {
    const saved = await backend.saveSettings({ ...draft.value, ...mcpPatch(mcp.value, enabled.value ? selected.value : []) })
    const stopped = searchPreferences.history && !draft.value.search.history
    Object.assign(searchPreferences, saved.search ?? draft.value.search)
    preference.value = saved.language
    if (stopped) await clearHistory()
    emit('warning', '')
    dialog.value?.close()
  } catch (e) {
    message.value = typeof e === 'string' ? e : t.saveFailed
  } finally { saving.value = false }
}

defineExpose({ show, formats: () => formatDialog.value?.show(), models: () => models.value?.show(), needModel: () => models.value?.need() })
</script>

<template>
  <FormatDialog ref="formatDialog" />
  <SynonymDialog ref="synonyms" @changed="emit('dictionary')" />
  <dialog class="settings sheet" ref="dialog" aria-labelledby="settings-heading" @close="shown = false">
    <div class="heading"><h2 id="settings-heading">{{ t.title }}</h2></div>
    <div class="scroll">
      <div class="stack">
        <label class="line language">{{ t.language }}
          <select id="language" v-model="draft.language" :disabled="saving">
            <option value="system">{{ t.system }} · {{ languageNames[systemLocale] }}</option>
            <option v-for="(name, code) in languageNames" :key="code" :value="code" :lang="code">{{ name }}</option>
          </select>
        </label>
        <label class="line switch">{{ t.background }}<input type="checkbox" v-model="draft.background" /></label>
        <label v-if="mac" class="line switch dock">{{ t.hideDock }}<input type="checkbox" v-model="draft.hideDock" /></label>
        <div class="line tray-style" role="group" :aria-label="mac ? t.menuIcon : t.trayIcon">
          <strong>{{ mac ? t.menuIcon : t.trayIcon }}</strong>
          <div class="choice segmented">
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
        <!-- <p>{{ mac ? t.menu : t.tray }}</p> -->
      </div>
      <div class="stack divider">
        <strong>{{ t.searchSettings }}</strong>
        <label class="line switch">{{ t.history }}<input type="checkbox" v-model="draft.search.history" /></label>
        <div class="line"><button @click="clearHistory" :disabled="saving">{{ t.clearHistory }}</button></div>
        <label class="line">{{ t.distance }}
          <input type="number" min="1" max="100" v-model.number="draft.search.nearDefault" />
        </label>
        <button @click="synonyms?.show()">{{ toolsText.edit }}</button>
        <label class="line switch">{{ t.facets }}<input type="checkbox" v-model="draft.search.facets" /></label>
      </div>
      <div class="stack divider">
        <label for="hotkey">{{ t.shortcut }}</label>
        <div class="line capture">
          <input id="hotkey" readonly :placeholder="t.prompt" :value="display(draft.shortcut)" @keydown="record" />
          <button :disabled="!draft.shortcut" @click="draft.shortcut = ''; message = ''">{{ t.clear }}</button>
        </div>
        <!-- <p>{{ t.hint }}</p> -->
      </div>
      <div class="stack divider">
        <label class="line switch proxy">{{ t.proxy }}<input type="checkbox" v-model="draft.systemProxy" /></label>
        <label class="line switch updates">{{ t.allowUpdates }}
          <input type="checkbox" v-model="draft.disableUpdateChecks" :true-value="false" :false-value="true" />
        </label>
      </div>
      <div class="stack divider mcp">
        <label class="line switch">{{ m.enable }}
          <input type="checkbox" v-model="enabled" aria-describedby="mcp-hint"
            :disabled="saving || (!enabled && (!mcp?.command || !projects.length))" />
        </label>
        <p id="mcp-hint" v-if="!mcp" class="caution">{{ m.failed }}</p>
        <p id="mcp-hint" v-else-if="!mcp.command" class="caution">{{ m.missing }}</p>
        <p id="mcp-hint" v-else-if="!projects.length">{{ m.empty }}</p>
        <p id="mcp-hint" v-else-if="!enabled">{{ m.hint }}</p>
        <template v-else>
          <fieldset class="mcp-projects" :disabled="saving">
            <legend>{{ m.project }} · {{ m.selected(selected.length) }}</legend>
            <div>
              <label v-for="p in projects" :key="p.id">
                <input type="checkbox" v-model="mcpProjects" :value="p.id" />
                <span :title="p.name">{{ p.name }}</span>
              </label>
            </div>
          </fieldset>
          <p v-if="!selected.length" class="caution" role="alert">{{ m.pick }}</p>
          <p id="mcp-hint">{{ m.privacy }}</p>
          <details v-if="config">
            <summary>{{ m.connect }}</summary>
            <div class="stack">
              <div class="segmented">
                <label><input type="radio" name="mcp-config" v-model="asJson" :value="false" />{{ m.codex }}</label>
                <label><input type="radio" name="mcp-config" v-model="asJson" :value="true" />{{ m.json }}</label>
              </div>
              <p>{{ asJson ? m.config : windows ? m.powershell : m.terminal }}</p>
              <textarea readonly :aria-label="asJson ? m.json : m.codex" :rows="asJson ? 7 : 3"
                :value="config" spellcheck="false" @focus="($event.target as HTMLTextAreaElement).select()" />
              <div class="line">
                <p role="status">{{ copyMessage }}</p>
                <button class="link" type="button" @click="copyConfig">{{ m.copy }}</button>
              </div>
            </div>
          </details>
        </template>
      </div>
      <div class="links divider">
        <button type="button" class="open-formats" @click="formatDialog?.show()">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 3h9l5 5v13H5ZM14 3v6h5M9 13h6m-6 4h4"/></svg>
          {{ formatsText.title }}<span aria-hidden="true">›</span>
        </button>
        <button type="button" class="open-models" @click="models?.show()">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 8V4h4m10 0h4v4M3 16v4h4m10 0h4v-4M8 9V8h8v1m-4 0v7m-2 0h4"/></svg>
          {{ modelText.title }}<span aria-hidden="true">›</span>
        </button>
        <button type="button" class="open-api" @click="emit('privacy', 'chat')">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-5 3v-3a2 2 0 0 1-1-2V6a2 2 0 0 1 2-2ZM8 9h8m-8 4h5"/></svg>
          {{ privacyText.modelApi }}<span aria-hidden="true">›</span>
        </button>
        <button type="button" class="open-privacy" @click="emit('privacy')">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3 4 6v6q0 5 8 9 8-4 8-9V6zM9 12l2 2 4-5"/></svg>
          {{ privacyText.title }}<span aria-hidden="true">›</span>
        </button>
      </div>
      <div class="line divider transfer">
        <span>{{ t.backup }}</span>
        <div>
          <button class="link import" @click="backup?.show(false)">{{ t.import }}</button>
          <button class="link export" @click="backup?.show(true)">{{ t.export }}</button>
        </div>
      </div>
      <AboutSection v-if="shown" :disabled="draft.disableUpdateChecks" :pending-enable="checksDisabled" />
    </div>
    <p v-if="success" role="status">{{ success() }}</p>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div class="actions">
      <button @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="saving || (enabled && !selected.length)" @click="save">{{ f.save }}</button>
    </div>
  </dialog>
  <ModelDialog ref="models" />
  <BackupDialog ref="backup" @completed="completed" @failed="message = $event; success = null" />
</template>

<style scoped>
.mcp-projects legend { font-size: 13px; color: var(--muted); margin-bottom: 6px; }
.mcp-projects > div { max-height: 150px; overflow: auto; border: 1px solid var(--line); border-radius: 8px; }
.mcp-projects label { display: flex; align-items: center; gap: 9px; padding: 7px 10px; }
.mcp-projects label:hover { background: var(--mist); }
.mcp-projects label:has(:checked) { color: var(--green); background: var(--active); }
.mcp-projects span { overflow-wrap: anywhere; }
.mcp textarea { font: 12px/1.5 ui-monospace, monospace; overflow-wrap: anywhere; user-select: text; }
.mcp .link { background: var(--mist); padding-inline: 14px; }
.transfer { flex-wrap: wrap; }
.transfer div { display: flex; gap: 8px; }
.transfer button { padding: 4px 10px; background: var(--mist); }
.settings > [role=status] { padding: 8px var(--inset); background: var(--active); color: var(--green); }
.settings .stack > .line { min-height: var(--control); }
.switch input { appearance: none; width: 33px; height: 19px; border-radius: 12px; background: var(--edge); padding: 3px; }
.switch input::after { content: ""; display: block; border-radius: 50%; background: white; width: 13px; height: 13px; box-shadow: 0 1px 2px #0002; }
.switch input:checked { background: var(--accent); }
.switch input:checked::after { transform: translateX(14px); }
.language select { min-width: 47%; cursor: pointer; }
.tray-style strong { font-weight: 400; }
.choice label { white-space: nowrap; }
.choice svg { stroke-width: 9; width: 19px; color: var(--ink); }
.capture input { flex: 1; }
.capture button { color: var(--green); padding-inline: 10px; }
.links { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--row-gap); }
.links button { display: flex; gap: 8px; align-items: center; min-height: var(--control); padding: 7px 10px; background: var(--mist); font-size: 13px; }
.links svg { width: 18px; color: var(--green); }
.links span { margin-left: auto; color: var(--muted); font-size: 20px; line-height: 1; }
@media (max-width: 475px) { .links { grid-template-columns: 1fr; } }
@media (max-width: 360px) { .tray-style { flex-wrap: wrap; } }
</style>
