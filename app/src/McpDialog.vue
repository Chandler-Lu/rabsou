<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { computed, onMounted, ref, watch } from 'vue'
import { backend, type HttpStatus, type McpSettings, type Project } from './backend'
import { feedback } from './locales/feedback'
import { mcpConfig, mcpPatch } from './mcp'
import { folderText as f, mcpText as m, settingsText } from './messages'

const props = defineProps<{ projects: Project[], activeId: number | null }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const loading = ref(true)
const saving = ref(false)
const message = ref('')
const mcp = ref<McpSettings>()
const mcpProjects = ref<number[]>([])
const enabled = ref(false)
const savedHttp = ref<HttpStatus>()
const http = ref(false)
const port = ref<number | ''>('')
const rotate = ref(false)
const copied = ref('')
const portValid = computed(() => !http.value || port.value === '' ||
  Number.isInteger(port.value) && port.value > 0 && port.value <= 65535)
const running = computed(() => http.value && savedHttp.value?.enabled && savedHttp.value.port === port.value)
const command = computed(() => 'curl' + (windows ? '.exe' : '') +
  ' -H "Authorization: Bearer ' + (windows ? '$env:RABSOU_TOKEN' : '$RABSOU_TOKEN') +
  '" http://127.0.0.1:' + savedHttp.value?.port + '/v1/projects')

async function copyHttp(example: boolean) {
  try {
    const value = example ? command.value : (await backend.httpGet(true)).token
    if (!value) throw Error()
    await navigator.clipboard.writeText(value)
    copied.value = m.copied
  } catch { copied.value = m.copyFailed }
}

async function resetToken() {
  saving.value = true
  try {
    await backend.httpReset()
    copied.value = m.rotated
    rotate.value = false
  } catch (error) { message.value = typeof error === 'string' ? error : settingsText.saveFailed }
  finally { saving.value = false }
}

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
  savedHttp.value = await backend.httpGet().catch(() => undefined)
  http.value = savedHttp.value?.enabled ?? false
  port.value = savedHttp.value?.port || ''
  loading.value = false
})

const canSave = computed(() => !!mcp.value && !loading.value && !saving.value && portValid.value && (!enabled.value || selected.value.length > 0))

async function save() {
  if (!canSave.value) return
  const patch = mcpPatch(mcp.value, enabled.value ? selected.value : [])
  saving.value = true
  try {
    const serve = enabled.value && http.value
    if (savedHttp.value && (serve !== savedHttp.value.enabled || (serve && port.value !== savedHttp.value.port))) {
      const status = await backend.httpSet(serve, serve ? Number(port.value) : savedHttp.value.port, patch.mcp?.projectIds)
      savedHttp.value = status
      port.value = status.port || ''
      if (mcp.value && patch.mcp) mcp.value.projectIds = patch.mcp.projectIds
      if (serve) return
    } else if (patch.mcp) await backend.saveSettings(patch)
    dialog.value?.close()
  } catch (error) {
    message.value = typeof error === 'string' ? error : settingsText.saveFailed
  } finally { saving.value = false }
}
</script>

<template>
  <Sheet page size="content" ref="dialog" class="mcp" label="mcp-heading" @close="emit('close')"
    @cancel="saving && $event.preventDefault()">
    <template #title>{{ m.title }}</template>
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
      <div v-if="savedHttp && (enabled || savedHttp.enabled)" class="stack divider http">
        <label class="line switch">{{ m.http }}<input v-model="http" type="checkbox" :disabled="saving || !enabled" /></label>
        <small>{{ enabled ? m.scope : m.stop }}</small>
        <template v-if="http && enabled">
          <label class="line">{{ m.port }}<input v-model.number="port" type="number" min="1" max="65535" :placeholder="m.autoPort" :disabled="saving" /></label>
          <p v-if="!portValid" class="caution">{{ m.badPort }}</p>
          <template v-if="running">
            <small>{{ m.tokenHint }}</small>
            <textarea readonly :value="command" rows="3" spellcheck="false" aria-label="curl" />
            <div class="line">
              <button class="link curl" @click="copyHttp(true)">{{ m.copyCurl }}</button>
              <button class="link token" @click="copyHttp(false)">{{ m.copyToken }}</button>
              <button class="link reset" @click="rotate = !rotate">{{ rotate ? f.cancel : m.reset }}</button>
            </div>
            <div v-if="rotate" class="line"><small class="caution">{{ m.expire }}</small><button :disabled="saving" @click="resetToken">{{ m.reset }}</button></div>
            <small role="status">{{ copied }}</small>
          </template>
        </template>
      </div>
    </div>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div class="actions">
      <button :disabled="saving" @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="!canSave" @click="save">{{ f.save }}</button>
    </div>
  </Sheet>
</template>

<style scoped>
.mcp-projects legend { font-size: var(--text-base); color: var(--muted); margin-bottom: 6px; }
.mcp-projects > div { max-height: 150px; overflow: auto; border: 1px solid var(--line); border-radius: var(--radius-md); }
.mcp-projects label { display: flex; align-items: center; gap: 9px; padding: 7px 10px; }
.mcp-projects label:hover { background: var(--mist); }
.mcp-projects label:has(:checked) { color: var(--green); background: var(--active); }
.mcp-projects span { overflow-wrap: anywhere; }
.http input[type=number] { width: 135px; }
.http .line { flex-wrap: wrap; gap: 6px; }
.mcp textarea { font: var(--text-sm)/1.5 ui-monospace, monospace; overflow-wrap: anywhere; user-select: text; }
.mcp .link { background: var(--mist); padding-inline: 14px; }
</style>
