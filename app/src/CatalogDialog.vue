<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { backend, type CatalogItem, type Status } from './backend'
import { folderText as t, failureText, previewText } from './messages'

const props = defineProps<{ status: Status, paused: boolean }>()
const dialog = ref<HTMLDialogElement>()
const list = ref<HTMLElement>()
const failed = ref(false)
const offset = ref(0)
const items = ref<CatalogItem[]>([])
const total = computed(() => failed.value ? props.status.failed.length : props.status.indexed)
const message = ref('')
const busy = ref(false)
const waiting = ref<number>()
let request = 0

function path(entry: CatalogItem) {
  const root = props.status.roots.find(r => r.id === entry.root)
  return root ? root.path + (root.path.includes('\\') ? '\\' : '/') + entry.relative : entry.relative
}

async function load(start: number) {
  const ticket = ++request
  message.value = ''
  busy.value = true
  offset.value = start
  items.value = []
  try {
    const data = await backend.catalog(props.status.generation, failed.value, start)
    if (ticket === request) {
      items.value = data
      list.value?.scrollTo(0, 0)
    }
  } catch (error) {
    if (ticket === request) message.value = typeof error === 'string' ? error : t.listError
  } finally {
    if (ticket === request) busy.value = false
  }
}

function show(unindexed: boolean) {
  failed.value = unindexed
  dialog.value?.showModal()
  void load(0)
}

async function act(item: CatalogItem, retry: boolean) {
  message.value = ''
  try {
    if (retry) {
      waiting.value = item.id
      await backend.retry(props.status.generation, item.id)
    } else await backend.reveal(item.id, props.status.generation)
  } catch (error) {
    if (retry) waiting.value = undefined
    message.value = typeof error === 'string' ? error : t.controlFailed
  }
}

watch(() => props.status.generation, () => {
  waiting.value = undefined
  if (dialog.value?.open) void load(offset.value >= total.value ? 0 : offset.value)
})
defineExpose({ show })
</script>

<template>
  <dialog ref="dialog" class="catalog" aria-labelledby="catalog-label">
    <div class="heading">
      <h2 id="catalog-label">{{ failed ? t.unindexed : t.list }} · {{ total }}</h2>
      <button :aria-label="t.close" @click="dialog?.close()">×</button>
    </div>
    <p v-if="message" role="alert">{{ message }}</p>
    <div ref="list" class="catalog-list" :aria-busy="busy">
      <p v-if="!items.length && !message">{{ busy ? previewText.loading : failed ? t.allDone : t.listEmpty }}</p>
      <article v-for="item in items" :key="item.id">
        <div>
          <strong :title="item.name">{{ item.name }}</strong>
          <button :title="path(item)" :aria-label="previewText.reveal + ' ' + item.name"
            :disabled="item.offline" @click="act(item, false)">{{ path(item) }}</button>
          <span v-if="item.offline">{{ t.offlineLabel }} </span>
          <span v-if="item.failure">{{ failureText[item.failure] ?? t.parseFailed }}</span>
          <span v-if="item.partial">{{ t.partialFile }}</span>
        </div>
        <button v-if="failed" :disabled="paused || waiting != null || item.offline" @click="act(item, true)">
          {{ waiting === item.id ? t.retrying : t.retry }}
        </button>
      </article>
    </div>
    <div v-if="total > 50" class="pages">
      <button :disabled="busy || !offset" @click="load(offset - 50)">{{ t.prev }}</button>
      <span>{{ offset + 1 }} – {{ offset + items.length }} / {{ total }}</span>
      <button :disabled="busy || offset + 50 >= total" @click="load(offset + 50)">{{ t.next }}</button>
    </div>
  </dialog>
</template>

<style scoped>
.catalog { width: min(580px, 92%); }
.heading, article, .pages { display: flex; align-items: center; justify-content: space-between; gap: 14px; }
.heading button { font-size: 23px; line-height: 1; }
.catalog-list { margin-top: 14px; max-height: 55vh; overflow: auto; }
article { padding: 10px 6px 10px 0; border-top: 1px solid var(--line); }
article div { min-width: 0; }
article strong, article div button { display: block; max-width: 100%; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
article div button { font-size: 12px; color: var(--muted); margin: 3px 0; text-align: left; }
article div button:hover:enabled { text-decoration: underline; }
article > button, .pages button { color: var(--green); flex: none; }
article span, [role=alert] { color: var(--warning); font-size: 13px; }
.pages { font-size: 13px; margin-top: 15px; }
button:disabled { opacity: .55; }
</style>
