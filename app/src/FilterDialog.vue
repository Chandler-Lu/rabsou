<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { Folder } from './backend'
import { compileFilters, emptyFilters, extensions, folderLabels, formats, units, type Filters } from './filters'
import { filterText as t } from './messages'

const props = defineProps<{ roots: Folder[], value: Filters }>()
const emit = defineEmits<{ apply: [filters: Filters] }>()
const dialog = ref<HTMLDialogElement>()
const draft = ref(emptyFilters())
const labels = computed(() => folderLabels(props.roots))
const chosen = computed(() => extensions(draft.value.types))
const error = computed(() => {
  const result = compileFilters(draft.value)
  return typeof result === 'string' ? result : ''
})

watch(labels, folders => {
  draft.value.roots = draft.value.roots.filter(id => folders.some(root => root.id === id))
})

function show() {
  draft.value = { ...props.value, roots: [...props.value.roots] }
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
  <dialog ref="dialog" class="filters" aria-labelledby="filter-title">
    <form @submit.prevent="apply">
      <div class="filter-title">
        <h2 id="filter-title">{{ t.heading }}</h2>
        <button type="button" :aria-label="t.close" @click="dialog?.close()">
          <svg viewBox="0 0 24 24"><path d="m6 6 12 12M6 18 18 6"/></svg>
        </button>
      </div>
      <div class="filter-fields">
        <fieldset>
          <legend>{{ t.folders }} <small>{{ t.all }}</small></legend>
          <div class="root-choices">
            <label v-for="root in labels" :key="root.id">
              <input v-model="draft.roots" type="checkbox" :value="root.id" />
              <span :title="root.label">{{ root.label }}</span>
            </label>
          </div>
        </fieldset>
        <fieldset>
          <legend>{{ t.types }}</legend>
          <div class="type-choices">
            <button v-for="ext in formats" :key="ext" type="button" :aria-pressed="chosen.includes(ext)"
              @click="toggle(ext)">{{ ext.toUpperCase() }}</button>
            <button type="button" :aria-pressed="draft.noExtension"
              @click="draft.noExtension = !draft.noExtension">{{ t.noExtension }}</button>
          </div>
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
