<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { ref, shallowRef, watch } from 'vue'
import { backend, sizeLabel, type DuplicateGroup } from './backend'
import { duplicatesText as t, previewText as pt, locale } from './messages'
import { feedback } from './locales/feedback'

const props = defineProps<{ generation: number, queryId?: number }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const groups = shallowRef<DuplicateGroup[]>([])
const message = ref('')
const busy = ref(false)
const scope = ref<'project' | 'results'>('project')
const limit = ref(30)
let token = 0
async function refresh() {
  const id = ++token
  busy.value = true
  message.value = ''
  groups.value = []
  limit.value = 30
  try {
    const rows = await backend.duplicateGroups(props.generation, scope.value, props.queryId)
    if (id === token) groups.value = rows
  } catch (e) { if (id === token) message.value = String(e) }
  finally { if (id === token) busy.value = false }
}
function show() {
  scope.value = props.queryId == null ? 'project' : 'results'
  dialog.value?.showModal()
  void refresh()
}
watch(() => [props.generation, props.queryId], () => { if (dialog.value?.open) dialog.value.close() })
async function action(id: number, reveal: boolean) {
  try { await (reveal ? backend.reveal : backend.open)(id, props.generation) }
  catch (e) { message.value = String(e) }
}
defineExpose({ show })
</script>
<template>
  <Sheet size="content" ref="dialog" class="duplicates" label="dupe-title" @close="token++">
    <template #title>{{ t.title }}</template>
    <template #tools>
      <select v-model="scope" :aria-label="t.scope" @change="refresh">
        <option value="project">{{ t.project }}</option>
        <option value="results" :disabled="queryId == null">{{ t.results }}</option>
      </select>
    </template>
    <div class="scroll">
      <p>{{ t.hint }}</p>
      <p v-if="busy" role="status">{{ t.loading }}</p>
      <p v-else-if="!groups.length && !message">{{ t.empty }}</p>
      <section v-for="group of groups.slice(0, limit)" :key="group.copies[0].fileId" class="stack divider">
        <strong>{{ group.copies.length }} × {{ sizeLabel(group.copies[0].size) }} · {{ t.space }} {{ sizeLabel(group.savings) }}</strong>
        <div v-for="item in group.copies" :key="item.fileId" class="line">
          <span>{{ item.path }}<small>{{ new Date(item.mtime).toLocaleString(locale) }}</small></span>
          <button @click="action(item.fileId, false)">{{ pt.open }}</button>
          <button @click="action(item.fileId, true)">{{ pt.reveal }}</button>
        </div>
      </section>
      <button v-if="groups.length > limit" @click="limit += 30">{{ t.more }}</button>
    </div>
    <div class="actions"><span role="alert">{{ feedback(message) }}</span><button class="primary" @click="dialog?.close()">{{ t.close }}</button></div>
  </Sheet>
</template>
<style scoped>
.duplicates { width: min(760px, 94vw); }
.duplicates .line span { overflow-wrap: anywhere; flex: 1; }
small { display: block; color: var(--muted); }
</style>
