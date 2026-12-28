<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import Icon from './Icon.vue'
import { feedback } from './locales/feedback'
import { computed, ref, watch } from 'vue'
import { backend, type CatalogItem, type Status } from './backend'
import { folderText as t, failureText, previewText } from './messages'

const props = defineProps<{ status: Status, paused: boolean }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const list = ref<HTMLElement>()
const failed = ref(false)
const offset = ref(0)
const items = ref<CatalogItem[]>([])
const total = computed(() => failed.value ? props.status.failed.length : props.status.indexed)
const message = ref('')
const busy = ref(false)
const waiting = ref<number | 'all'>()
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

async function retry(id: number | 'all') {
  if (waiting.value != null || props.paused || busy.value) return
  message.value = ''
  waiting.value = id
  try {
    if (id === 'all') await backend.retryUnindexed(props.status.generation)
    else await backend.retry(props.status.generation, id)
  } catch (error) {
    waiting.value = undefined
    message.value = typeof error === 'string' ? error : t.controlFailed
  }
}

async function reveal(item: CatalogItem) {
  message.value = ''
  try {
    await backend.reveal(item.id, props.status.generation)
  } catch (error) {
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
  <Sheet size="content" ref="dialog" class="catalog" label="catalog-label">
    <template #title>{{ failed ? t.unindexed : t.list }} · {{ total.toLocaleString('en-US') }}</template>
    <template #tools>
      <button v-if="failed && total" class="retry-all" :disabled="busy || paused || waiting != null"
        :title="t.retryHint + ' ' + t.deepHint" @click="retry('all')">
        <Icon name="refresh" />
        {{ waiting === 'all' ? t.retrying : t.retryAll }}
      </button>
    </template>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div ref="list" class="catalog-list" :aria-busy="busy">
      <p v-if="!items.length && !message">{{ busy ? previewText.loading : failed ? t.allDone : t.listEmpty }}</p>
      <article v-for="item in items" :key="item.id">
        <div>
          <strong :title="item.name">{{ item.name }}</strong>
          <button :title="path(item)" :aria-label="previewText.reveal + ' ' + path(item)"
            :disabled="item.offline" @click="reveal(item)">{{ path(item) }}</button>
          <span v-if="item.offline">{{ t.offlineLabel }} </span>
          <span v-if="item.failure">{{ failureText[item.limit ?? item.failure] ?? t.parseFailed }}</span>
          <span v-if="item.partial">{{ t.partialFile }}</span>
        </div>
        <button v-if="failed" :disabled="paused || waiting != null || item.offline" @click="retry(item.id)">
          {{ waiting === item.id ? t.retrying : t.retry }}
        </button>
      </article>
    </div>
    <div v-if="total > 50" class="pages">
      <button :disabled="busy || !offset" @click="load(offset - 50)">{{ t.prev }}</button>
      <span>{{ offset + 1 }} – {{ offset + items.length }} / {{ total.toLocaleString('en-US') }}</span>
      <button :disabled="busy || offset + 50 >= total" @click="load(offset + 50)">{{ t.next }}</button>
    </div>
  </Sheet>
</template>

<style scoped>
.catalog { width: min(580px, 92%); }
.heading, article, .pages { display: flex; align-items: center; justify-content: space-between; gap: 14px; }
.catalog[open] { display: flex; flex-direction: column; max-height: calc(100vh - 32px); }
.heading { padding-bottom: 12px; border-bottom: 1px solid var(--line); gap: 8px; }
.heading h2 { margin-right: auto; outline: none; }
.heading button { display: flex; align-items: center; border-radius: var(--radius-md); flex: none; }
.close { color: var(--muted); padding: 5px; }
.close:hover { background: var(--mist); }
.retry-all { gap: 5px; color: var(--green); background: var(--active); font-size: var(--text-base); padding: 6px 10px; }
.retry-all svg { width: 16px; }
.retry-all:hover:enabled { background: var(--soft); }
.catalog-list {
  min-height: 0; max-height: 55vh; overflow: hidden auto; overscroll-behavior: contain;
  margin-right: -10px; padding-right: 10px;
  --thumb: color-mix(in srgb, var(--muted) 34%, transparent);
}
.catalog-list::-webkit-scrollbar { width: 6px; }
.catalog-list::-webkit-scrollbar-track { background: transparent; }
.catalog-list::-webkit-scrollbar-thumb { background: var(--thumb); border-radius: var(--radius-md); }
.catalog-list::-webkit-scrollbar-thumb:hover { background: var(--muted); }
@supports not selector(::-webkit-scrollbar) {
  .catalog-list { scrollbar-width: thin; scrollbar-color: var(--thumb) transparent; }
}
article { padding: 11px 0; }
article + article { border-top: 1px solid var(--line); }
article > button { padding: 6px 8px; border-radius: var(--radius-md); }
article > button:hover:enabled { background: var(--active); }
article div { min-width: 0; }
article strong, article div button { display: block; max-width: 100%; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
article div button { font-size: var(--text-sm); color: var(--muted); margin: 3px 0; text-align: left; }
article div button:hover:enabled { text-decoration: underline; }
article > button, .pages button { color: var(--green); flex: none; }
article span + span::before { content: " · "; }
article span, [role=alert] { color: var(--warning); font-size: var(--text-base); }
.pages { font-size: var(--text-base); margin-top: 15px; }
button:disabled { opacity: .55; }
</style>
