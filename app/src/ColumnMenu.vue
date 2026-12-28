<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Icon from './Icon.vue'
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
      <Icon name="columns" class="column-icon" :facets="facets" :preview="preview" />
      {{ t.columns }}
      <Icon name="down" class="chevron" />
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
.chevron { width: 12px; }
[aria-expanded=true] .chevron { transform: rotate(180deg); }
#column-options {
  position: absolute; right: 0; top: calc(100% + 7px); z-index: var(--z-menu);
  min-width: 136px; width: max-content; padding: 5px; color: var(--ink); font-size: var(--text-base);
  background: var(--paper); border: 1px solid var(--line); border-radius: var(--radius-md);
  box-shadow: var(--shadow-pop);
}
label { display: flex; align-items: center; gap: 9px; padding: 8px 11px; border-radius: var(--radius-sm); }
label:hover { background: var(--active); }
</style>
