<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { ref } from 'vue'
import { toolsText as t } from './messages'
import { backend, type SynonymGroup } from './backend'
import { feedback } from './locales/feedback'
const dialog = ref<InstanceType<typeof Sheet>>()
const rows = ref<{ words: string, note: string, enabled: boolean }[]>([])
const error = ref('')
const busy = ref(false)
const emit = defineEmits<{ changed: [] }>()
function apply(groups: SynonymGroup[]) {
  rows.value = groups.map(g => ({ words: g.terms.join(', '), note: g.note ?? '', enabled: g.enabled }))
}
function add() { rows.value.push({ words: '', note: '', enabled: true }) }
async function action(kind: 'load' | 'save' | 'import' | 'export') {
  busy.value = true
  error.value = ''
  try {
    if (kind === 'load') {
      apply(await backend.synonymsList())
      if (!rows.value.length) add()
      dialog.value?.showModal()
      return
    }
    apply(await backend.synonymsSave(rows.value.filter(r => r.words.trim()).map(r => ({
      enabled: r.enabled, note: r.note || null, terms: r.words.split(/[,，]/).map(w => w.trim()).filter(Boolean),
    }))))
    emit('changed')
    if (kind === 'export') await backend.synonymsExport()
    if (kind === 'import' && await backend.synonymsImport() != null) {
      apply(await backend.synonymsList())
      emit('changed')
    }
    if (kind === 'save') dialog.value?.close()
  } catch (e) { error.value = String(e); dialog.value?.showModal() }
  finally { busy.value = false }
}
defineExpose({ show: () => action('load') })
</script>
<template>
  <Sheet page size="form" ref="dialog" label="syn-title">
    <template #title>{{ t.edit }}</template>
    <div class="scroll">
      <p>{{ t.group }}</p>
      <div class="line" v-for="(row,i) of rows" :key="i">
        <input type="checkbox" v-model="row.enabled" :aria-label="row.words || t.synonyms" />
        <input v-model="row.words" :aria-label="t.group" style="flex: 2" />
        <input v-model="row.note" :placeholder="t.note" :aria-label="t.note" style="flex: 1"/>
        <button @click="rows.splice(i,1)" :aria-label="t.remove">×</button>
      </div>
      <button @click="add">＋ {{ t.add }}</button>
      <div class="line">
        <button :disabled="busy" @click="action('import')">{{ t.importList }}</button>
        <button :disabled="busy" @click="action('export')">{{ t.export }}</button>
      </div>
    </div>
    <p role="alert" v-if="error">{{ feedback(error) }}</p>
    <div class="actions">
      <button @click="dialog?.close()">{{ t.cancel }}</button>
      <button :disabled="busy" class="primary" @click="action('save')">{{ t.save }}</button>
    </div>
  </Sheet>
</template>
