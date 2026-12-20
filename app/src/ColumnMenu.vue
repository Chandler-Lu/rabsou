<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { nextTick, ref, watch } from 'vue'
import { toolsText as t } from './messages'

defineProps<{ facets: boolean, preview: boolean }>()
const emit = defineEmits<{ toggleFacets: [], togglePreview: [] }>()
const root = ref<HTMLElement>()
const trigger = ref<HTMLButtonElement>()
const open = ref(false)

function outside(event: Event) {
  if (!root.value?.contains(event.target as Node)) open.value = false
}
watch(open, (visible, _, cleanup) => {
  if (!visible) return
  document.addEventListener('pointerdown', outside, true)
  document.addEventListener('focusin', outside, true)
  cleanup(() => {
    document.removeEventListener('pointerdown', outside, true)
    document.removeEventListener('focusin', outside, true)
  })
})

async function show() {
  open.value = true
  await nextTick()
  root.value?.querySelector('input')?.focus()
}
function close() {
  open.value = false
  trigger.value?.focus()
}
</script>

<template>
  <div ref="root" class="columns" @keydown.esc.stop.prevent="close">
    <button ref="trigger" class="column-toggle" :aria-expanded="open" aria-controls="column-options"
      @click="trigger?.focus(); open = !open" @keydown.down.prevent="show">
      <svg class="column-icon" viewBox="0 0 24 20" aria-hidden="true">
        <path v-if="facets" class="enabled" d="M2 3h6v14H2z"/>
        <path v-if="preview" class="enabled" d="M16 3h6v14h-6z"/>
        <rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 3v14M16 3v14"/>
      </svg>
      {{ t.columns }}
      <svg class="chevron" viewBox="0 0 16 16" aria-hidden="true"><path d="m3 6 5 5 5-5"/></svg>
    </button>
    <div v-show="open" id="column-options" role="group" :aria-label="t.columns">
      <label><input type="checkbox" :checked="facets" @change="emit('toggleFacets')" />{{ t.facetColumn }}</label>
      <label><input type="checkbox" :checked="preview" @change="emit('togglePreview')" />{{ t.previewColumn }}</label>
    </div>
  </div>
</template>

<style scoped>
.columns { position: relative; }
.column-icon { width: 19px; }
.enabled { fill: currentColor; stroke: none; opacity: .35; }
.chevron { width: 12px; }
[aria-expanded=true] .chevron { transform: rotate(180deg); }
#column-options {
  position: absolute; right: 0; top: calc(100% + 7px); z-index: 8;
  min-width: 136px; width: max-content; padding: 5px; color: var(--ink); font-size: 13px;
  background: var(--paper); border: 1px solid var(--line); border-radius: 9px;
  box-shadow: 0 8px 28px #061a2024, 0 2px 6px #061a200d;
}
label { display: flex; align-items: center; gap: 9px; padding: 8px 11px; border-radius: 5px; }
label:hover { background: var(--active); }
</style>
