<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { computed, nextTick, ref, shallowRef } from 'vue'
import { backend, sizeLabel, type HealthItem, type HealthReport } from './backend'
import { folderText as f, healthText as t } from './messages'

const dialog = ref<InstanceType<typeof Sheet>>()
const confirm = ref<InstanceType<typeof Sheet>>()
const report = shallowRef<HealthReport>()
const selected = ref<HealthItem[]>([])
const busy = ref<'checking' | 'running'>()
const message = ref<'failed' | 'stopped' | 'saved'>()
const noBackup = computed(() => report.value?.broken.includes('user') && !report.value.backup)
const groups = computed(() => (['repair', 'cleanup', 'normal', 'skipped'] as const)
  .map(status => ({ status, rows: report.value?.findings.filter(row => row.status === status) ?? [] }))
  .filter(group => group.rows.length))
let stopped = false

async function check() {
  if (busy.value) return
  stopped = false
  selected.value = []
  report.value = message.value = undefined
  busy.value = 'checking'
  try {
    const result = await backend.checkIndex()
    if (stopped) message.value = 'stopped'
    else report.value = result
  } catch { message.value = stopped ? 'stopped' : 'failed' }
  finally {
    busy.value = undefined
    await nextTick()
    if (dialog.value?.open && document.activeElement === document.body) {
      dialog.value.querySelector<HTMLElement>('input:enabled, button:enabled')?.focus()
    }
  }
}

function stop() {
  stopped = true
  void backend.stopCheck().catch(() => { message.value = 'failed' })
}

function show() {
  dialog.value?.showModal()
  void check()
  void nextTick(() => dialog.value?.querySelector<HTMLElement>('input:enabled, button:enabled')?.focus())
}

function close() {
  if (busy.value === 'checking') stop()
  if (busy.value !== 'running') dialog.value?.close()
}

async function save() {
  try { if (await backend.saveCheck()) message.value = 'saved' }
  catch { message.value = 'failed' }
}

async function repair(confirmed: boolean) {
  if (busy.value || !selected.value.length) return
  if (!confirmed && selected.value.includes('database') && report.value?.broken.includes('main')) {
    confirm.value?.showModal()
    return
  }
  confirm.value?.close()
  message.value = undefined
  busy.value = 'running'
  try {
    await backend.repairIndex(selected.value, confirmed)
    busy.value = undefined
    await check()
  } catch {
    busy.value = undefined
    report.value = undefined
    message.value = 'failed'
  }
}
defineExpose({ show })
</script>

<template>
  <Sheet page size="content" ref="dialog" class="health" label="health-heading" @cancel.prevent="close">
    <template #title>{{ t.title }}</template>
    <div class="scroll">
      <p role="status">{{ busy ? t[busy] : message ? t[message] : groups.length === 1 && groups[0].status === 'normal' ? t.clean : t.readonly }}</p>
      <section v-for="group of groups" :key="group.status">
        <h3>{{ t[group.status] }}</h3>
        <label v-for="row of group.rows" :key="row.item">
          <input v-if="row.count" v-model="selected" type="checkbox" :value="row.item"
            :disabled="!!busy || (row.item === 'database' && noBackup)" />
          <span>{{ t[row.item] }}
            <small v-if="row.item === 'changes' && report && report.changes.some(Boolean)">
              {{ t.added }} {{ report.changes[0] }} · {{ t.modified }} {{ report.changes[1] }} · {{ t.removed }} {{ report.changes[2] }} · {{ t.offline }} {{ report.changes[3] }}
            </small>
            <small v-if="row.item === 'database' && report?.broken.length">{{ report.broken.map(name => name + '.db').join(' · ') }} {{ noBackup ? t.noBackup : '' }}</small>
            <small v-if="row.count">{{ row.reread ? t.reread : t.cached }} · {{ t.estimate }} {{ row.seconds }}</small>
            <small v-if="row.item === 'vacuum' && report?.vacuumSpace">{{ t.space }} {{ sizeLabel(report.vacuumSpace) }}</small>
          </span>
          <strong v-if="row.count">{{ row.count }}<small v-if="row.bytes">{{ sizeLabel(row.bytes) }}</small></strong>
        </label>
      </section>
    </div>
    <div class="actions">
      <button v-if="busy === 'checking'" @click="stop">{{ t.stop }}</button>
      <template v-if="!busy">
        <button v-if="report" @click="save">{{ t.save }}</button>
        <button @click="check">{{ t.check }}</button>
        <button v-if="report?.findings.some(row => row.count)" class="primary" :disabled="!selected.length" @click="repair(false)">{{ t.fix }}</button>
      </template>
      <button :disabled="busy === 'running'" @click="close">{{ f.close }}</button>
    </div>
  </Sheet>
  <Sheet size="confirm" ref="confirm" label="rebuild-title" aria-describedby="rebuild-info">
    <template #title>{{ t.confirm }}</template>
    <p id="rebuild-info" class="scroll">{{ t.warning }}</p>
    <div class="actions">
      <button @click="confirm?.close()">{{ f.cancel }}</button>
      <button class="primary" @click="repair(true)">{{ t.confirm }}</button>
    </div>
  </Sheet>
</template>

<style scoped>
.health { width: min(580px, 94vw); }
.health h3 { margin: 18px 0 4px; color: var(--green); font-size: var(--text-base); }
.health label { display: flex; align-items: baseline; gap: 10px; padding: 7px 0; border-bottom: 1px solid var(--line); }
.health strong { margin-left: auto; text-align: end; }
.health small { display: block; color: var(--muted); font-size: var(--text-sm); font-weight: 400; }
.actions { display: flex; justify-content: flex-end; flex-wrap: wrap; gap: 8px; padding: 12px var(--inset); }
.actions button { padding: 6px 10px; }
</style>
