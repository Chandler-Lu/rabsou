<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { interfaceText as t } from './messages'
import Icon from './Icon.vue'

defineProps<{ items: { key: string, text: string }[] }>()
const open = ref(false)
const bar = ref<HTMLElement>()
const button = ref<HTMLButtonElement>()
function outside(event: Event) {
  if (!bar.value?.contains(event.target as Node)) open.value = false
}
onMounted(() => {
  document.addEventListener('pointerdown', outside)
  document.addEventListener('focusin', outside)
})
onUnmounted(() => {
  document.removeEventListener('pointerdown', outside)
  document.removeEventListener('focusin', outside)
})
</script>

<template>
  <div class="notices" ref="bar" @keydown.esc.stop.prevent="open = false; button?.focus()">
    <button ref="button" :aria-expanded="open" aria-controls="notice-list" :title="items[0].text" @click="open = !open">
      <span :key="items[0].key" :role="['problem','notice'].includes(items[0].key) ? 'alert' : 'status'">{{ items[0].text }}</span>
      <b v-if="items.length > 1">{{ t.more.replace('{n}', String(items.length - 1)) }}</b>
      <Icon name="down" />
    </button>
    <div v-show="open" id="notice-list" role="group" :aria-label="t.notices"><slot /></div>
  </div>
</template>

<style scoped>
.notices { min-width: 0; flex: 1; }
.notices > button { display: flex; align-items: center; color: var(--warning); gap: var(--space-1); max-width: 100%; height: var(--control-sm); }
.notices span { white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
.notices b { flex: none; }
.notices svg { width: 14px; }
#notice-list { position: absolute; z-index: var(--z-menu); left: var(--space-3); top: 100%; width: min(520px, 94vw); max-height: 50vh; overflow: auto; border-radius: var(--radius-md); background: var(--paper); box-shadow: var(--shadow-pop); }
#notice-list :deep(aside) { flex-wrap: wrap; gap: var(--space-2); padding: var(--space-3); overflow-wrap: anywhere; border-bottom: 1px solid var(--line); }
#notice-list :deep(progress) { margin: 0; }
</style>
