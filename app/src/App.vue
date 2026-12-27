<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { appearance, themeIcon } from './appearance'
import FolderArt from './FolderArt.vue'
import { displayName, locale, modelText, naturalText, answerText, regexHelp, filterText, settingsText, searchText as t, folderText as f, previewText as pt } from './messages'
import { backend, percent, sizeLabel, type SortKey, type Counts, type VectorProgress } from './backend'
import DuplicatesDialog from './DuplicatesDialog.vue'
import SearchLibrary from './SearchLibrary.vue'
import SearchDialog from './SearchDialog.vue'
import FacetPanel from './FacetPanel.vue'
import ColumnMenu from './ColumnMenu.vue'
import { useWorkspace } from './workspace'
import { searchPreferences } from './backend'
import { duplicatesText, toolsText as u } from './messages'
import { useSearch } from './search'
import GuideOverlay from './GuideOverlay.vue'
import { useGuide } from './guide'
import type { GuideState } from './backend'
import { useResultWindow } from './resultWindow'
import SnippetText from './SnippetText.vue'
import CatalogDialog from './CatalogDialog.vue'
import SettingsDialog from './SettingsDialog.vue'
import EvidenceDialog from './EvidenceDialog.vue'
import { useRegions } from './navigation'
import ShortcutsDialog from './ShortcutsDialog.vue'
import { aboutText, evidenceText, healthText, keyboardText as keys } from './messages'
import { updates } from './updates'
import AnswerDialog from './AnswerDialog.vue'
import PrivacyDialog from './PrivacyDialog.vue'
import ProjectDialog from './ProjectDialog.vue'
import ProjectMenu from './ProjectMenu.vue'
import FilterDialog from './FilterDialog.vue'
import { clearGroup, emptyFilters, formatFamily, type Filters } from './filters'
import TextPreview from './TextPreview.vue'
import './style.css'
import './settings.css'
import './preview.css'
import './accessibility.css'

const search = useSearch()
const {
  within, currentSpec, facets, exactCount, restore,
  interpret, undoInterpret, previous, fallback, dismissFallback, interpreting, expansionNote,
  status, query, composing, options, filters, labels, hits, elapsed, problem, pending, selected,
  approxBest, approximating, limited, remember, issued, order, sorting, reorder, bestScore, crossLine, ranked, matched, knownTotal, verified, candidates, snippets, loadVisible,
} = search
const { viewport, windowRows, reveal, rowHeight } = useResultWindow(hits, selected, loadVisible)
const picking = ref(false)
const picked = ref<number[]>([])
const evidenceDialog = ref<InstanceType<typeof EvidenceDialog>>()
function togglePick(id: number) {
  if (picked.value.includes(id)) picked.value = picked.value.filter(v => v !== id)
  else if (picked.value.length < 2) picked.value.push(id)
}
watch([issued, () => status.value?.generation], () => {
  picking.value = false
  picked.value = []
})
const duplicates = ref<InstanceType<typeof DuplicatesDialog>>()
const preview = ref<InstanceType<typeof TextPreview>>()
const previewShown = ref(true)
const defaultShare = 60
const share = ref(defaultShare)
const dividerWidth = 9
const workspace = ref<HTMLElement>()
function resize(value: number) {
  const width = (workspace.value?.clientWidth ?? 0) - dividerWidth
  if (width <= 0) return
  const min = Math.max(23000 / width, 25)
  const max = Math.min(100 - 15000 / width, 75)
  share.value = Math.max(min, Math.min(max, value))
}
function drag(event: PointerEvent) {
  const bar = event.currentTarget as HTMLElement
  if (event.type === 'pointerdown') bar.setPointerCapture(event.pointerId)
  if (!bar.hasPointerCapture(event.pointerId)) return
  const box = workspace.value!.getBoundingClientRect()
  resize((event.clientX - box.left - dividerWidth / 2) * 100 / (box.width - dividerWidth))
}

const tally = computed(() => verified.value.toLocaleString() + ' / ' + candidates.value?.toLocaleString())
const progress = computed(() => {
  if (candidates.value == null) return t.searching
  if (!ranked.value) return t.verified + ' ' + tally.value
  return t.ranked(ranked.value) + ' · ' + (knownTotal.value == null ? t.counting : t.verified) + ' ' + tally.value
})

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
const input = ref<HTMLInputElement>()
const filterDialog = ref<InstanceType<typeof FilterDialog>>()
const projects = ref<InstanceType<typeof ProjectDialog>>()
const active = computed(() => status.value?.projects.find(p => p.id === status.value?.projectId))
const catalog = ref<InstanceType<typeof CatalogDialog>>()
const settings = ref<InstanceType<typeof SettingsDialog>>()
const answers = ref<InstanceType<typeof AnswerDialog>>()
const fileMenu = ref<HTMLButtonElement>()
const menuFile = ref(0)
const shortcuts = ref<InstanceType<typeof ShortcutsDialog>>()
const scrollTop = ref(0)
let returnTo: HTMLElement | undefined
function closeMenu() {
  menuFile.value = 0
  if (returnTo?.isConnected) returnTo.focus()
  else focusResult()
}
function showSummary() {
  const id = menuFile.value
  closeMenu()
  void answers.value?.showFiles([id])
}
async function context(event: MouseEvent | undefined, id: number) {
  if (temporary.value || pending.value) return
  returnTo = document.activeElement as HTMLElement
  menuFile.value = id
  await nextTick()
  const menu = fileMenu.value
  if (!menu) return
  const bounds = viewport.value?.querySelector('.current')?.getBoundingClientRect()
  const x = event?.clientX || (bounds?.left ?? 0) + 30
  const y = event?.clientY || (bounds?.top ?? 0) + 30
  menu.style.left = Math.max(0, Math.min(x, innerWidth - menu.offsetWidth - 8)) + 'px'
  menu.style.top = Math.max(0, Math.min(y, innerHeight - menu.offsetHeight - 8)) + 'px'
  menu.focus()
}
const privacy = ref<InstanceType<typeof PrivacyDialog>>()
const counts = ref<Counts>([])
const checkSuggested = ref(false)
const upgrading = ref<[number, number]>()
const recognition = ref<[number, number, number | null, boolean]>()
const recognitionLabel = computed(() => {
  if (!recognition.value) return ''
  const [done, total, eta, stopped] = recognition.value
  const remaining = stopped ? f.recognitionPaused : eta ? f.recognitionEta(Math.ceil(eta / 60)) : ''
  return [f.recognizing, done + ' / ' + total, remaining].filter(Boolean).join(' · ')
})
async function toggleRecognition() {
  try { await backend.pauseRecognition(!recognition.value?.[3]) }
  catch (error) { notice.value = String(error) }
}
const paused = ref(false)
const indexing = computed(() => {
  let done = 0
  let total = 0
  for (const [id, n, size] of counts.value) {
    if (active.value?.roots.includes(id)) { done += n; total += size }
  }
  const running = !!status.value?.indexing || total > 0
  const label = paused.value ? f.paused : !total ? f.preparing : done === total ? f.committing : f.indexing
  return { done, total, running, label }
})

const fileAnchor = ref<HTMLElement>()
const currentFiles = ref<string[]>([])
const tooltipPosition = ref({})
function hideFiles() {
  fileAnchor.value = undefined
  currentFiles.value = []
}
function showFiles(event: Event) {
  if (!indexing.value.running || paused.value) return
  const target = event.currentTarget as HTMLElement
  const rect = target.getBoundingClientRect()
  const bar = target.previousElementSibling
  const top = bar instanceof HTMLProgressElement && bar.offsetHeight
    ? Math.min(rect.top, bar.getBoundingClientRect().top) : rect.top
  tooltipPosition.value = {
    left: Math.max(8, Math.min(rect.left, innerWidth - 448)) + 'px',
    bottom: innerHeight - top + 6 + 'px',
    maxHeight: Math.max(36, top - 14) + 'px',
  }
  fileAnchor.value = target
}
watch(fileAnchor, (anchor, _, cleanup) => {
  if (!anchor) return
  const refresh = () => {
    if (!anchor.isConnected) return hideFiles()
    void backend.indexCurrent().catch(hideFiles)
  }
  refresh()
  const timer = window.setInterval(refresh, 300)
  cleanup(() => window.clearInterval(timer))
})
watch([paused, () => indexing.value.running, () => active.value?.id], hideFiles)

async function toggleIndex() {
  try {
    await backend.pause(!paused.value)
  } catch (error) {
    notice.value = typeof error === 'string' ? error : f.controlFailed
  }
}

function focusSearch() {
  if (!document.querySelector('dialog[open]')) {
    input.value?.focus()
    input.value?.select()
    requestAnimationFrame(() => requestAnimationFrame(async () => {
      if (document.activeElement === input.value) await backend.wake().catch(() => null)
    }))
  }
}
const stopped = ref(false)
const props = defineProps<{ warning?: string, hideDeepPrompt?: boolean, initialGuide?: GuideState }>()
const notice = ref(props.warning ?? '')
const settingsLabel = computed(() => updates.available.value
  ? settingsText.title + ' · ' + aboutText.available(updates.available.value) : settingsText.title)
const { library, tools, expanded, temporary, parsing, reading, dragging, enter, exit, replay, publish,
  changeOption, layerLabel, refine, pop, toggleFacets, output, handleShortcut } = useWorkspace(search, input, projects, notice)
function clearForGuide() {
  query.value = ''
  within.value = []
  filters.value = emptyFilters()
  Object.assign(options, { regex: false, nameOnly: false, caseSensitive: false, word: false })
  previewShown.value = true
}
const guide = useGuide(props.initialGuide, status, input, notice, clearForGuide)
watch(() => guide.step, step => { search.guiding.value = !!step }, { flush: 'sync' })
watch(() => hits.value.length, count => {
  if (guide.step === 2 && count && query.value.trim()) {
    previewShown.value = true
    guide.send('results')
  }
})
function tryWord(word: string) {
  clearForGuide()
  query.value = word
  input.value?.focus()
}
const vectorProgress = ref<Record<number, VectorProgress>>({})
const building = computed(() => temporary.value ? undefined : status.value?.roots.map(r => vectorProgress.value[r.id])
  .find(item => item && !item.stopped && item.done < item.total))
const needsModel = ref(false)
const deepBusy = ref(false)
const promptHidden = ref(props.hideDeepPrompt)
const manualPrompt = ref(false)
watch([() => status.value?.projectId, () => status.value?.generation, temporary], () => { manualPrompt.value = false })
const dismissed = ref(new Set<string>())
const unreadable = computed(() => status.value?.roots.reduce((sum, root) => sum + (root.unreadable ?? 0), 0) ?? 0)
const pendingFolders = computed(() => temporary.value ? [] : (status.value?.roots ?? []).filter(root => !root.offline && (root.images || root.scans)))
const waiting = computed(() => promptHidden.value && !manualPrompt.value ? [] :
  pendingFolders.value.filter(root => !dismissed.value.has([root.id, root.images, root.scans].join('/'))))
const waitingText = computed(() => f.deepCount(waiting.value.reduce((n, r) => n + (r.images || 0), 0),
  waiting.value.reduce((n, r) => n + (r.scans || 0), 0)))
let rebuilding: number | null = null
function showPending() {
  manualPrompt.value = true
  for (const r of pendingFolders.value) dismissed.value.delete([r.id, r.images, r.scans].join('/'))
}
async function deep(allow: boolean) {
  if (!status.value || deepBusy.value) return
  const folders = waiting.value
  deepBusy.value = true
  try {
    if (allow) {
      await backend.deep(status.value.generation, folders.map(r => r.id))
      for (const r of folders) dismissed.value.add([r.id, r.images, r.scans].join('/'))
    } else if (!promptHidden.value) {
      await backend.saveSettings({ hideDeepPrompt: true })
      promptHidden.value = true
    }
    manualPrompt.value = false
  } catch (e) { notice.value = typeof e === 'string' ? e : f.controlFailed }
  finally { deepBusy.value = false }
}
const shortcut = ref('⌘ F')
const date = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: 'medium' }))

function restoreProjectFocus() {
  if (document.activeElement === document.body) input.value?.focus()
}

function applyFilters(next: Filters) {
  filters.value = next
  input.value?.focus()
}

function retryRegex(pattern: string) {
  query.value = pattern
  input.value?.focus()
}

function formatBadge(extension: string) {
  const ext = formatFamily(extension)
  const labels: Record<string, string> = { docx: 'DOC', xlsx: 'XLS', pptx: 'PPT', markdown: 'MD', html: 'HTM', xhtml: 'HTM', epub: 'EPUB' }
  return labels[ext] ?? (ext && ext.length <= 3 ? ext.toUpperCase() : 'TXT')
}

async function monitor() {
  if (stopped.value) notice.value = ''
  stopped.value = false
  function fail(message: string) {
    stopped.value = true
    upgrading.value = undefined
    recognition.value = undefined
    notice.value = message
  }
  try {
    await backend.monitor(message => {
      if (message.event === 'recognition') {
        recognition.value = message.data[1] ? message.data : undefined
        return
      }
      if (message.event === 'health') { checkSuggested.value = message.data; return }
      if (message.event === 'upgrade') {
        upgrading.value = message.data[1] ? message.data : undefined
        return
      }
      if (message.event === 'spaceneeded') {
        upgrading.value = undefined
        return fail(f.upgradeSpace(sizeLabel(message.data)))
      }
      if (message.event === 'vectors') {
        vectorProgress.value[message.data.root] = message.data
        return
      }
      if (message.event === 'warning') { notice.value = message.data; return }
      if (message.event === 'model') {
        if (message.data && !needsModel.value) {
          void settings.value?.needModel()?.then(error => { if (error && needsModel.value) notice.value = error })
        }
        needsModel.value = message.data
        return
      }
      if (message.event === 'current') {
        if (fileAnchor.value) currentFiles.value = message.data.flatMap(([id, path]) => active.value?.roots.includes(id) ? [path] : [])
        return
      }
      if (message.event === 'paused') { paused.value = message.data; return }
      if (message.event === 'progress') { counts.value = message.data; return }
      hideFiles()
      counts.value = []
      if (message.event === 'failed') { paused.value = false; return fail(message.data) }
      publish(message.data)
      if (rebuilding !== null) {
        if (rebuilding === status.value?.projectId && !promptHidden.value) showPending()
        rebuilding = null
      }
    })
  } catch {
    fail(f.startFailed)
  }
}

async function open(index: number) {
  const hit = hits.value[index]
  if (!hit || !status.value) return
  remember()
  selected.value = index
  notice.value = ''
  try {
    if (await backend.open(hit.fileId, status.value.generation)) notice.value = pt.copyOpened
    guide.send('opened')
  } catch (error) {
    notice.value = typeof error === 'string' ? error : t.openFailed
  }
}

// 搜索进度保留在界面上，读屏只接收阶段变化。
const announcement = ref('')
let speechTimer: ReturnType<typeof setTimeout> | undefined
const messages: string[] = []
function announce(text: string) {
  messages.push(text)
  if (speechTimer) return
  function next() {
    const message = messages.shift()
    if (!message) { speechTimer = undefined; return }
    announcement.value = message
    speechTimer = setTimeout(next, 350)
  }
  next()
}
watch(issued, id => {
  clearTimeout(speechTimer)
  speechTimer = undefined
  messages.length = 0
  announcement.value = ''
  if (id != null) announce(t.searching)
}, { flush: 'sync' })
watch(() => hits.value.length > 0, any => { if (any && issued.value != null) announce(keys.first) }, { flush: 'sync' })
watch(() => pending.value || approximating.value, running => {
  if (!running && issued.value != null) announce(t.found(hits.value.length))
})
onUnmounted(() => clearTimeout(speechTimer))

function focusResult() {
  const box = viewport.value
  if (!box) return
  reveal()
  // 虚拟滚动需要下一帧才挂载跳转后的行。
  const before = document.activeElement
  function focus(attempt: number) {
    if (box !== viewport.value || (document.activeElement !== before && document.activeElement !== document.body)) return
    const row = box?.querySelector<HTMLElement>('.current')
    if (row) row.focus({ preventScroll: true })
    else if (attempt < 5) requestAnimationFrame(() => focus(attempt + 1))
  }
  void nextTick(() => focus(0))
}
const cycle = useRegions(focusResult)

function jump(delta: number) {
  remember()
  previewShown.value = true
  void nextTick(() => preview.value?.jump(delta))
}

function keyboard(event: KeyboardEvent) {
  if (event.isComposing || composing.value || document.querySelector('dialog[open]')) return
  if (event.key === 'F6') {
    event.preventDefault()
    cycle(event.shiftKey)
    return
  }
  const target = event.target as HTMLElement
  if (event.key === '?' && !target.closest?.('input, textarea, select, [contenteditable]')) {
    event.preventDefault()
    shortcuts.value?.show()
    return
  }
  const hit = hits.value[selected.value]
  if (hit && !temporary.value && !pending.value && (event.key === 'ContextMenu'
    || (event.key === 'F10' && event.shiftKey) || (event.metaKey && event.key === '.'))) {
    event.preventDefault()
    void context(undefined, hit.fileId)
    return
  }
  if (handleShortcut(event)) { event.preventDefault(); return }
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
    event.preventDefault()
    input.value?.select()
    input.value?.focus()
    return
  }
  if (event.key === 'F3' && hits.value.length) {
    event.preventDefault()
    jump(event.shiftKey ? -1 : 1)
    return
  }
  const inList = !!target.closest?.('.result')
  if (target !== input.value && !inList) return
  if (event.key === 'Escape') {
    query.value = ''
    input.value?.focus()
  }
  if (event.key === 'Enter' && (!pending.value || hits.value.length > 0)) {
    event.preventDefault()
    if (picking.value && hit) togglePick(hit.fileId)
    else if (!active.value && !temporary.value) projects.value?.show('new')
    else void open(selected.value)
  }
  if (!hit || event.shiftKey || event.altKey || event.metaKey || event.ctrlKey) return
  const page = Math.max(1, Math.floor((viewport.value?.clientHeight ?? 0) / rowHeight))
  const index = selected.value
  const next: Record<string, number> = {
    ArrowDown: index + 1, ArrowUp: index - 1, PageDown: index + page, PageUp: index - page,
  }
  if (inList) { next.Home = 0; next.End = hits.value.length - 1 }
  if (Object.hasOwn(next, event.key)) {
    event.preventDefault()
    if (previewShown.value) remember()
    if (picking.value && picked.value.length === 2) {
      const indexes = picked.value.map(id => hits.value.findIndex(item => item.fileId === id))
      selected.value = next[event.key] < index ? Math.min(...indexes) : Math.max(...indexes)
    } else selected.value = Math.max(0, Math.min(hits.value.length - 1, next[event.key]))
    if (inList) focusResult()
  }
}

onMounted(() => {
  input.value?.focus()
  if (!navigator.platform.includes('Mac')) shortcut.value = 'Ctrl F'
  window.addEventListener('keydown', keyboard)
  window.addEventListener('rabsou-show', focusSearch)
  // 隐藏的窗口可能暂停绘制，索引监听在挂载时就要启动。
  if (window.__TAURI__) void monitor()
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    if (window.__TAURI__) {
      await backend.ready()
    }
  }))
})
onUnmounted(() => {
  window.removeEventListener('keydown', keyboard)
  window.removeEventListener('rabsou-show', focusSearch)
})
</script>

<template>
  <Teleport to="body">
    <div v-if="currentFiles.length" class="current-files" role="tooltip" :style="tooltipPosition">
      <div v-for="(path, i) in currentFiles" :key="i">{{ path }}</div>
    </div>
  </Teleport>
  <main>
    <span class="sr-only" aria-live="polite" aria-atomic="true">{{ announcement }}</span>
    <div v-if="dragging" class="drop-target">{{ u.drop }}</div>
    <aside v-if="temporary" class="temp-bar">
      <b>{{ u.tempTitle }}</b><span>{{ temporary.status.roots[0].label }}</span>
      <span>{{ parsing?.processed ?? 0 }} / {{ temporary.files }}</span>
      <span v-if="parsing?.failed">{{ f.failedCount(parsing.failed) }}</span>
      <span v-if="parsing?.unrecognized">{{ u.skipped.replace('{n}', String(parsing.unrecognized)) }}</span>
      <span v-if="unreadable">{{ f.unreadable(unreadable) }}</span>
      <span v-if="temporary.skipped || parsing?.limited">{{ u.limit }}</span>
      <button :disabled="reading" @click="exit()">{{ u.exit }}</button>
      <button :disabled="reading" @click="exit(true)">{{ u.convert }}</button>
    </aside>
    <aside v-else-if="reading">{{ u.reading }}</aside>
    <header>
      <img :src="themeIcon(appearance.themeColor)" width="34" height="34" :alt="displayName" />
      <div class="searchbox">
        <svg viewBox="0 0 24 24"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg>
        <input data-guide="search" ref="input" v-model="query" :placeholder="prompt" :aria-label="prompt"
          spellcheck="false" autocomplete="off" @compositionstart="composing = true" @compositionend="composing = false"
          @click="library?.show()" @blur="library?.close()" @change="composing = false" />
        <button v-if="query" class="clear" :aria-label="t.clear" @click="query = ''; input?.focus()">×</button>
        <kbd v-else>{{ shortcut }}</kbd>
        <SearchLibrary v-if="active && status" ref="library" :text="query" :spec="currentSpec" :generation="status.generation"
          @error="notice = $event" @run="replay" @remember="remember" />
        <button v-if="active && query.trim()" class="interpret" :title="naturalText.hint"
          :disabled="interpreting" @click="interpret()">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M8 3Q9 10 15 11Q9 12 8 18Q7 12 1 11Q7 10 8 3ZM15 2v5m-2.5-2.5h5"/></svg>
          {{ interpreting ? naturalText.pending : naturalText.run }}
        </button>
        <button v-if="active && query.trim()" class="ask" :title="answerText.hint"
          :disabled="interpreting || composing" @click="answers?.show(previous?.question ?? query, filters)">{{ answerText.run }}</button>
      </div>
      <nav :aria-label="t.options">
        <label :title="regexHelp.hint"><input v-model="options.regex" type="checkbox" />{{ t.regex }}</label>
        <label><input v-model="options.word" type="checkbox" />{{ t.word }}</label>
        <label><input v-model="options.caseSensitive" type="checkbox" />{{ t.caseSensitive }}</label>
        <label :title="t.nameHint"><input v-model="options.nameOnly" type="checkbox" />{{ t.nameOnly }}</label>
        <label :title="options.regex ? u.disabled : u.approx">
          <input type="checkbox" :checked="!options.regex && searchPreferences.approximate" :disabled="options.regex" @change="changeOption('approximate')" />{{ u.approx }}
        </label>
        <label :title="options.regex ? u.disabled : u.synonyms">
          <input type="checkbox" :checked="!options.regex && searchPreferences.synonyms" :disabled="options.regex" @change="changeOption('synonyms')" />{{ u.synonyms }}
        </label>
        <button v-if="(active || temporary) && status?.roots.length" class="filter-toggle" :class="{ active: labels.length }" aria-haspopup="dialog"
          :aria-label="filterText.open" @click="filterDialog?.show()">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7h3m5 0h10M3 17h10m5 0h3"/><circle cx="8.5" cy="7" r="2.5"/><circle cx="15.5" cy="17" r="2.5"/></svg>
          {{ filterText.open }}<span v-if="labels.length">{{ labels.length }}</span>
        </button>
        <ProjectMenu v-if="active && status" :active="active" :projects="status.projects"
          @temporary="enter()" @manage="projects?.show('list')" @selected="input?.focus()" @failed="notice = $event" />
      </nav>
      <div v-if="within.length" class="applied">
        <button v-for="(layer,i) in within" :key="i" :title="layer.text" @click="pop(i)"><span>{{ layerLabel(i) }}</span> ×</button>
      </div>
      <div v-if="previous || fallback" class="applied interpreted" role="status">
        <template v-if="previous">
          <span :title="previous.question">{{ expansionNote || naturalText.applied }} · {{ previous.question }}</span>
          <button @click="undoInterpret(); input?.focus()">{{ naturalText.undo }}</button>
        </template>
        <template v-else>
          <span :title="fallback">{{ fallback }}</span>
          <button @click="privacy?.show('chat')">{{ naturalText.settings }}</button>
          <button :aria-label="naturalText.dismiss" @click="dismissFallback">×</button>
        </template>
      </div>
      <div v-if="labels.length" class="applied" role="group" :aria-label="filterText.active">
        <button v-for="label in labels" :key="label.group" :aria-label="filterText.remove + ' ' + label.text"
          :title="label.text" @click="applyFilters(clearGroup(filters, label.group))">
          <span>{{ label.text }}</span><svg viewBox="0 0 16 16"><path d="m4 4 8 8m0-8-8 8"/></svg>
        </button>
        <button class="reset" @click="applyFilters(emptyFilters())">{{ filterText.clear }}</button>
      </div>
    </header>
    <ProjectDialog v-if="status" ref="projects" :status="status" :blocked="paused || indexing.running"
      @rebuilding="rebuilding = status.projectId" @closed="restoreProjectFocus" />
    <FilterDialog v-if="status && (active || temporary)" ref="filterDialog" :generation="status.generation" :within="within" :roots="status.roots" :value="filters" @apply="applyFilters" />

    <aside v-if="checkSuggested" role="status">{{ healthText.suggest }}
      <button @click="settings?.health(); checkSuggested = false">{{ healthText.title }}</button>
      <button @click="checkSuggested = false">{{ f.dismiss }}</button>
    </aside>
    <aside v-if="upgrading" role="status">
      {{ f.upgrading }}
      <progress :max="upgrading[1]" :value="upgrading[0]" :aria-label="f.upgrading" />
      {{ upgrading[0] }} / {{ upgrading[1] }}
    </aside>
    <aside v-if="notice" role="alert">{{ feedback(notice) }}<button v-if="stopped" @click="monitor">{{ f.retry }}</button><button v-else @click="notice = ''">{{ f.dismiss }}</button></aside>
    <aside v-if="status && indexing.running && (status.indexed || status.failed.length)" role="status">{{ f.adding }}</aside>
    <aside v-if="waiting.length && !indexing.running" class="deep-prompt" role="status">
      <div><strong>{{ f.deepQuestion }}</strong><span>{{ waitingText }} · {{ f.deepHint }}</span></div>
      <button :disabled="deepBusy" @click="deep(false)">{{ f.dontAskAgain }}</button>
      <button class="primary" :disabled="deepBusy || paused" @click="deep(true)">{{ f.deep }}</button>
    </aside>
    <aside v-if="limited" role="status">{{ feedback('同义词展开超过 64 个词，本次只搜索原词') }}</aside>
    <aside v-if="needsModel" role="status">{{ modelText.pending }}<button @click="settings?.models()">{{ modelText.manage }}</button></aside>
    <aside v-if="active?.missing?.length && status?.roots.length" role="status">
      {{ f.missingCount(active.missing.length) }}<button @click="projects?.show('list')">{{ f.repair }}</button>
    </aside>
    <aside v-if="status?.offline" role="status">{{ f.offline(status.offline) }}</aside>
    <section v-if="hits.length" class="results" :aria-label="t.results">
      <div class="summary">
        {{ t.found(knownTotal ?? (ranked ? matched : hits.length)) }} <span v-if="pending">{{ progress }}</span>
        <span v-else-if="elapsed != null">{{ t.elapsed(elapsed) }}</span>
        <span v-if="problem" role="alert">{{ feedback(problem) }}</span>
        <button class="tool narrow" :disabled="pending || approximating || within.length >= 4" @click="refine">{{ u.within }}</button>
        <template v-if="!temporary && issued">
          <button class="tool pick" :disabled="pending || approximating" :aria-pressed="picking" @click="picking = !picking; picked = []">{{ picking ? f.cancel + ' · ' + picked.length + '/2' : answerText.pickCompare }}</button>
          <button v-if="picking && picked.length === 2" class="tool compare" @click="answers?.showFiles([...picked])">{{ answerText.compare }}</button>
        </template>
        <button class="tool export" :disabled="(pending && !ranked) || approximating" @click="output">{{ u.export }}</button>
        <span v-if="approximating">{{ u.searching }}</span>
        <div class="ordering">
          <select :value="order.sort" :aria-label="t.sort" :disabled="pending || approximating || sorting || composing" @change="selectSort">
            <option value="score">{{ t.score }}</option>
            <option value="size">{{ t.size }}</option>
            <option value="mtime">{{ t.mtime }}</option>
            <option value="type">{{ t.type }}</option>
          </select>
          <button :disabled="pending || approximating || sorting || composing" :aria-label="order.desc ? t.desc + ' · ' + t.ascend : t.asc + ' · ' + t.descend"
            @click="changeOrder(order.sort, !order.desc)">
            <svg viewBox="0 0 16 16" aria-hidden="true" :class="{ ascending: !order.desc }">
              <path d="M3 3h10M3 8h7M3 13h4"/>
            </svg>
            {{ order.desc ? t.desc : t.asc }}
          </button>
          <ColumnMenu :facets="expanded" :preview="previewShown" @toggle-facets="toggleFacets"
            @toggle-preview="previewShown = !previewShown; if (previewShown) remember()" />
        </div>
      </div>
      <div class="with-facets">
      <FacetPanel v-if="expanded" :progress="ranked && knownTotal == null ? t.counting + ' ' + tally : undefined" :data="facets" :filters="filters" @apply="applyFilters" />
      <div ref="workspace" class="workspace" :class="{ split: previewShown && issued }"
        :style="{ '--results': share + 'fr', '--preview': (100 - share) + 'fr', '--divider': dividerWidth + 'px' }">
        <div class="result-list">
        <div ref="viewport" class="scroll" role="listbox" :aria-label="t.results" :aria-multiselectable="picking"
          @scroll.passive="scrollTop = viewport?.scrollTop ?? 0" :style="{ '--row-height': rowHeight + 'px' }">
          <div aria-hidden="true" :style="{ height: windowRows.before + 'px' }"></div>
          <button v-for="(hit, i) of windowRows.items" :key="hit.fileId" class="result" role="option"
            :aria-posinset="windowRows.start + i + 1" :aria-setsize="pending || approximating ? (knownTotal ?? -1) : hits.length"
            :aria-selected="picking ? picked.includes(hit.fileId) : selected === windowRows.start + i"
            :data-index="windowRows.start + i" :tabindex="selected === windowRows.start + i ? 0 : -1"
            :class="{ current: selected === windowRows.start + i, approximate: hit.approx }" :aria-current="selected === windowRows.start + i"
            @contextmenu.prevent="context($event, hit.fileId)"
            :disabled="picking && picked.length === 2 && !picked.includes(hit.fileId)"
            :data-picking="picking || undefined"
            @click="selected = windowRows.start + i; if (picking) togglePick(hit.fileId); else if (previewShown) remember()" @dblclick="!picking && open(windowRows.start + i)"
            @focus="selected = windowRows.start + i">
            <span class="sr-only">{{ [hit.name, hit.count ? t.matches(hit.count) : t.nameHit, keys.located + ' ' + (hit.container?.name ?? hit.dir), keys.modified + ' ' + date.format(hit.mtime), hit.approx ? (hit.pinyin ? u.pinyin : u.typo) : '', hit.recognizing ? f.recognizingText : '', hit.offline ? t.offline : ''].filter(Boolean).join(', ') }}</span>
            <span v-if="hit.approx && windowRows.start + i === exactCount" class="partition">{{ u.divider.replace('{n}', String(hits.length - exactCount)) }}</span>
            <span v-if="picking" class="pick-mark" aria-hidden="true">{{ picked.includes(hit.fileId) ? '✓' : '' }}</span>
            <svg v-else class="file-icon" :class="formatFamily(hit.ext)" aria-hidden="true" viewBox="0 0 32 38"><path d="M5 1h14l10 10v23a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3Z"/><path d="M19 1v11h10"/><text x="15.5" y="28" text-anchor="middle">{{ formatBadge(hit.ext) }}</text></svg>
            <div class="details" aria-hidden="true">
              <div class="filename">
                <strong :title="hit.name"><SnippetText v-if="!hit.count && snippets.has(hit.fileId)" :item="snippets.get(hit.fileId)!" /><template v-else>{{ hit.name }}</template></strong>
                <span v-if="hit.recognizing" class="kind">{{ f.recognizingText }}</span>
                <span v-if="hit.approx" class="kind">{{ hit.pinyin ? u.pinyin : u.typo }}</span>
                <span v-else-if="hit.nameHit">{{ t.nameHit }}</span>
              </div>
              <span class="snippet" v-if="hit.count && snippets.has(hit.fileId)"><SnippetText :item="snippets.get(hit.fileId)!" /></span>
              <div class="location">
                <svg v-if="hit.container" class="archive-icon" aria-hidden="true" viewBox="0 0 20 20"><path d="M2 3h16v4H2zM3.5 7v10h13V7M8 10h4"/></svg>
                <span :title="hit.dir">{{ hit.container ? [hit.container.name, ...hit.memberDir.split('/')].filter(Boolean).join(' › ') : hit.dir }}</span>
                <span class="compact-meta">{{ sizeLabel(hit.size) }} · {{ date.format(hit.mtime) }}</span>
              </div>
            </div>
            <div class="details meta" aria-hidden="true"><span>{{ sizeLabel(hit.size) }}</span><span>{{ date.format(hit.mtime) }}</span></div>
            <div class="details rank" aria-hidden="true" :title="t.scoreHint">
              <strong v-if="(!pending || (windowRows.start + i < ranked && order.sort === 'score' && order.desc)) && !(hit.approx && approximating)">{{ percent(hit.score, hit.approx ? approxBest : bestScore) }}%</strong>
              <strong v-else>{{ t.verifying }}</strong>
              <span>{{ hit.offline ? t.offline : hit.count ? t.matches(hit.count) : hit.ext.toUpperCase() }}</span>
            </div>
          </button>
          <div aria-hidden="true" :style="{ height: windowRows.after + 'px' }"></div>
        </div>
        <button v-if="hits[selected] && !temporary && !pending" class="result-more"
          :style="{ top: Math.max(4, selected * rowHeight - scrollTop + 9) + 'px' }"
          :aria-label="keys.more + ' · ' + hits[selected].name" @focus="reveal"
          @click="context(undefined, hits[selected].fileId)">•••</button>
        </div>
        <button class="why" v-if="!temporary && currentSpec && !windowRows.after" @click="tools?.show('diagnose')">{{ u.why }}</button>
        <template v-if="previewShown && issued && hits[selected]">
          <div role="separator" tabindex="0" aria-orientation="vertical" class="splitter"
            :aria-label="pt.resize" :aria-valuenow="Math.round(share)" aria-valuemin="25" aria-valuemax="75"
            @pointerdown.prevent="drag" @pointermove="drag" @dblclick="share = defaultShare"
            @keydown.left.prevent="resize(share - 3)" @keydown.right.prevent="resize(share + 3)" />
          <TextPreview :class="{ approximate: hits[selected].approx }" ref="preview" :key="issued + '-' + hits[selected].fileId"
            :query-id="issued" :generation="status!.generation" :hit="hits[selected]"
            :can-summarize="!temporary && !pending" @summarize="answers?.showFiles([hits[selected].fileId])"
            @moved="guide.send('moved')" @open="open(selected)" @notice="notice = $event" />
        </template>
      </div>
      </div>
    </section>
    <section v-else class="empty" :role="problem ? 'alert' : undefined">
      <template v-if="status && indexing.running && !status.indexed && !status.failed.length">
        <progress v-if="indexing.total" :value="indexing.done" :max="indexing.total" :aria-label="f.indexing" />
        <progress v-else :aria-label="f.indexing" />
        <h2 tabindex="0" @mouseenter="showFiles" @mouseleave="hideFiles" @focus="showFiles" @blur="hideFiles">{{ indexing.label }}</h2>
        <p v-if="indexing.total">{{ indexing.done }} / {{ indexing.total }}</p>
        <p>{{ f.queryHint }}</p>
      </template>
      <template v-else-if="!status || (!active && !temporary)">
        <FolderArt width="215" height="127" />
        <h2>{{ f.start }}</h2>
        <p>{{ f.formats }}</p>
        <button class="primary" :disabled="!status" @click="projects?.show('new')">{{ f.create }}</button>
        <button class="tool" :disabled="!status || reading" @click="enter()">{{ u.temp }}</button>
      </template>
      <template v-else-if="!status.roots.length && active?.missing?.length">
        <h2>{{ f.missing }}</h2>
        <p>{{ f.allMissing }}</p>
        <button class="primary" @click="projects?.show('list')">{{ f.repair }}</button>
      </template>
      <template v-else-if="!status.indexed && (!status.failed.length || !query)">
        <h2>{{ pendingFolders.length ? f.pendingTitle : status.failed.length ? f.failed : status.roots.length ? f.empty : f.noFolders }}</h2>
        <p>{{ pendingFolders.length ? f.pendingHint : status.failed.length ? f.failedHint : f.emptyHint }}</p>
        <button v-if="!temporary" class="primary" @click="projects?.show('add')">{{ f.add }}</button>
      </template>
      <template v-else-if="problem"><h2>{{ t.invalid }}</h2><p>{{ feedback(problem) }}</p></template>
      <template v-else-if="pending || approximating"><p>{{ approximating ? u.searching : progress }}</p></template>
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
        <button v-if="!temporary && currentSpec" class="secondary" @click="tools?.show('diagnose')">{{ u.diagnose }}</button>
      </template>
      <template v-else>
        <FolderArt width="168" height="99" />
        <h2>{{ t.ready(status.indexed) }}</h2>
        <p v-if="options.regex">{{ t.regexGuide }}</p>
        <p v-else-if="options.nameOnly">{{ t.nameGuide }}</p>
        <p v-else>{{ t.textGuide }} <span>{{ u.near }}</span></p>
      </template>
    </section>
    <footer>
      <template v-if="!temporary">
      <button :disabled="!status?.indexed" @click="catalog?.show(false)">{{ f.indexed(status?.indexed ?? 0) }}</button>
      <button v-if="active && status?.indexed" @click="duplicates?.show()">{{ duplicatesText.title }}</button>
      <button class="failed-count" :disabled="!status?.failed.length" @click="catalog?.show(true)">{{ f.failedCount(status?.failed.length ?? 0) }}</button>
      <button v-if="unreadable" class="unreadable-count" :title="f.unreadableHint"
        @click="projects?.show('list')">{{ f.unreadable(unreadable) }}</button>
      <button v-if="status?.partial && pendingFolders.length && !waiting.length" @click="showPending"
        :title="f.deep">{{ f.partial(status.partial) }}</button>
      <span v-else-if="status?.partial">{{ f.partial(status.partial) }}</span>
      <div v-if="indexing.running || paused" class="index-progress">
        <progress v-if="indexing.total" :value="indexing.done" :max="indexing.total" :aria-label="indexing.label" />
        <span tabindex="0" @mouseenter="showFiles" @mouseleave="hideFiles" @focus="showFiles" @blur="hideFiles">{{ indexing.label }}<template v-if="indexing.total"> {{ indexing.done }}/{{ indexing.total }}</template></span>
        <button :title="paused ? f.resume : f.pause" :aria-label="paused ? f.resume : f.pause" @click="toggleIndex">
          <svg viewBox="0 0 20 20"><path v-if="paused" d="M6 4l9 6-9 6Z"/><path v-else d="M7 4v12M13 4v12"/></svg>
        </button>
      </div>
      <div v-if="recognition" class="index-progress recognition">
        <span :title="recognitionLabel" role="progressbar" :aria-label="f.recognizing" :aria-valuenow="recognition[0]"
          :aria-valuemax="recognition[1]" :aria-valuetext="recognitionLabel">{{ recognitionLabel }}</span>
        <button :title="recognition[3] ? f.resumeRecognition : f.pauseRecognition"
          :aria-label="recognition[3] ? f.resumeRecognition : f.pauseRecognition" @click="toggleRecognition">
          <svg viewBox="0 0 20 20"><path v-if="recognition[3]" d="M6 4l9 6-9 6Z"/><path v-else d="M7 4v12M13 4v12"/></svg>
        </button>
      </div>
      <button v-if="building" class="vector-state" @click="privacy?.show('embedding')">{{ modelText.building(building.done, building.total) }}</button>
      </template>
      <PrivacyDialog ref="privacy" :status="status" :progress="vectorProgress" @editing="answers?.forget()" @warning="notice = $event" />
      <button v-if="!temporary && status?.projectId != null" class="show-evidence" @click="evidenceDialog?.show()">{{ evidenceText.title }}</button>
      <button v-if="!temporary" class="show-settings" :class="{ updated: updates.available.value }" :aria-label="settingsLabel" :title="settingsLabel" @click="settings?.show()">
        <svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3"/><path d="M10 3h4l.7 2.1 2 .9 2-.9 2 3.5-1.6 1.6v3.6l1.6 1.6-2 3.5-2-.9-2 .9L14 21h-4l-.7-2.1-2-.9-2 .9-2-3.5 1.6-1.6v-3.6L3.3 8.6l2-3.5 2 .9 2-.9Z"/></svg>
      </button>
    </footer>
  </main>
    <DuplicatesDialog v-if="status && !temporary" ref="duplicates" :generation="status.generation" :query-id="pending || approximating ? undefined : issued" />
    <SearchDialog v-if="status" ref="tools" @health="settings?.health()" :paused="recognition?.[3]" :counting="!!ranked || approximating" :generation="status.generation" :query-id="issued" :spec="currentSpec"
      @formats="settings?.formats()" @apply="restore" @remember="remember" @project="(page, id) => projects?.show(page, '', id)" />

  <CatalogDialog v-if="status" ref="catalog" :status="status" :paused="paused || indexing.running" />
  <AnswerDialog v-if="status" ref="answers" :status="status" :query-id="issued" :pending="pending" :matched="hits.length > 0"
    @settings="privacy?.show('chat')" />
  <button v-if="menuFile" ref="fileMenu" class="file-menu" @blur="menuFile = 0" @keydown.esc.stop.prevent="closeMenu"
    @click="showSummary">{{ answerText.summarize }}</button>
  <EvidenceDialog v-if="!temporary && status && active" ref="evidenceDialog" :generation="status.generation" :project-name="active.name" />
  <GuideOverlay v-if="guide.step && !temporary" :guide="guide" :count="hits[selected]?.count" :offline="hits[selected]?.offline"
    :empty="!!status && !status.indexed && !indexing.running && !status.failed.length" :failed="stopped || (!!status && !status.indexed && !!status.failed.length && !indexing.running)"
    :no-results="!!query.trim() && elapsed != null && !pending && !hits.length"
    :indexing="indexing.running" :done="indexing.done" :total="indexing.total"
    @search="tryWord" @jump="jump(1)" @open="open(selected)" />
  <ShortcutsDialog ref="shortcuts" />
  <SettingsDialog ref="settings" @shortcuts="shortcuts?.show()" @guide="guide.send('restart')" @saved="answers?.forget()" @dictionary="searchPreferences.synonyms && search.schedule()" :projects="status?.projects ?? []" :active-id="status?.projectId ?? null" @privacy="privacy?.show($event)" @imported="answers?.forget(); privacy?.refresh()" @warning="notice = $event" />
</template>
