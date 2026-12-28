<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { computed, nextTick, ref, watch } from 'vue'
import { backend, type Evidence } from './backend'
import { keyboardText as keys, evidenceText as t, answerText, folderText } from './messages'
import { feedback } from './locales/feedback'
import { sourceLabel } from './preview'
import { evidenceOutput, grouped, timestamp } from './evidence'

const props = defineProps<{ generation: number, projectName: string }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const confirmation = ref<InstanceType<typeof Sheet>>()
const rows = ref<Evidence[]>([])
const groups = computed(() => grouped(rows.value))
const paths = ref(false)
const busy = ref(false)
const notice = ref('')
const removing = ref(0)
const editing = ref(0)
const note = ref('')
const selected = ref<Evidence>()
const context = ref<string[]>([])
let dragging: Evidence | undefined
let version = 0

function reset() {
  rows.value = []
  selected.value = undefined
  context.value = []
  editing.value = removing.value = 0
  note.value = notice.value = ''
  paths.value = false
  dragging = undefined
}
function cancel(event: Event, fromButton: boolean) {
  event.preventDefault()
  if (selected.value && !fromButton) selected.value = undefined
  else close()
}

function close() {
  confirmation.value?.close()
  dialog.value?.close()
  reset()
}
watch(() => props.generation, close)
async function perform(action: () => Promise<void>) {
  if (busy.value || version !== props.generation) return
  busy.value = true
  notice.value = ''
  try {
    await action()
  } catch (e) { notice.value = typeof e === 'string' ? feedback(e) : t.failed }
  finally {
    busy.value = false
    if (version !== props.generation || !dialog.value?.open) close()
  }
}
async function reload() {
  rows.value = await backend.evidenceList(version)
}
function show() {
  if (busy.value) return
  version = props.generation
  dialog.value?.showModal()
  void perform(reload)
}
function save(row: Evidence) {
  void perform(async () => {
    await backend.evidenceUpdate(version, row.id, note.value)
    editing.value = 0
    await reload()
  })
}
function remove(row: Evidence) {
  if (removing.value !== row.id) { removing.value = row.id; return }
  void perform(async () => {
    await backend.evidenceDelete(version, row.id)
    removing.value = 0
    await reload()
  })
}
function requestClear() {
  if (busy.value || editing.value || !rows.value.length) return
  removing.value = 0
  notice.value = ''
  confirmation.value?.showModal()
}
function clearAll() {
  if (!confirmation.value?.open) return
  confirmation.value.close()
  void perform(async () => {
    const cleared = await backend.evidenceClear(version, rows.value.map(row => row.id))
    if (cleared) reset()
    else {
      await reload()
      notice.value = t.changed
    }
  })
}
function step(row: Evidence, by: number) {
  const items = groups.value.flat()
  const next = items[items.findIndex(item => item.id === row.id) + by]
  if (next) move(row, next, true)
}
function move(from: Evidence | undefined, to: Evidence, keyboard = false) {
  if (!from || from.id === to.id) return
  const groupsCopy = grouped(rows.value)
  const files = groupsCopy.map(group => group[0].fileId)
  if (from.fileId === to.fileId) {
    const group = groupsCopy[files.indexOf(from.fileId)]
    const index = group.findIndex(e => e.id === to.id)
    group.splice(group.findIndex(e => e.id === from.id), 1)
    group.splice(index, 0, from)
  } else {
    const [group] = groupsCopy.splice(files.indexOf(from.fileId), 1)
    groupsCopy.splice(files.indexOf(to.fileId), 0, group)
  }
  void perform(async () => {
    await backend.evidenceUpdate(version, from.id, undefined, groupsCopy.flat().map(r => r.id))
    await reload()
    const items = groups.value.flat()
    const index = items.findIndex(item => item.id === from.id)
    if (index < 0) return
    notice.value = keys.item.replace('{i}', String(index + 1)).replace('{n}', String(items.length))
    await nextTick()
    if (keyboard) dialog.value?.querySelectorAll<HTMLButtonElement>('.handle')[index]?.focus()
  })
}
async function jump(row: Evidence) {
  await perform(async () => {
    context.value = await backend.evidenceContext(version, row.id)
    selected.value = row
  })
}
function download(docx: boolean) {
  void perform(async () => {
    await reload()
    if (version !== props.generation || !dialog.value?.open || !rows.value.length) return
    if (await backend.evidenceExport(version, evidenceOutput(rows.value, paths.value, docx))) notice.value = t.done
  })
}
defineExpose({ show })
</script>

<template>
  <Sheet size="content" ref="dialog" class="evidence" label="evidence-title" @cancel="cancel">
    <template #title>{{ t.title }} · {{ rows.length }}</template>
    <template #tools>
      <button v-if="selected" @click="selected = undefined">{{ t.back }}</button>
    </template>
    <div class="scroll" :aria-busy="busy">
      <template v-if="selected">
        <strong>{{ selected.name }} · {{ sourceLabel(selected.location) }}</strong>
        <p class="context">{{ context[0] }}<mark>{{ context[1] }}</mark>{{ context[2] }}</p>
        <button @click="perform(async () => { await backend.open(selected!.fileId, version) })">{{ answerText.open }}</button>
      </template>
      <template v-else>
        <p v-if="!rows.length && !busy && !notice">{{ t.empty }} · {{ t.select }}</p>
        <section v-for="group in groups" :key="group[0].fileId" class="stack">
          <strong>{{ group[0].name }}</strong>
          <article v-for="(row, index) in group" :key="row.id" class="stack"
            @dragover.prevent @drop.prevent="move(dragging, row)" @dragend="dragging = undefined">
            <div class="line">
              <button class="handle" draggable="true" :title="t.drag + ' · Alt + ↑ ↓'" :aria-label="keys.move + ' · Alt + ↑ ↓'"
                aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                @keydown.alt.up.prevent="step(row, -1)" @keydown.alt.down.prevent="step(row, 1)" @dragstart="dragging = row; $event.dataTransfer?.setData('text/plain', String(row.id))">⠿</button>
              <small>{{ sourceLabel(row.location) }} · {{ t.created }} {{ timestamp(row.created) }}</small>
              <small v-if="row.stale" class="caution">{{ t.stale }}</small>
            </div>
            <button class="quote" :disabled="row.stale || busy" @click="jump(row)">{{ row.quote }}</button>
            <small v-if="row.question">{{ row.question }}</small>
            <div v-if="editing === row.id" class="line">
              <textarea v-model="note" :aria-label="t.note" />
              <button class="save" :disabled="busy" @click="save(row)">{{ t.save }}</button>
              <button @click="editing = 0">{{ t.back }}</button>
            </div>
            <p v-else-if="row.note" class="context">{{ row.note }}</p>
            <div class="line row-tools">
              <button :disabled="busy || index === 0" :aria-label="t.up" @click="move(row, group[index - 1])">↑</button>
              <button :disabled="busy || index === group.length - 1" :aria-label="t.down" @click="move(row, group[index + 1])">↓</button>
              <button class="edit" :disabled="busy" @click="editing = row.id; note = row.note ?? ''; removing = 0">{{ t.note }}</button>
              <button class="remove" :disabled="busy" @click="remove(row)">{{ removing === row.id ? t.confirm : t.remove }}</button>
              <button v-if="removing === row.id" @click="removing = 0">{{ t.back }}</button>
            </div>
          </article>
        </section>
      </template>
    </div>
    <p v-if="notice" role="status">{{ notice }}</p>
    <div v-if="!selected && rows.length" class="actions">
      <button class="clear-all" :disabled="busy || !!editing" @click="requestClear">{{ t.clear }}</button>
      <label><input v-model="paths" type="checkbox" /> {{ t.paths }}</label>
      <button class="markdown" :disabled="busy || !!editing" @click="download(false)">Markdown</button>
      <button class="primary docx" :disabled="busy || !!editing" @click="download(true)">DOCX</button>
    </div>
  </Sheet>
  <Sheet size="confirm" ref="confirmation" class="evidence-clear" label="clear-title" aria-describedby="clear-description">
    <template #title>{{ t.clearTitle }}</template>
    <div id="clear-description" class="scroll stack">
      <strong>{{ t.clearScope(projectName, rows.length) }}</strong>
      <p>{{ t.clearHint }}</p>
    </div>
    <div class="actions">
      <button autofocus @click="confirmation?.close()">{{ folderText.cancel }}</button>
      <button class="primary danger" :disabled="busy" @click="clearAll">{{ t.clear }}</button>
    </div>
  </Sheet>
</template>

<style scoped>
.evidence { width: min(670px, calc(100vw - 32px)); overflow-wrap: anywhere; }
section + section { margin-top: 20px; }
article { background: var(--mist); padding: 12px; border-radius: var(--radius-md); }
.quote, .context { white-space: pre-wrap; line-height: 1.7; text-align: start; }
.quote { border-inline-start: 3px solid var(--green); border-radius: 0; padding: 3px 10px; overflow-wrap: anywhere; }
.handle { cursor: grab; }
.evidence .row-tools { justify-content: flex-start; flex-wrap: wrap; gap: var(--space-2); }
.row-tools button { padding-inline: var(--space-2); }
.row-tools .edit { margin-left: auto; }
.row-tools .remove { color: var(--warning); }
textarea { flex: 1; min-width: 0; }
.evidence .actions .clear-all { color: var(--warning); padding-inline: 8px; margin-inline: -8px auto; }
.evidence .actions .clear-all:enabled:hover { background: var(--warning-bg); color: var(--warning); }
.actions label { margin-inline-end: 6px; }
.evidence-clear { overflow-wrap: anywhere; }
.evidence-clear .primary { background: var(--warning); color: var(--paper); }
.evidence-clear .primary:enabled:hover { background: color-mix(in srgb, var(--warning) 82%, var(--ink)); }
</style>
