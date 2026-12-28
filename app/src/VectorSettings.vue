<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { backend, sizeLabel, type VectorUsage, type Folder, type Privacy, type VectorAction, type VectorProgress } from './backend'
import { vectorText as t, folderText, privacyText } from './messages'

type Rule = Privacy['roots'][number]
type Row = { folder: Folder, rule: Rule }
const props = defineProps<{
  folders: Row[], progress: Record<number, VectorProgress>, policy: Privacy['policy'],
  local?: Privacy['localEmbedding'], model?: string | null, disabled: boolean
}>()
const emit = defineEmits<{ changed: [id: number, grant: Rule['vectors']], warning: [message: string] }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const pending = ref<Row>()
const busy = ref(false)
const usage = ref<VectorUsage[]>([])
const clearing = ref<VectorUsage>()
const blocked = (row: Row) => props.local ? !props.local.ready : row.rule.mode === 'off'
function modelLabel(key: string) {
  if (key === props.model) return props.local?.name ?? props.policy.embedding.model
  return key.startsWith('local:') ? key.slice(6) : 'API · ' + key.slice(0, 12)
}
async function refresh() {
  try { usage.value = await backend.vectorStorage() }
  catch { emit('warning', privacyText.failed) }
}
onMounted(refresh)
watch(() => Object.values(props.progress).filter(p => p.done === p.total || p.stopped).map(p => p.model + p.root + "-" + p.parts).join("|"), () => { void refresh() })
async function requestClear(item: VectorUsage) {
  pending.value = undefined
  clearing.value = item
  await nextTick()
  dialog.value?.showModal()
}
async function clear(item: VectorUsage) {
  dialog.value?.close()
  busy.value = true
  emit('warning', '')
  try {
    await backend.clearVectors(item.model)
    await refresh()
  } catch (e) { emit('warning', typeof e === 'string' ? e : privacyText.failed) }
  finally { busy.value = false }
}
const rows = computed(() => props.folders.map(row => {
  const grant = row.rule.vectors
  const same = grant && grant.model === props.model
  const progress = props.progress[row.folder.id]
  const stats = same && progress?.model === props.model ? progress : undefined
  const paused = grant?.paused || stats?.stopped || (props.local && !props.local.ready)
  let label = stats ? t.progress(stats.done, stats.total, stats.parts) : t.waiting
  if (!paused && stats?.rate) label += ' · ' + t.rate(stats.rate.toFixed(1))
  if (!paused && stats?.seconds) label += ' · ' + t.remaining(Math.ceil(stats.seconds / 60))
  const status = !grant ? t.off : !same ? t.changed : paused ? t.paused + (stats ? ' · ' + label : '') : label
  return { row, same, status, paused }
}))
async function ask(row: Row) {
  if (props.local) return change(row, 'enable')
  clearing.value = undefined
  pending.value = row
  await nextTick()
  dialog.value?.showModal()
}

async function change(row: Row, action: VectorAction) {
  if (busy.value) return
  dialog.value?.close()
  busy.value = true
  emit('warning', '')
  try {
    const current = action === 'disable' || action === 'pause' ? row.rule.vectors?.model : props.model
    const saved = await backend.setVectors(row.rule.identity, current ?? '', action)
    emit('changed', row.folder.id, saved.roots.find(r => r.identity === row.rule.identity)?.vectors)
  } catch (e) { emit('warning', typeof e === 'string' ? e : privacyText.failed) }
  finally { busy.value = false }
}
</script>

<template>
  <div class="stack divider vectors">
    <strong>{{ t.title }}</strong>
    <p>{{ local ? local.ready ? t.local : t.unavailable : disabled || !model ? t.save : t.explain }}</p>
    <div v-for="{ row, same, status, paused } in rows" :key="row.rule.identity" class="line folder-vector">
      <div class="folder-info">
        <bdi :title="row.folder.path">{{ row.folder.label }}</bdi>
        <small role="status">{{ status }}</small>
      </div>
      <div class="controls">
        <button v-if="!same" class="link enable" :disabled="busy || disabled || !model || blocked(row)"
          @click="ask(row)">{{ t.enable }}</button>
        <button v-else-if="paused" class="link resume" :disabled="busy || disabled || blocked(row)"
          @click="change(row, 'resume')">{{ t.resume }}</button>
        <button v-else class="link pause" :disabled="busy" @click="change(row, 'pause')">{{ t.pause }}</button>
        <button v-if="row.rule.vectors" class="link disable" :disabled="busy" @click="change(row, 'disable')">{{ t.disable }}</button>
      </div>
    </div>
    <template v-if="usage.length">
      <strong>{{ t.storage }}</strong>
      <p>{{ t.keep }}</p>
      <div v-for="item in usage" :key="item.model" class="line folder-vector">
        <div class="folder-info">
          <bdi>{{ modelLabel(item.model) }}</bdi>
          <small>{{ sizeLabel(item.bytes) }}</small>
        </div>
        <button class="link clear-model" :disabled="busy" @click="requestClear(item)">{{ t.clear }}</button>
      </div>
    </template>
  </div>
  <Teleport to="body">
    <Sheet size="confirm" ref="dialog" class="vector-confirm" label="vector-heading">
    <template #title>{{ clearing ? t.clearConfirm : t.confirm }}</template>
      <div v-if="pending" class="scroll">
        <bdi>{{ pending.folder.path }}</bdi>
        <p class="caution">{{ t.warning }}</p>
        <div class="stack"><strong>{{ policy.embedding.model }}</strong><bdi>{{ policy.embedding.endpoint }}</bdi></div>
      </div>
      <div v-if="clearing" class="scroll">
        <strong>{{ modelLabel(clearing.model) }} · {{ sizeLabel(clearing.bytes) }}</strong>
        <p>{{ t.keep }}</p>
      </div>
      <div class="actions">
        <button autofocus @click="dialog?.close()">{{ folderText.cancel }}</button>
        <button v-if="clearing" class="primary danger" :disabled="busy" @click="clear(clearing)">{{ t.clear }}</button>
        <button v-if="pending" class="primary" :disabled="disabled || busy" @click="change(pending, 'enable')">{{ t.yes }}</button>
      </div>
    </Sheet>
  </Teleport>
</template>

<style scoped>
.folder-info bdi, small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.controls { display: flex; flex-wrap: wrap; gap: 8px; justify-content: flex-end; }
.controls button { flex: none; }
.folder-vector { flex-wrap: wrap; }
.vector-confirm { overflow-wrap: anywhere; }
</style>
