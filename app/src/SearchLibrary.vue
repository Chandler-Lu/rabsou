<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { nextTick, ref, shallowRef, watch } from 'vue'
import { backend, searchPreferences, type HistoryRecord, type SearchSpec } from './backend'
import { toolsText as t, settingsText } from './messages'
import { feedback } from './locales/feedback'

const props = defineProps<{ text: string, spec?: SearchSpec, generation: number }>()
const emit = defineEmits<{ changed: [], run: [row: HistoryRecord], remember: [], error: [message: string] }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const field = ref<HTMLInputElement>()
const menu = ref<HTMLElement>()
const rows = shallowRef<HistoryRecord[]>([])
const open = ref(false)
const selected = ref(-1)
const mode = ref<'saveSearch' | 'rename' | 'manage'>('manage')
const name = ref('')
const error = ref('')
const busy = ref(false)
let editing = 0
let token = 0
function close() { open.value = false; token++ }
async function load(manage = false) {
  const id = ++token
  try {
    const items = await backend.historyList(manage ? 100 : 10, manage ? '' : props.text)
    if (id !== token) return
    rows.value = items.filter(row => row.name || searchPreferences.history)
    selected.value = -1
  } catch (e) {
    if (id === token) { close(); emit('error', String(e)) }
  }
}
function show() {
  if (!props.text && !open.value) { open.value = true; rows.value = []; void load() }
}
watch(() => props.text, close, { flush: 'sync' })
watch(() => searchPreferences.history, close)
watch(() => props.generation, () => { close(); dialog.value?.close() })
function run(row: HistoryRecord) {
  close()
  dialog.value?.close()
  emit('run', row)
}
function edit(row?: HistoryRecord) {
  if (!row && !props.spec) return
  close()
  mode.value = row ? 'rename' : 'saveSearch'
  name.value = row?.name ?? props.text
  editing = row?.id ?? 0
  error.value = ''
  dialog.value?.showModal()
  void nextTick(() => field.value?.select())
}
async function change(action: () => Promise<unknown>) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await action()
    emit('changed')
    if (mode.value === 'saveSearch' && dialog.value?.open) dialog.value.close()
    else { mode.value = 'manage'; await load(!open.value) }
  } catch (e) {
    if (open.value) emit('error', String(e))
    else error.value = String(e)
  } finally { busy.value = false }
}
function save() {
  if (editing) void change(() => backend.savedRename(editing, name.value))
  else if (props.spec) {
    const spec = props.spec
    emit('remember')
    void change(() => backend.savedSave(spec, name.value, props.generation))
  }
}
function remove(row: HistoryRecord) {
  void change(() => row.name ? backend.savedDelete(row.id) : backend.historyDelete(row.id))
}
function manage() {
  close()
  error.value = ''
  mode.value = 'manage'
  rows.value = []
  dialog.value?.showModal()
  void load(true)
}
function key(e: KeyboardEvent) {
  if (!open.value) {
    if (props.text || e.key !== 'ArrowDown') return false
    show()
    return true
  }
  if (e.shiftKey && (e.metaKey || e.ctrlKey)) { close(); return false }
  const row = rows.value[selected.value]
  if (['ArrowDown', 'ArrowUp'].includes(e.key)) {
    selected.value = Math.min(rows.value.length - 1, Math.max(0, selected.value + (e.key === 'ArrowDown' ? 1 : -1)))
    void nextTick(() => menu.value?.querySelector('.picked')?.scrollIntoView({ block: 'nearest' }))
  } else if (row && ((e.metaKey && e.key === 'Backspace') || (e.shiftKey && e.key === 'Delete'))) remove(row)
  else if (row && e.key === 'Enter') run(row)
  else if (e.key === 'Escape') close()
  else { if (e.key === 'Enter') close(); return false }
  return true
}
defineExpose({ show, close, key, edit })
</script>

<template>
  <button class="star" :title="t.saveSearch" :aria-label="t.saveSearch" :disabled="!spec" @click="edit()">☆</button>
  <div v-if="open" ref="menu" class="library" @mousedown.prevent>
    <template v-for="(row,i) in rows" :key="row.id">
      <strong v-if="!i || !!row.name !== !!rows[i-1].name">{{ row.name ? t.saved : t.recent }}</strong>
      <button class="record" :class="{ picked: selected === i }" @click="run(row)" @pointermove="selected = i">
        <span>{{ row.name || row.spec.text }}</span><small v-if="row.name">{{ row.spec.text }}</small>
        <small>{{ row.lastTotal?.toLocaleString('en-US') }}</small>
      </button>
    </template>
    <button class="manage" @click="manage">{{ t.manage }}</button>
  </div>
  <Teleport to="body">
    <Sheet size="form" ref="dialog" class="records" label="library-title">
    <template #title>{{ t[mode] }}</template>
      <div class="scroll">
        <template v-if="mode === 'manage'">
          <p v-if="!rows.length">{{ t.empty }}</p>
          <div v-for="row of rows" :key="row.id" class="line">
            <button class="record" @click="run(row)"><span>{{ row.name || row.spec.text }}</span>
              <small v-if="row.name">{{ row.spec.text }}</small><small>{{ row.lastTotal?.toLocaleString('en-US') }}</small></button>
            <button v-if="row.name" @click="edit(row)">{{ t.rename }}</button>
            <button :disabled="busy" @click="remove(row)">{{ t.remove }}</button>
          </div>
        </template>
        <input v-else ref="field" v-model="name" :aria-label="t[mode]" @keydown.enter.prevent="name.trim() && save()" />
      </div>
      <p v-if="error" role="alert">{{ feedback(error) }}</p>
      <div class="actions">
        <button v-if="mode === 'manage'" class="danger" :disabled="busy" @click="change(backend.historyClear)">{{ settingsText.clearHistory }}</button>
        <button @click="dialog?.close()">{{ t.close }}</button>
        <button v-if="mode !== 'manage'" class="primary" :disabled="busy || !name.trim()" @click="save">{{ t.save }}</button>
      </div>
    </Sheet>
  </Teleport>
</template>

<style scoped>
.star { font-size: var(--text-2xl); line-height: 1; }
.star:disabled { opacity: .45; }
.library { z-index: var(--z-menu); position: absolute; inset: calc(100% + 5px) 0 auto; border-radius: var(--radius-md); border: 1px solid var(--line); background: var(--paper); box-shadow: var(--shadow-pop); max-height: 58vh; overflow: auto; padding: 6px; }
.library strong { display: block; color: var(--muted); font-size: var(--text-sm); padding: 6px 10px; }
.library button, .record { padding: 6px 10px; text-align: left; width: 100%; border-radius: var(--radius-md); }
.library button:hover, .picked { background: var(--active); }
.record { display: flex; flex: 1; min-width: 0; gap: 10px; align-items: center; color: var(--ink); }
.record span, .record small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.record small:last-child { margin-left: auto; flex: none; }
.manage { position: sticky; bottom: 0; color: var(--green); background: var(--paper); }
</style>
