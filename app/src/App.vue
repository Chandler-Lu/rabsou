<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import icon from '../src-tauri/icons/icon.svg'
import folder from './folder.svg'
import { appName, regexHelp, filterText, failureText, searchText as t, folderText as f } from './messages'
import { backend, percent, sizeLabel, type Folder, type SortKey } from './backend'
import { useSearch } from './search'
import { useResultWindow } from './resultWindow'
import SnippetText from './SnippetText.vue'
import FilterDialog from './FilterDialog.vue'
import { clearGroup, emptyFilters, type Filters } from './filters'
import './style.css'

const {
  status, query, composing, options, filters, labels, hits, elapsed, problem, pending, selected,
  order, sorting, reorder, bestScore, crossLine, verified, candidates, snippets, loadVisible,
} = useSearch()
const { viewport, windowRows, reveal, rowHeight } = useResultWindow(hits, selected, loadVisible)
const progress = computed(() => candidates.value == null ? t.searching : t.verified + ' ' + verified.value + ' / ' + candidates.value)

async function changeOrder(sort: SortKey, desc: boolean) {
  await reorder({ sort, desc })
  await nextTick()
  reveal()
}

function selectSort(event: Event) {
  const select = event.target as HTMLSelectElement
  const next = select.value as SortKey
  select.value = order.value.sort
  void changeOrder(next, order.value.desc)
}

const prompt = computed(() => {
  if (options.regex) return options.nameOnly ? t.regularName : t.regularContent
  return options.nameOnly ? t.namePrompt : t.contentPrompt
})
const startup = ref<number>()
const input = ref<HTMLInputElement>()
const filterDialog = ref<InstanceType<typeof FilterDialog>>()
const dialog = ref<HTMLDialogElement>()
const failures = ref<HTMLDialogElement>()
const folders = ref<HTMLDialogElement>()
const editing = ref<Folder>()
const rules = ref('')
const removing = ref(false)
const folderError = ref('')
const adding = ref<number>()
const stopped = ref(false)
const busy = ref(false)
const path = ref('')
const notice = ref('')
const shortcut = ref('⌘ F')
const date = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium' })

function applyFilters(next: Filters) {
  filters.value = next
  input.value?.focus()
}

function retryRegex(pattern: string) {
  query.value = pattern
  input.value?.focus()
}

function formatBadge(ext: string) {
  const labels: Record<string, string> = { docx: 'DOC', xlsx: 'XLS', pptx: 'PPT', markdown: 'MD' }
  return labels[ext] ?? (ext && ext.length <= 3 ? ext.toUpperCase() : 'TXT')
}

async function build(directory: string) {
  if (!directory || busy.value) return
  dialog.value?.close()
  busy.value = true
  notice.value = ''
  try {
    const id = await backend.build(directory)
    if (status.value?.roots.some(root => root.id === id)) {
      notice.value = f.duplicate
    } else if (!stopped.value) {
      adding.value = id
    }
    input.value?.focus()
  } catch (error) {
    notice.value = typeof error === 'string' ? error : f.buildFailed
  } finally {
    path.value = ''
    busy.value = adding.value != null
  }
}

async function monitor() {
  stopped.value = false
  notice.value = ''
  function fail(message: string) {
    stopped.value = true
    notice.value = message
    adding.value = undefined
    busy.value = false
  }
  try {
    await backend.monitor(message => {
      if (message.event === 'failed') return fail(message.data)
      const next = message.data
      status.value = next.roots.length ? next : undefined
      if (next.roots.some(root => root.id === adding.value)) {
        adding.value = undefined
        busy.value = false
      }
    })
  } catch {
    fail(f.startFailed)
  }
}

function edit(folder?: Folder) {
  editing.value = folder
  removing.value = false
  rules.value = folder?.excludes.join('\n') ?? ''
  folderError.value = ''
}

async function saveFolder() {
  if (!editing.value) return
  try {
    const id = editing.value.id
    if (removing.value) await backend.remove(id)
    else await backend.exclude(id, rules.value.split('\n').map(line => line.trim()).filter(Boolean))
    folders.value?.close()
  } catch (error) {
    folderError.value = typeof error === 'string' ? error : f.saveFailed
  }
}

async function choose() {
  if (busy.value) return
  try {
    const directory = await backend.choose()
    if (directory) await build(directory)
  } catch {
    dialog.value?.showModal()
  }
}

async function open(index: number) {
  const hit = hits.value[index]
  if (!hit || !status.value) return
  selected.value = index
  notice.value = ''
  try {
    await backend.open(hit.fileId, status.value.generation)
  } catch (error) {
    notice.value = typeof error === 'string' ? error : t.openFailed
  }
}

function keyboard(event: KeyboardEvent) {
  if (event.isComposing || composing.value || document.querySelector('dialog[open]')) return
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
    event.preventDefault()
    input.value?.select()
    input.value?.focus()
    return
  }
  if (event.target !== input.value && !(event.target as Element)?.closest('.result')) return
  if (event.key === 'Escape') {
    query.value = ''
    input.value?.focus()
  }
  if (event.key === 'Enter' && event.target === input.value && (!pending.value || hits.value.length > 0)) {
    if (!status.value) void choose()
    else void open(selected.value)
  }
  if (hits.value.length && ['ArrowDown', 'ArrowUp'].includes(event.key)) {
    event.preventDefault()
    selected.value = Math.max(0, Math.min(hits.value.length - 1, selected.value + (event.key === 'ArrowDown' ? 1 : -1)))
    input.value?.focus()
  }
}

onMounted(() => {
  input.value?.focus()
  if (!navigator.platform.includes('Mac')) shortcut.value = 'Ctrl F'
  window.addEventListener('keydown', keyboard)
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    if (window.__TAURI__) {
      startup.value = await backend.ready()
      await monitor()
    }
  }))
})
onUnmounted(() => window.removeEventListener('keydown', keyboard))
</script>

<template>
  <main>
    <header>
      <img :src="icon" width="34" height="34" :alt="appName" />
      <div class="searchbox">
        <svg viewBox="0 0 24 24"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg>
        <input ref="input" v-model="query" :placeholder="prompt" :aria-label="prompt"
          spellcheck="false" autocomplete="off" @compositionstart="composing = true" @compositionend="composing = false" />
        <button v-if="query" class="clear" :aria-label="t.clear" @click="query = ''; input?.focus()">×</button>
        <kbd v-else>{{ shortcut }}</kbd>
      </div>
      <nav :aria-label="t.options">
        <label :title="regexHelp.hint"><input v-model="options.regex" type="checkbox" />{{ t.regex }}</label>
        <label><input v-model="options.word" type="checkbox" />{{ t.word }}</label>
        <label><input v-model="options.caseSensitive" type="checkbox" />{{ t.caseSensitive }}</label>
        <label :title="t.nameHint"><input v-model="options.nameOnly" type="checkbox" />{{ t.nameOnly }}</label>
        <button v-if="status" class="filter-toggle" :class="{ active: labels.length }" aria-haspopup="dialog"
          :aria-label="filterText.open" @click="filterDialog?.show()">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7h3m5 0h10M3 17h10m5 0h3"/><circle cx="8.5" cy="7" r="2.5"/><circle cx="15.5" cy="17" r="2.5"/></svg>
          {{ filterText.open }}<span v-if="labels.length">{{ labels.length }}</span>
        </button>
        <button v-if="status" class="folder" :disabled="busy" :aria-label="f.manage" :title="f.manage" @click="edit(); folders?.showModal()">
          <svg viewBox="0 0 24 24"><path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>
          <span>{{ status.folder }}</span><svg viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"/></svg>
        </button>
      </nav>
      <div v-if="labels.length" class="applied" role="group" :aria-label="filterText.active">
        <button v-for="label in labels" :key="label.group" :aria-label="filterText.remove + ' ' + label.text"
          :title="label.text" @click="applyFilters(clearGroup(filters, label.group))">
          <span>{{ label.text }}</span><svg viewBox="0 0 16 16"><path d="m4 4 8 8m0-8-8 8"/></svg>
        </button>
        <button class="reset" @click="applyFilters(emptyFilters())">{{ filterText.clear }}</button>
      </div>
    </header>
    <FilterDialog v-if="status" ref="filterDialog" :roots="status.roots" :value="filters" @apply="applyFilters" />

    <aside v-if="notice" role="alert">{{ notice }}<button v-if="stopped" @click="monitor">{{ f.retry }}</button><button v-else @click="notice = ''">{{ f.dismiss }}</button></aside>
    <aside v-if="busy && status" role="status">{{ f.adding }}</aside>
    <aside v-if="status?.offline" role="status">{{ f.offline(status.offline) }}</aside>
    <section v-if="hits.length" class="results" :aria-label="t.results">
      <div class="summary" role="status">
        {{ t.found(hits.length) }} <span v-if="pending">{{ progress }}</span>
        <span v-else-if="elapsed != null">{{ t.elapsed(elapsed) }}</span>
        <span v-if="problem" role="alert">{{ problem }}</span>
        <div class="ordering">
          <select :value="order.sort" :aria-label="t.sort" :disabled="pending || sorting || composing" @change="selectSort">
            <option value="default">{{ t.defaultSort }}</option>
            <option value="score">{{ t.score }}</option>
            <option value="size">{{ t.size }}</option>
            <option value="mtime">{{ t.mtime }}</option>
            <option value="type">{{ t.type }}</option>
          </select>
          <button :disabled="pending || sorting || composing" :aria-label="order.desc ? t.ascend : t.descend"
            @click="changeOrder(order.sort, !order.desc)">
            <svg viewBox="0 0 16 16" aria-hidden="true" :class="{ ascending: !order.desc }">
              <path d="M3 3h10M3 8h7M3 13h4"/>
            </svg>
            {{ order.desc ? t.desc : t.asc }}
          </button>
        </div>
      </div>
      <div ref="viewport" class="scroll" :style="{ '--row-height': rowHeight + 'px' }">
        <div aria-hidden="true" :style="{ height: windowRows.before + 'px' }"></div>
        <button v-for="(hit, i) of windowRows.items" :key="hit.fileId" class="result"
          :data-index="windowRows.start + i" :tabindex="selected === windowRows.start + i ? 0 : -1"
          :class="{ current: selected === windowRows.start + i }" :aria-current="selected === windowRows.start + i"
          @click="open(windowRows.start + i)" @focus="selected = windowRows.start + i">
          <svg class="file-icon" :class="hit.ext" aria-hidden="true" viewBox="0 0 32 38"><path d="M5 1h14l10 10v23a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3Z"/><path d="M19 1v11h10"/><text x="15.5" y="28" text-anchor="middle">{{ formatBadge(hit.ext) }}</text></svg>
          <div class="details">
            <div class="filename">
              <strong :title="hit.name"><SnippetText v-if="!hit.count && snippets.has(hit.fileId)" :item="snippets.get(hit.fileId)!" /><template v-else>{{ hit.name }}</template></strong>
              <span v-if="hit.nameHit">{{ t.nameHit }}</span>
            </div>
            <span class="snippet" v-if="hit.count && snippets.has(hit.fileId)"><SnippetText :item="snippets.get(hit.fileId)!" /></span>
            <div class="location"><span :title="hit.dir">{{ hit.dir }}</span>
              <span class="compact-meta">{{ sizeLabel(hit.size) }} · {{ date.format(hit.mtime) }}</span>
            </div>
          </div>
          <div class="details meta"><span>{{ sizeLabel(hit.size) }}</span><span>{{ date.format(hit.mtime) }}</span></div>
          <div class="details rank" :title="t.scoreHint">
            <strong v-if="!pending">{{ percent(hit.score, bestScore) }}%</strong>
            <strong v-else>{{ t.verifying }}</strong>
            <span>{{ hit.offline ? t.offline : hit.count ? t.matches(hit.count) : hit.ext.toUpperCase() }}</span>
          </div>
        </button>
        <div aria-hidden="true" :style="{ height: windowRows.after + 'px' }"></div>
      </div>
    </section>
    <section v-else class="empty" role="status">
      <template v-if="busy && !status">
        <progress :aria-label="f.indexing" /><h2>{{ f.indexing }}</h2><p>{{ f.queryHint }}</p>
      </template>
      <template v-else-if="!status">
        <img :src="folder" alt="" width="215" height="127" />
        <h2>{{ f.start }}</h2>
        <p>{{ f.formats }}</p>
        <button class="primary" @click="choose">{{ f.choose }}</button>
      </template>
      <template v-else-if="!status.indexed && (!status.failed.length || !query)">
        <h2>{{ status.failed.length ? f.failed : f.empty }}</h2>
        <p>{{ status.failed.length ? f.failedHint : f.emptyHint }}</p>
        <button class="primary" :disabled="busy" @click="choose">{{ f.add }}</button>
      </template>
      <template v-else-if="problem"><h2>{{ t.invalid }}</h2><p>{{ problem }}</p></template>
      <template v-else-if="pending"><p>{{ progress }}</p></template>
      <template v-else-if="options.regex ? query : query.trim()">
        <h2>{{ t.noMatch }}</h2>
        <template v-if="crossLine">
          <p>{{ regexHelp.sameLine }}</p>
          <div class="retry">
            <button class="primary" @click="retryRegex(crossLine.ordered)">{{ regexHelp.ordered }}</button>
            <button v-if="crossLine.either" class="secondary" @click="retryRegex(crossLine.either)">{{ regexHelp.either }}</button>
          </div>
        </template>
        <p v-else-if="labels.length">{{ filterText.noMatch }}</p>
        <p v-else-if="options.regex && !options.nameOnly">{{ regexHelp.noMatch }}</p>
        <p v-else>{{ t.retry }}</p>
      </template>
      <template v-else>
        <img :src="folder" alt="" width="168" height="99" />
        <h2>{{ t.ready(status.indexed) }}</h2>
        <p v-if="options.regex">{{ t.regexGuide }}</p>
        <p v-else-if="options.nameOnly">{{ t.nameGuide }}</p>
        <p v-else>{{ t.textGuide }}</p>
      </template>
    </section>
    <footer>
      <span>{{ f.indexed(status?.indexed ?? 0) }}</span>
      <button :disabled="!status?.failed.length" @click="failures?.showModal()">{{ f.failedCount(status?.failed.length ?? 0) }}</button>
      <span v-if="status?.partial">{{ f.partial(status.partial) }}</span>
      <span class="local"><i></i>{{ t.local }}</span>
      <span v-if="startup != null" :title="t.startupHint">{{ t.startup(startup) }}</span>
    </footer>
  </main>
  <dialog ref="dialog">
    <form @submit.prevent="build(path)">
      <h2>{{ f.pathTitle }}</h2>
      <input v-model="path" :aria-label="f.path" :placeholder="f.pathHint" autofocus required />
      <div><button type="button" @click="dialog?.close()">{{ f.cancel }}</button><button class="primary">{{ f.build }}</button></div>
    </form>
  </dialog>
  <dialog ref="folders" class="folders">
    <template v-if="!editing">
      <h2>{{ f.title }}</h2>
      <ul><li v-for="root in status?.roots" :key="root.id">
        <button class="entry" @click="edit(root)"><strong>{{ root.label }}</strong><span>{{ f.edit }}</span></button>
      </li></ul>
      <div class="actions"><button @click="folders?.close()">{{ f.done }}</button>
        <button class="primary" @click="folders?.close(); choose()">{{ f.add }}</button></div>
    </template>
    <template v-else>
      <h2>{{ editing.label }}</h2>
      <p v-if="removing">{{ f.confirmHint }}</p>
      <template v-else>
        <label for="rules">{{ f.rules }}</label>
        <textarea id="rules" v-model="rules" rows="5" :placeholder="f.rulesExample" spellcheck="false"></textarea>
        <p>{{ f.rulesHint }}</p>
      </template>
      <p v-if="folderError" role="alert">{{ folderError }}</p>
      <div class="actions">
        <button v-if="!removing" class="remove" @click="removing = true">{{ f.remove }}</button>
        <button @click="edit()">{{ f.back }}</button>
        <button class="primary" @click="saveFolder">{{ removing ? f.confirm : f.save }}</button>
      </div>
    </template>
  </dialog>
  <dialog ref="failures">
    <h2>{{ f.unindexed }}</h2>
    <ul><li v-for="[id, code] in status?.failed" :key="id">{{ f.number(id) }}　{{ failureText[code] ?? f.parseFailed }}</li></ul>
    <button class="primary" @click="failures?.close()">{{ f.close }}</button>
  </dialog>
</template>
