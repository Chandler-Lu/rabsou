<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { ref } from 'vue'
import { feedback } from './locales/feedback'
import { backend, type CustomModel, type LocalModel, type ModelKind, type ModelProgress, type Models } from './backend'
import { modelText as t, privacyText } from './messages'
import CustomModelForm from './CustomModelForm.vue'

const dialog = ref<HTMLDialogElement>()
const status = ref<Models>()
const progress = ref<ModelProgress>()
const error = ref('')
const busy = ref(false)
const downloading = ref('')
const stopping = ref(false)
const removing = ref('')
const adding = ref<ModelKind>()
const groups: ModelKind[] = ['ocr', 'embedding']
const failed = (e: unknown) => { error.value = typeof e === 'string' ? e : t.error }

async function update(action: () => Promise<Models>) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  removing.value = ''
  try {
    status.value = await action()
    adding.value = undefined
  } catch (e) {
    failed(e)
    try { status.value = await backend.models() } catch { /* 保留原错误 */ }
  } finally { busy.value = false }
}

async function show() {
  dialog.value?.showModal()
  if (busy.value) return
  adding.value = undefined
  status.value = undefined
  await update(backend.models)
}
function select(kind: ModelKind, id: string | null) {
  return update(() => backend.setModel(kind, id))
}
function add(input: CustomModel) {
  return update(() => backend.addModel(input))
}
async function download(model: LocalModel) {
  if (busy.value) return
  stopping.value = false
  downloading.value = model.id
  try {
    await update(() => backend.downloadModel(model.kind, model.id, data => { progress.value = data }))
  } finally { downloading.value = ''; progress.value = undefined }
}
async function stop() {
  stopping.value = true
  try { await backend.stopModel() } catch (e) { failed(e); stopping.value = false }
}
async function need() {
  if (busy.value || dialog.value?.open) return
  try {
    const data = await backend.models()
    if (busy.value || dialog.value?.open) return
    status.value = data
    const current = data.models.find(m => m.kind === 'ocr' && m.id === data.ocr)
    if (!current || current.source !== 'builtin' || current.state === 'ready') return
    await download(current)
    return error.value
  } catch { return t.error }
}
defineExpose({ show, need })
</script>

<template>
  <dialog ref="dialog" class="models sheet" aria-labelledby="models-heading" @close="adding = undefined">
    <div class="heading">
      <h2 id="models-heading">{{ adding ? t.groups[adding] : t.title }}</h2>
      <button @click="dialog?.close()">{{ privacyText.close }}</button>
    </div>
    <div :key="adding || 'list'" class="scroll">
      <p v-if="!status && !error">{{ t.loading }}</p>
      <CustomModelForm v-if="status && adding" :kind="adding" :models="status.models" :busy="busy"
        @save="add" @failed="failed" @cancel="adding = undefined; error = ''" />
      <template v-else-if="status">
        <fieldset v-for="kind in groups" :key="kind" :disabled="busy" class="stack" :class="kind">
          <legend>{{ t.groups[kind] }}</legend>
          <p>{{ t.usage[kind] }}</p>
          <p v-if="kind === 'embedding' && status.embedding" class="caution">{{ t.selectionHint }}</p>
          <label v-if="kind === 'embedding'" class="none">
            <input type="radio" name="embedding" :checked="status.embedding === null" @change="select('embedding', null)" />
            {{ t.none }}
          </label>
          <section v-for="m in status.models.filter(item => item.kind === kind)" :key="m.id" class="entry">
            <div class="line">
              <label class="option">
                <input type="radio" :name="kind" :value="m.id" :checked="status[kind] === m.id"
                  :disabled="m.state !== 'ready' && m.state !== 'changed' && !(kind === 'ocr' && m.source === 'builtin')"
                  @change="select(kind, m.id)" />
                <span>{{ m.name }}<small v-if="kind === 'ocr' && m.source === 'builtin'">{{ m.id === 'medium' ? t.high : t.light }}</small></span>
              </label>
              <button v-if="m.source === 'builtin' && m.state !== 'ready'" class="link download" :aria-label="t.get + ' · ' + m.name" @click="download(m)">
                {{ m.state === 'incomplete' ? t.retry : t.get }}
              </button>
              <button v-if="m.state !== 'missing'" class="link remove" :aria-label="t.remove + ' · ' + m.name" @click="removing = m.id">{{ t.remove }}</button>
            </div>
            <div class="meta">
              <small :class="{ caution: m.reason || m.state === 'changed' }">{{ t.states[downloading === m.id ? 'downloading' : m.state] }}</small>
              <small>{{ m.state === 'incomplete' ? t.size(m.received) + ' / ' : '' }}{{ t.size(m.total) }} · {{ t.sources[m.source] }}</small>
              <small v-if="m.source !== 'builtin' && !m.checked">{{ t.unverified }}</small>
              <button v-if="m.state === 'changed'" class="link" @click="select(kind, m.id)">{{ t.use }}</button>
            </div>
            <small v-if="m.reason" class="caution">{{ feedback(m.reason) }}</small>
            <details v-if="m.assets.length">
              <summary>{{ t.files }}</summary>
              <code v-for="a in m.assets" :key="a.name">{{ kind === 'embedding' && a.name.endsWith('.onnx') ? 'onnx/' : '' }}{{ a.name }}</code>
              <button class="link open-download" @click="backend.openModelPage(kind, m.id).catch(failed)">{{ t.page }} ↗</button>
            </details>
            <div v-if="removing === m.id" class="line confirm">
              <small>{{ m.source === 'path' ? t.keep : t.erase }}</small>
              <button @click="removing = ''">{{ t.back }}</button>
              <button class="caution" @click="update(() => backend.removeModel(kind, m.id))">{{ t.remove }}</button>
            </div>
          </section>
          <button class="link add" @click="adding = kind; error = ''; removing = ''">＋ {{ t.add }}</button>
        </fieldset>
      </template>
    </div>
    <p v-if="error" role="alert">{{ feedback(error) }}</p>
    <div v-if="downloading" class="actions transfer" role="status">
      <div>
        <small>{{ progress?.done && progress.done === progress.total ? t.verifying : progress?.name || t.states.downloading }}</small>
        <progress :value="progress?.done" :max="progress?.total || 1" :aria-label="t.title" />
      </div>
      <button :disabled="stopping" @click="stop">{{ stopping ? t.stop : t.cancel }}</button>
    </div>
    <div v-else-if="!adding" class="actions">
      <button :disabled="busy" @click="update(backend.models)">{{ busy ? t.verifying : t.refresh }}</button>
    </div>
  </dialog>
</template>

<style scoped>
.models { width: min(570px, calc(100vw - 32px)); }
legend { font-weight: 600; padding: 0 0 6px; }
.entry { padding: 10px 12px; border: 1px solid var(--line); border-radius: 9px; }
.entry:has(:checked) { background: var(--active); }
.option, .none, .meta { display: flex; align-items: center; gap: 8px; }
.option, .transfer div, .confirm small { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.option small { margin-inline-start: 6px; }
.meta { flex-wrap: wrap; gap: 0 10px; }
.meta, details, .entry > small { margin-inline-start: 22px; }
details { margin-top: 6px; }
code { display: block; }
.add { align-self: start; }
.confirm { padding-top: 8px; }
progress { width: 100%; margin: 0; }
</style>
