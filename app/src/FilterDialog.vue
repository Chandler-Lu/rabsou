<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { backend, type Folder, type SearchSpec } from './backend'
import { compileFilters, emptyFilters, extensions, folderLabels, formats, units, type Filters } from './filters'
import { filterText as t, folderText } from './messages'

const props = defineProps<{ roots: Folder[], value: Filters, generation: number, within: SearchSpec[] }>()
const emit = defineEmits<{ apply: [filters: Filters] }>()
const dialog = ref<HTMLDialogElement>()
const draft = ref(emptyFilters())
const labels = computed(() => folderLabels(props.roots))
const chosen = computed(() => extensions(draft.value.types))
const opened = ref(false)
const byRoot = ref<Record<number, string[]>>({})
const loadError = ref(false)
const available = computed(() => {
  const ids = draft.value.roots.length ? draft.value.roots : props.roots.map(root => root.id)
  return new Set(ids.flatMap(id => byRoot.value[id] ?? []))
})
const choices = computed(() => {
  const extra = [...available.value].filter(ext => ext && !formats.includes(ext)).sort()
  return [...formats.filter(ext => available.value.has(ext)), ...extra]
})
watch([opened, () => props.generation, () => draft.value.folders, () => props.within], async (_, __, cleanup) => {
  if (!opened.value) return
  let cancelled = false
  cleanup(() => { cancelled = true })
  byRoot.value = {}
  loadError.value = false
  try {
    const types = await backend.indexedTypes(props.generation, draft.value.folders, props.within.map(layer => layer.filter))
    if (!cancelled) {
      byRoot.value = types
      if (!available.value.has('')) draft.value.noExtension = false
    }
  } catch {
    if (!cancelled) loadError.value = true
  }
})
function adjustTypes() {
  const known = new Set(Object.values(byRoot.value).flat())
  draft.value.types = chosen.value.filter(ext => !known.has(ext) || available.value.has(ext)).join(', ')
  if (!available.value.has('')) draft.value.noExtension = false
}

const error = computed(() => {
  const result = compileFilters(draft.value)
  return typeof result === 'string' ? result : ''
})

watch(labels, folders => {
  draft.value.roots = draft.value.roots.filter(id => folders.some(root => root.id === id))
})

function show() {
  draft.value = { ...props.value, roots: [...props.value.roots] }
  opened.value = true
  dialog.value?.showModal()
}

function toggle(ext: string) {
  const types = new Set(chosen.value)
  if (!types.delete(ext)) types.add(ext)
  draft.value.types = [...types].join(', ')
}

function apply() {
  if (error.value) return
  const next = draft.value
  dialog.value?.close()
  emit('apply', {
    ...next, roots: [...next.roots], types: chosen.value.join(', '),
    min: next.min.trim(), max: next.max.trim(),
  })
}

defineExpose({ show })
</script>

<template>
  <dialog ref="dialog" @close="opened = false" class="filters" aria-labelledby="filter-title">
    <form @submit.prevent="apply">
      <div class="filter-title">
        <h2 id="filter-title">{{ t.heading }}</h2>
        <button type="button" :aria-label="t.close" @click="dialog?.close()">
          <svg viewBox="0 0 24 24"><path d="m6 6 12 12M6 18 18 6"/></svg>
        </button>
      </div>
      <div class="filter-fields">
        <label class="hide-similar">
          <input v-model="draft.hideSimilar" type="checkbox" />
          <span>{{ t.hideSimilar }}<small>{{ t.similarHint }}</small></span>
        </label>
        <fieldset>
          <legend>{{ t.folders }} <small>{{ t.all }}</small></legend>
          <div class="root-choices">
            <label v-for="root in labels" :key="root.id">
              <input v-model="draft.roots" @change="adjustTypes" type="checkbox" :value="root.id" />
              <span :title="root.label">{{ root.label }}</span>
            </label>
          </div>
        </fieldset>
        <fieldset>
          <legend>{{ t.types }}</legend>
          <div class="type-choices">
            <button v-for="ext in choices" :key="ext" type="button" :aria-pressed="chosen.includes(ext)"
              @click="toggle(ext)">{{ ext.toUpperCase() }}</button>
            <button v-if="available.has('')" type="button" :aria-pressed="draft.noExtension"
              @click="draft.noExtension = !draft.noExtension">{{ t.noExtension }}</button>
          </div>
          <small v-if="loadError" role="alert">{{ folderText.controlFailed }}</small>
          <input v-model="draft.types" class="field" :aria-label="t.extensions" :placeholder="t.placeholder" spellcheck="false" />
        </fieldset>
        <fieldset>
          <legend>{{ t.date }} <small>{{ t.local }}</small></legend>
          <div class="range">
            <input v-model="draft.since" type="date" class="field" :aria-label="t.since" />
            <span>{{ t.through }}</span>
            <input v-model="draft.until" type="date" class="field" :aria-label="t.until" />
          </div>
        </fieldset>
        <fieldset>
          <legend>{{ t.size }}</legend>
          <div class="range">
            <input v-model="draft.min" inputmode="decimal" class="field" :aria-label="t.min" :placeholder="t.min" />
            <span>{{ t.through }}</span>
            <input v-model="draft.max" inputmode="decimal" class="field" :aria-label="t.max" :placeholder="t.max" />
            <select v-model="draft.unit" class="field" :aria-label="t.units">
              <option v-for="(_, unit) in units" :key="unit">{{ unit }}</option>
            </select>
          </div>
        </fieldset>
      </div>
      <p v-if="error" role="alert">{{ error }}</p>
      <div class="filter-actions">
        <button type="button" @click="draft = emptyFilters()">{{ t.reset }}</button>
        <button type="button" @click="dialog?.close()">{{ t.cancel }}</button>
        <button class="primary" :disabled="!!error">{{ t.apply }}</button>
      </div>
    </form>
  </dialog>
</template>
