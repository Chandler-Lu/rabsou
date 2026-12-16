<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, ref } from 'vue'
import { backend, type Model, type ModelProgress, type Models } from './backend'
import { modelText as t, privacyText } from './messages'

const dialog = ref<HTMLDialogElement>()
const status = ref<Models>()
const progress = ref<ModelProgress>()
const error = ref('')
const active = ref(false)
const changing = ref(false)
const stopping = ref(false)
const names: Model[] = ['medium', 'small']
const index = computed(() => status.value?.preferences.model === 'small' ? 1 : 0)
const failed = (e: unknown) => { error.value = typeof e === 'string' ? e : t.error }

async function show() {
  dialog.value?.showModal()
  if (active.value || changing.value) return
  error.value = ''
  status.value = undefined
  try { status.value = await backend.models() } catch (e) { failed(e) }
}

async function select(model: Model, download: boolean) {
  if (!status.value || changing.value || active.value) return
  changing.value = true
  error.value = ''
  try {
    await backend.setModel({ model, download })
    status.value.preferences = { model, download }
  } catch (e) { failed(e) }
  finally { changing.value = false }
}

async function install(local: boolean) {
  if (!status.value || active.value || changing.value) return
  error.value = ''
  active.value = true
  stopping.value = false
  try {
    const paths = local ? await backend.choose() : []
    if (local && !paths.length) return
    if (paths.length > 1) { error.value = t.one; return }
    status.value = await backend.installModel(status.value.preferences.model, paths[0] ?? null, data => { progress.value = data })
  } catch (e) { failed(e) }
  finally { active.value = false; progress.value = undefined }
}

async function stop() {
  stopping.value = true
  try { await backend.stopModel() } catch (e) { failed(e); stopping.value = false }
}
async function need() {
  if (active.value || changing.value || dialog.value?.open) return
  try {
    const data = await backend.models()
    if (!data.preferences.download || data.ready[data.preferences.model === 'medium' ? 0 : 1]) return
    status.value = data
    await install(false)
    return error.value
  } catch { return t.error }
}
defineExpose({ show, need })
</script>

<template>
  <dialog ref="dialog" class="models" aria-labelledby="models-heading">
    <div class="row">
      <h2 id="models-heading">{{ t.title }}</h2>
      <button @click="dialog?.close()">{{ privacyText.close }}</button>
    </div>
    <p v-if="!status && !error">{{ t.loading }}</p>
    <template v-if="status">
      <fieldset :disabled="active || changing">
        <label v-for="(model, i) in names" :key="model" class="row option">
          <input type="radio" name="model" :value="model" :checked="i === index" @change="select(model, status.preferences.download)" />
          <span>{{ i ? t.light : t.high }} · PP-OCRv6 {{ model }}<small>{{ status.ready[i] ? t.installed : t.missing }}</small></span>
          <small>{{ t.size(status.assets[i]!.reduce((n, file) => n + file.size, 0)) }}</small>
        </label>
        <label class="row permit">
          <input type="checkbox" :checked="status.preferences.download" @change="select(status.preferences.model, !status.preferences.download)" />{{ t.download }}
        </label>
        <p>{{ t.explain }}{{ t.note }}</p>
        <details>
          <summary>{{ t.import }}</summary>
          <p>{{ t.pick }}</p>
          <code v-for="asset in status.assets[index]" :key="asset.name">{{ asset.name }}</code>
        </details>
      </fieldset>
      <div v-if="active" class="row transfer" role="status">
        <div>
          <small>{{ progress?.done && progress.done === progress.total ? t.verifying : progress?.name }}</small>
          <progress :value="progress?.done" :max="progress?.total || 1" :aria-label="t.title" />
        </div>
        <button :disabled="stopping" @click="stop">{{ stopping ? t.stop : t.cancel }}</button>
      </div>
      <div v-else-if="!status.ready[index]" class="row buttons">
        <button :disabled="changing" @click="install(true)">{{ t.import }}</button>
        <button class="primary" :disabled="changing || !status.preferences.download" @click="install(false)">{{ error ? t.retry : t.get }}</button>
      </div>
      <p v-else class="ready" role="status">{{ t.done }}</p>
    </template>
    <p v-if="error" role="alert">{{ error }}</p>
  </dialog>
</template>

<style scoped>
dialog { color: var(--ink); width: min(460px, 92vw); max-height: 92vh; }
.row { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
fieldset { border: none; padding: 0; min-width: 0; }
label { margin-top: 12px; }
input { accent-color: var(--green); }
span, .transfer div { flex: 1; }
.option { padding: 10px; border: 1px solid var(--line); border-radius: 9px; }
.option:has(:checked) { background: var(--active); border-color: var(--green); }
small, p, code { display: block; font-size: 12px; color: var(--muted); }
code { padding-top: 4px; }
.permit { justify-content: flex-start; }
details { margin-top: 13px; border-top: 1px solid var(--line); padding-top: 12px; }
summary { cursor: pointer; }
.buttons, .transfer, .ready { margin-top: 16px; }
button, .ready, summary { color: var(--green); }
button:disabled { opacity: .5; }
progress { width: 100%; margin: 0; }
[role=alert] { color: var(--warning); }
@media(max-height: 500px) {
  dialog { padding-block: 14px; }
  .option { padding-block: 5px; margin-top: 6px; }
  details, .buttons, .transfer { margin-top: 8px; }
}
</style>
