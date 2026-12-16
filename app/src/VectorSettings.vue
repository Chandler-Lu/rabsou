<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { backend, type Folder, type Privacy, type VectorAction, type VectorProgress } from './backend'
import { vectorText as t, folderText, privacyText } from './messages'

type Rule = Privacy['roots'][number]
type Row = { folder: Folder, rule: Rule }
const props = defineProps<{
  folders: Row[], progress: Record<number, VectorProgress>, policy: Privacy['policy'],
  model?: string | null, disabled: boolean
}>()
const emit = defineEmits<{ changed: [id: number, grant: Rule['vectors']], warning: [message: string] }>()
const dialog = ref<HTMLDialogElement>()
const pending = ref<Row>()
const busy = ref(false)
const rows = computed(() => props.folders.map(row => {
  const grant = row.rule.vectors
  const same = grant && grant.model === props.model
  const stats = same ? props.progress[row.folder.id] : undefined
  const paused = grant?.paused || stats?.stopped
  const label = stats ? t.progress(stats.done, stats.total, stats.parts) : t.waiting
  const status = !grant ? t.off : !same ? t.changed : paused ? t.paused + (stats ? ' · ' + label : '') : label
  return { row, same, status, paused }
}))
async function ask(row: Row) {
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
    <p>{{ disabled || !model ? t.save : t.explain }}</p>
    <div v-for="{ row, same, status, paused } in rows" :key="row.rule.identity" class="line folder-vector">
      <div class="folder-info">
        <bdi :title="row.folder.path">{{ row.folder.label }}</bdi>
        <small role="status">{{ status }}</small>
      </div>
      <div class="controls">
        <button v-if="!same" class="link enable" :disabled="busy || disabled || !model || row.rule.mode === 'off'"
          @click="ask(row)">{{ t.enable }}</button>
        <button v-else-if="paused" class="link resume" :disabled="busy || disabled || row.rule.mode === 'off'"
          @click="change(row, 'resume')">{{ t.resume }}</button>
        <button v-else class="link pause" :disabled="busy" @click="change(row, 'pause')">{{ t.pause }}</button>
        <button v-if="row.rule.vectors" class="link disable" :disabled="busy" @click="change(row, 'disable')">{{ t.disable }}</button>
      </div>
    </div>
  </div>
  <Teleport to="body">
    <dialog ref="dialog" class="sheet vector-confirm" aria-labelledby="vector-heading">
      <div class="heading"><h2 id="vector-heading">{{ t.confirm }}</h2></div>
      <div v-if="pending" class="scroll">
        <bdi>{{ pending.folder.path }}</bdi>
        <p class="caution">{{ t.warning }}</p>
        <div class="stack"><strong>{{ policy.embedding.model }}</strong><bdi>{{ policy.embedding.endpoint }}</bdi></div>
      </div>
      <div class="actions">
        <button autofocus @click="dialog?.close()">{{ folderText.cancel }}</button>
        <button v-if="pending" class="primary" :disabled="disabled || busy" @click="change(pending, 'enable')">{{ t.yes }}</button>
      </div>
    </dialog>
  </Teleport>
</template>

<style scoped>
.folder-info bdi, small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.controls { display: flex; flex-wrap: wrap; gap: 8px; justify-content: flex-end; }
.controls button { flex: none; }
.folder-vector { flex-wrap: wrap; }
.vector-confirm { overflow-wrap: anywhere; }
</style>
