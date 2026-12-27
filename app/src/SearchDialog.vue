<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { nextTick, ref, shallowRef, watch } from 'vue'
import { backend, type Diagnosis, type SearchSpec } from './backend'
import { healthText, modelText, diagnosticText as d, formatsText, failureText, filterText, folderText, toolsText as t } from './messages'
import { feedback } from './locales/feedback'

const props = defineProps<{ generation: number, spec?: SearchSpec, queryId?: number, counting?: boolean, paused?: boolean }>()
const emit = defineEmits<{ health: [], formats: [], apply: [spec: SearchSpec], project: [mode: 'add' | 'folder' | 'list', root?: number], remember: [] }>()
const dialog = ref<HTMLDialogElement>()
const mode = ref<'diagnose' | 'export'>('diagnose')
const issue = shallowRef<Diagnosis>()
const error = ref('')
const saved = ref('')
const busy = ref(false)
const progress = ref<{ done: number, total: number }>()
const body = ref('')
const offset = ref<number | null>(0)
let token = 0

function show(next: typeof mode.value) {
  if (!props.spec || busy.value) return
  mode.value = next
  issue.value = progress.value = undefined
  saved.value = error.value = body.value = ''
  void nextTick(() => {
    dialog.value?.showModal()
    dialog.value?.querySelector<HTMLButtonElement>('button:enabled')?.focus()
  })
}
function close() {
  if (busy.value && mode.value === 'export') void backend.cancelExport().catch(e => { error.value = String(e) })
  else { token++; busy.value = false; dialog.value?.close() }
}
watch(() => props.queryId, () => { if (dialog.value?.open && mode.value === 'diagnose') close() })
async function run(task: () => Promise<void>) {
  if (busy.value) return
  const id = ++token
  error.value = ''
  busy.value = true
  try { await task() }
  catch (e) { if (id === token) error.value = String(e) }
  finally { if (id === token) busy.value = false }
}
function write(format: 'csv' | 'xlsx') {
  const id = props.queryId
  if (id == null) return
  emit('remember')
  saved.value = ''
  progress.value = undefined
  void run(async () => {
    const result = await backend.exportResults(id, format, p => { progress.value = p })
    if (result) saved.value = t.exported.replace('{n}', String(result.rows)) + ' · ' + result.path
  })
}
function check(path?: string) {
  if (!dialog.value?.open || mode.value !== 'diagnose' || busy.value || !props.spec) return
  const spec = props.spec
  issue.value = undefined
  saved.value = body.value = ''
  offset.value = 0
  void run(async () => {
    const id = token
    const diagnosis = await backend.diagnose(props.generation, spec, path)
    if (id === token && diagnosis) issue.value = diagnosis
  })
}
function explain(code: string) {
  return code.startsWith('failed:') ? failureText[issue.value?.limit ?? code.slice(7)] : d[code as keyof typeof d]
}
function apply(spec: SearchSpec) { close(); emit('apply', spec) }
function project(page: 'add' | 'folder' | 'list') {
  close()
  emit('project', page, issue.value?.rootId ?? undefined)
}
async function read() {
  if (issue.value?.fileId == null || offset.value == null) return
  const id = token
  const [text, next] = await backend.extracted(props.generation, issue.value.fileId, offset.value)
  if (id === token) { body.value += text; offset.value = next }
}
async function report() {
  const id = token
  const path = await backend.diagnosisSave(issue.value!.id)
  if (id === token && path) saved.value = path
}
defineExpose({ show, check })
</script>
<template>
  <dialog ref="dialog" class="sheet search-tool" :class="{ 'export-dialog': mode === 'export' }"
    aria-labelledby="tool-title" @cancel.prevent="close">
    <div class="heading"><h2 id="tool-title">{{ t[mode] }}</h2></div>
    <div class="scroll">
      <template v-if="mode === 'export'">
        <div class="export-formats">
          <button v-for="format in (['csv','xlsx'] as const)" :key="format" :disabled="busy"
            class="primary" @click="write(format)">{{ format.toUpperCase() }}</button>
        </div>
        <p v-if="counting && !progress" role="status">{{ t.exportWait }}</p>
        <template v-if="busy && progress">
          <progress :max="progress.total" :value="progress.done" />{{ progress.done }} / {{ progress.total }}
        </template>
      </template>
      <template v-else>
        <button class="primary" :disabled="busy" @click="check()">{{ d.pick }}</button>
        <template v-if="issue">
          <ol>
            <li v-for="(step,i) in issue.report.steps" :key="i">
              {{ d.steps.split('、')[i] }} · <strong>{{ step === 'ok' ? '✓' : explain(step) }}</strong>
            </li>
          </ol>
          <div v-if="issue.report.models !== undefined" class="stack model-health">
            <strong>{{ modelText.title }}</strong>
            <small v-if="!issue.report.models">{{ modelText.error }}</small>
            <template v-else>
              <small v-for="model in issue.report.models" :key="model.kind">{{ modelText.groups[model.kind] }} · {{ modelText.sources[model.source] }} · {{ modelText.states[model.state] }}</small>
              <small v-if="!issue.report.models.some(m => m.kind === 'embedding')">{{ modelText.none }}</small>
            </template>
          </div>
          <p v-if="issue.report.legacyIndex">{{ d.legacy_index }}</p>
          <p v-if="issue.code === 'embedded_pending' && paused">{{ folderText.recognitionPaused }} · {{ d.resume }}</p>
          <p v-if="issue.rule">{{ issue.rule }}</p>
          <button v-if="issue.code === 'archives_off'" @click="project('folder')">{{ folderText.archives }}</button>
          <button v-if="['ignored_ext','unsupported_format'].includes(issue.code)" @click="close(); emit('formats')">{{ formatsText.title }}</button>
          <button v-if="issue.suggestion" @click="apply(issue.suggestion)">
            {{ issue.code === 'filtered_out' ? filterText.clear : d.apply }}</button>
          <button v-if="issue.code === 'outside_project'" @click="project('add')">{{ folderText.add }}</button>
          <button v-if="issue.code === 'excluded_rule'" @click="project('folder')">{{ d.exclude }}</button>
          <button v-if="issue.code === 'index_stale'" @click="close(); emit('health')">{{ healthText.title }}</button>
          <button v-if="['not_scanned','stale'].includes(issue.code)" @click="run(() => backend.rescan(issue!.rootId!))">{{ d.scan }}</button>
          <button v-if="issue.code.startsWith('failed:')" @click="run(() => backend.retry(generation, issue!.fileId!))">{{ folderText.retry }}</button>
          <button v-if="['pending_ocr','deferred','low_confidence','garbled'].includes(issue.code)"
            @click="run(() => backend.deep(generation,[issue!.rootId!]))">{{ folderText.deep }}</button>
          <pre v-if="body">{{ body }}</pre>
          <button v-if="issue.fileId && issue.report.steps.length >= 8 && offset != null" @click="run(read)">
            {{ body ? d.more : d.body }}</button>
        </template>
      </template>
      <p role="status" v-if="saved">{{ saved }}</p>
      <p role="alert" v-if="error">{{ feedback(error) }}</p>
    </div>
    <div class="actions">
      <button v-if="issue" :disabled="busy" @click="run(report)">{{ d.report }}</button>
      <button @click="close">{{ busy ? t.cancel : t.close }}</button>
    </div>
  </dialog>
</template>
<style scoped>
.export-dialog { max-width: 360px; }
.export-formats { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
ol { padding-left: 20px; margin: 0; }
li { padding-block: 3px; }
strong { color: var(--green); }
pre { white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
progress { width: 100%; }
</style>
