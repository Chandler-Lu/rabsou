<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import AddEvidence from './AddEvidence.vue'
import { computed, nextTick, ref } from 'vue'
import { useVirtualizer } from '@tanstack/vue-virtual'
import { backend, type Cell, type Field, type Reference, type TableRow, type Template } from './backend'
import { tableText as t } from './messages'
import { feedback } from './locales/feedback'
import { sourceLabel } from './preview'
import { quoteParts } from './answers'

const dialog = ref<HTMLDialogElement>()
const viewport = ref<HTMLElement>()
const fields = ref<Field[]>([])
const templates = ref<Template[]>([])
const template = ref<number>()
const name = ref('')
const message = ref('')
const running = ref(0)
const rows = ref<TableRow[]>([])
const ids = ref<number[]>([])
const selected = ref<Reference>()
const dirty = ref(false)
const leaving = ref(false)
const kinds = ['text', 'number', 'money', 'date'] as const
const add = () => fields.value.push({ name: '', hint: '', kind: 'text' })
let queryId = 0, generation = 0, sequence = Date.now() * 1000
const list = useVirtualizer<HTMLElement, HTMLTableRowElement>(computed(() => ({
  count: rows.value.length, enabled: !!viewport.value,
  getScrollElement: () => viewport.value ?? null,
  estimateSize: () => 44, overscan: 3,
})))
const items = computed(() => list.value.getVirtualItems())
const bottom = computed(() => list.value.getTotalSize() - (items.value.at(-1)?.end ?? 0))

function show(query: number, version: number, files: number[]) {
  queryId = query
  generation = version
  ids.value = [...files]
  fields.value = []
  add()
  name.value = message.value = ''
  template.value = undefined
  templates.value = []
  dialog.value?.showModal()
  void backend.templates().then(value => { templates.value = value }).catch(() => { message.value = t.saveFailed })
}

function choose() {
  const value = templates.value.find(v => v.id === template.value)
  if (!value) return
  name.value = value.name
  fields.value = value.fields.map(f => ({ ...f }))
}

function validate() {
  const names = new Set(fields.value.map(f => f.name.trim()))
  if (names.has('') || names.size !== fields.value.length) { message.value = t.invalid; return false }
  for (const field of fields.value) field.name = field.name.trim()
  return true
}

async function update(remove = false) {
  try {
    if (remove && template.value) {
      await backend.deleteTemplate(template.value)
      template.value = undefined
      name.value = ''
    } else {
      if (!validate()) return
      template.value = await backend.saveTemplate(name.value.trim(), fields.value)
    }
    templates.value = await backend.templates()
    message.value = t.saved
  } catch { message.value = t.saveFailed }
}

async function run(fileIds: number[]) {
  if (running.value || !validate()) return
  leaving.value = false
  message.value = ''
  const id = running.value = ++sequence
  try {
    await backend.extractTable({ id, queryId, generation, fileIds, fields: fields.value }, row => {
      if (id !== running.value) return
      const index = rows.value.findIndex(r => r.fileId === row.fileId)
      if (index < 0) rows.value.push(row)
      else rows.value[index] = row
      rows.value.sort((a, b) => ids.value.indexOf(a.fileId) - ids.value.indexOf(b.fileId))
      dirty.value = true
    })
  } catch (e) {
    if (running.value === id) message.value = typeof e === 'string' ? feedback(e) : t.none
  } finally { if (id === running.value) running.value = 0 }
}

function stop() {
  const id = running.value
  running.value = 0
  if (id) void backend.cancelTask(id).catch(() => {})
}

function close(discard = false) {
  if (selected.value) { selected.value = undefined; return }
  stop()
  if (dirty.value && !discard) { leaving.value = true; return }
  rows.value = fields.value = templates.value = []
  dirty.value = leaving.value = false
  dialog.value?.close()
}

function reason(text: string) {
  if (text === '文件夹已关闭外发') return t.blocked
  if (text === '引文未在原文中找到') return t.noQuote
  if (text === '数值与引文不一致') return t.mismatch
  return feedback(text)
}

function hint(cell?: Cell) {
  return cell ? cell.value === null ? reason(cell.reason) : cell.quote : t.empty
}

async function source(row: TableRow, cell: Cell) {
  if (cell.value === null) return
  const ref = row.sources.find(s => s.id === cell.id)
  if (!ref) return
  selected.value = { ...ref, quotes: [cell.quote] }
  await nextTick()
  dialog.value?.querySelector('mark')?.scrollIntoView({ block: 'center' })
}

async function output() {
  try {
    if (await backend.exportTable(fields.value, rows.value)) {
      dirty.value = leaving.value = false
      message.value = t.exported
    }
  } catch { message.value = t.exportFailed }
}
defineExpose({ show })
</script>

<template>
  <dialog ref="dialog" class="sheet table-dialog" @cancel.prevent="close()" aria-labelledby="extract-title">
    <div class="heading">
      <h2 id="extract-title">{{ t.title }}</h2>
      <button @click="close()">{{ selected ? t.back : t.close }}</button>
    </div>
    <div v-if="selected" class="scroll">
      <AddEvidence :sources="[selected]" :generation="generation" origin="table" />
      <strong>{{ selected.name }} · {{ sourceLabel(selected.location) }}</strong>
      <div class="excerpt">{{ selected.before }}<template v-for="(part, i) in quoteParts(selected)" :key="i"><mark v-if="part.mark">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template>{{ selected.after }}</div>
    </div>
    <template v-else>
      <div v-if="!running && !rows.length" class="scroll">
        <div class="line templates">
          <select v-model="template" @change="choose" :aria-label="t.choose">
            <option :value="undefined">{{ t.choose }}</option>
            <option v-for="entry in templates" :key="entry.id" :value="entry.id">{{ entry.name }}</option>
          </select>
          <input v-model="name" :placeholder="t.template" maxlength="64" />
          <button :disabled="!name.trim()" @click="update()">{{ t.save }}</button>
          <button v-if="template" @click="update(true)">{{ t.delete }}</button>
        </div>
        <div class="stack">
          <div v-for="(field, i) in fields" :key="i" class="field">
            <input v-model="field.name" :placeholder="t.name" :aria-label="t.name" maxlength="64" />
            <select v-model="field.kind" :aria-label="field.name || t.name">
              <option v-for="kind in kinds" :key="kind" :value="kind">{{ t[kind] }}</option>
            </select>
            <input v-model="field.hint" :placeholder="t.hint" :aria-label="t.hint" maxlength="256" />
            <button :disabled="fields.length === 1" :aria-label="t.remove" @click="fields.splice(i, 1)">×</button>
          </div>
          <button class="add" :disabled="fields.length >= 12" @click="add">+ {{ t.add }} · {{ fields.length }}/12</button>
        </div>
      </div>
      <div v-else ref="viewport" class="table-view">
        <table>
          <thead><tr><th>{{ t.file }}</th><th v-for="field in fields" :key="field.name">{{ field.name }}</th></tr></thead>
          <tbody>
            <tr :style="{ height: (items[0]?.start ?? 0) + 'px' }"></tr>
            <tr v-for="{ index } in items" :key="rows[index].fileId" class="data">
              <td :title="rows[index].relative">{{ rows[index].name }}</td>
              <td v-if="rows[index].error" :colspan="fields.length" class="caution">
                <button :disabled="!!running" @click="run([rows[index].fileId])">{{ t.retry }}</button>
                {{ reason(rows[index].error!) }}
              </td>
              <template v-else>
                <td v-for="field in fields" :key="field.name" :title="hint(rows[index].cells[field.name])">
                  <button v-if="rows[index].cells[field.name]?.value" class="cell" @click="source(rows[index], rows[index].cells[field.name])">{{ rows[index].cells[field.name].value }}</button>
                  <span v-else aria-label="—">—</span>
                </td>
              </template>
            </tr>
            <tr :style="{ height: bottom + 'px' }"></tr>
          </tbody>
        </table>
      </div>
      <p v-if="message" role="status">{{ message }}</p>
      <div class="actions">
        <template v-if="leaving">
          <small class="caution">{{ t.leave }}</small>
          <button @click="leaving = false">{{ t.back }}</button>
          <button @click="close(true)">{{ t.discard }}</button>
        </template>
        <template v-else-if="!running && !rows.length">
          <small>≤ {{ ids.length }} {{ t.requests }} {{ ids.length * 3800 }} {{ t.chars }}</small>
          <button class="primary start" @click="run(ids)">{{ t.start }}</button>
        </template>
        <template v-else>
          <small role="status">{{ running ? t.busy : t.title }} · {{ rows.length }}/{{ ids.length }}</small>
          <button v-if="running" @click="stop">{{ t.stop }}</button>
          <button v-else-if="rows.length < ids.length" @click="run(ids.filter(id => !rows.some(row => row.fileId === id)))">{{ t.retry }}</button>
        </template>
        <button v-if="rows.length && !running" class="primary download" @click="output">{{ t.export }}</button>
      </div>
    </template>
  </dialog>
</template>

<style scoped>
.table-dialog { width: min(860px, calc(100vw - 32px)); }
.field { display: grid; grid-template-columns: 1fr minmax(80px, auto) 2fr 36px; gap: 8px; }
.add { align-self: flex-start; color: var(--green); }
.templates, .actions { flex-wrap: wrap; }
.templates input, .templates select { flex: 1; }
.table-view { overflow: auto; height: min(55vh, 460px); }
table { min-width: 100%; border-collapse: separate; border-spacing: 0; font-size: 13px; text-align: left; }
td, th { height: 44px; min-width: 150px; max-width: 250px; padding-inline: 12px; white-space: nowrap; text-overflow: ellipsis; overflow: hidden; border-bottom: 1px solid var(--line); }
th { position: sticky; top: 0; background: var(--mist); z-index: 2; }
td:first-child, th:first-child { position: sticky; left: 0; background: var(--paper); z-index: 1; }
th:first-child { z-index: 3; background: var(--mist); }
.cell { color: var(--green); max-width: 100%; overflow: hidden; text-overflow: ellipsis; }
.excerpt { white-space: pre-wrap; line-height: 1.8; overflow-wrap: anywhere; }
mark { background: var(--soft); color: var(--ink); }
.table-dialog > p { padding-inline: var(--inset); }
</style>
