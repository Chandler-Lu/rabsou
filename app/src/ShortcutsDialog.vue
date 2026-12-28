<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { computed, ref } from 'vue'
import { keyboardText as t, folderText, previewText, toolsText } from './messages'

defineProps<{ embedded?: boolean }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const mod = navigator.platform.includes('Mac') ? '⌘' : 'Ctrl'
const keys = computed(() => [
  ['F6', t.regions], [mod + ' + F', t.focus], [mod + ' + S', toolsText.saveSearch],
  [mod + ' + Shift + F', toolsText.within], [mod + ' + Shift + Backspace', t.back],
  [mod + ' + Shift + D', toolsText.facets], [mod + ' + Shift + E', toolsText.export],
  ['↑ ↓ · PageUp / PageDown', t.navigate], ['Home / End', t.bounds], ['Enter', previewText.open],
  ['Shift + F10 / ⌘ .', t.more], ['F3 / Shift + F3', previewText.next + ' / ' + previewText.previous],
  ['Shift + ← ↑ → ↓', t.select], ['Alt + ↑ ↓', t.move], ['?', t.title], ['Esc', folderText.close],
])
defineExpose({ show: () => dialog.value?.showModal() })
</script>

<template>
  <Sheet size="form" class="shortcuts sheet" ref="dialog" :page="embedded" :label="embedded ? 'shortcut-page-title' : 'shortcut-title'" >
    <template #title>{{ t.title }}</template>
    <dl class="scroll" tabindex="0">
      <template v-for="[key, label] in keys" :key="key"><dt><kbd>{{ key }}</kbd></dt><dd>{{ label }}</dd></template>
    </dl>
  </Sheet>
</template>

<style scoped>
.sheet dl.scroll { display: grid; grid-template-columns: minmax(110px, 1fr) 1.4fr; gap: 12px; margin: 0; }
dd { margin: 0; }
</style>
