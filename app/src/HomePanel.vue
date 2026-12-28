<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { shallowRef, watch } from 'vue'
import FolderArt from './FolderArt.vue'
import { backend, searchPreferences, type HistoryRecord } from './backend'
import { interfaceText as t, searchText, toolsText } from './messages'

const props = defineProps<{ indexed: number, generation: number, temporary: boolean, nameOnly: boolean, regex: boolean, refresh: number }>()
const emit = defineEmits<{ run: [row: HistoryRecord], example: [text: string] }>()
const records = shallowRef<HistoryRecord[]>([])
watch([() => props.generation, () => props.refresh, () => props.temporary, () => searchPreferences.history], async (_, __, cleanup) => {
  let cancelled = false
  cleanup(() => { cancelled = true })
  records.value = []
  if (props.temporary) return
  const rows = await backend.historyList(100).catch(() => [])
  if (cancelled) return
  const saved = rows.filter(row => row.name)
  const recent = searchPreferences.history ? rows.filter(row => !row.name) : []
  records.value = [...saved, ...recent].slice(0, 6)
}, { immediate: true })
</script>

<template>
  <div class="home">
    <FolderArt home width="168" height="99" />
    <h2>{{ searchText.ready(indexed) }}</h2>
    <p v-if="regex || nameOnly">{{ regex ? searchText.regexGuide : searchText.nameGuide }}</p>
    <div class="lists">
      <div v-if="records.length" class="recent">
        <h3>{{ t.resume }}</h3>
        <button v-for="row in records" :key="row.id" :title="row.spec.text" @click="emit('run', row)">
          <span>{{ row.name ? '★ ' + row.name : row.spec.text }}</span>
          <small v-if="row.lastTotal != null">{{ row.lastTotal.toLocaleString('en-US') }} {{ t.files }}</small>
        </button>
      </div>
      <div>
        <h3 :title="toolsText.near">{{ t.examples }}</h3>
        <button v-for="[text, hint] in t.samples" :key="text" @click="emit('example', text)">
          <span>{{ text }}</span><small>{{ hint }}</small>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.home { margin: auto; width: min(584px, 100%); }
.home .folder-art { height: min(99px, 16vh); margin: 0 auto var(--space-3); }
.lists { margin-top: var(--space-5); display: flex; gap: clamp(16px, 4vw, 44px); text-align: left; justify-content: center; }
.lists > div { flex: 1; max-width: 290px; min-width: 0; }
h3, small { color: var(--muted); font-size: var(--text-sm); }
h3 { margin: 0 var(--space-2) var(--space-1); }
button { display: flex; align-items: center; justify-content: space-between; gap: var(--space-2); width: 100%; padding: 0 var(--space-2); min-height: 34px; border-radius: var(--radius-sm); text-align: left; }
button:hover, button:focus-visible { background: var(--active); }
span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
small { text-align: right; flex: none; max-width: 55%; }
@media (max-height: 525px) {
  .home .folder-art { height: 46px; margin-bottom: 0; }
  .lists { margin-top: var(--space-2); }
  button { min-height: var(--control-sm); }
}
@media (max-width: 470px) { .lists { flex-direction: column; align-items: stretch; } .lists > div { max-width: none; } }
</style>
