<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { backend, type McpSettings, type Project } from './backend'
import { feedback } from './locales/feedback'
import { mcpConfig, mcpPatch } from './mcp'
import { folderText as f, mcpText as m, settingsText } from './messages'

const props = defineProps<{ projects: Project[], activeId: number | null }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
const loading = ref(true)
const saving = ref(false)
const message = ref('')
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

onMounted(async () => {
  dialog.value?.showModal()
  mcp.value = await backend.mcpSettings().catch(() => undefined)
  const ids = mcp.value?.projectIds ?? []
  enabled.value = ids.length > 0
  mcpProjects.value = ids.length ? [...ids] : props.activeId === null ? [] : [props.activeId]
  loading.value = false
})

const canSave = computed(() => !!mcp.value && !saving.value && (!enabled.value || selected.value.length > 0))

async function save() {
  if (!canSave.value) return
  const patch = mcpPatch(mcp.value, enabled.value ? selected.value : [])
  saving.value = true
  try {
    if (patch.mcp) await backend.saveSettings(patch)
    dialog.value?.close()
  } catch (error) {
    message.value = typeof error === 'string' ? error : settingsText.saveFailed
  } finally { saving.value = false }
}
</script>

<template>
  <dialog ref="dialog" class="mcp sheet" aria-labelledby="mcp-heading" @close="emit('close')"
    @cancel="saving && $event.preventDefault()">
    <div class="heading"><h2 id="mcp-heading">{{ m.title }}</h2></div>
    <div class="scroll" @input="message = ''">
      <label class="line switch">{{ m.enable }}
        <input type="checkbox" v-model="enabled" aria-describedby="mcp-hint"
          :disabled="saving || (!enabled && (!mcp?.command || !projects.length))" />
      </label>
      <p id="mcp-hint" v-if="loading">{{ m.loading }}</p>
      <p id="mcp-hint" v-else-if="!mcp" class="caution">{{ m.failed }}</p>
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
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div class="actions">
      <button :disabled="saving" @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="!canSave" @click="save">{{ f.save }}</button>
    </div>
  </dialog>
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
</style>
