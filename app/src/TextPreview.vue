<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue'
import { backend, type Hit, type Preview, type PreviewRequest } from './backend'
import { selectedRange } from './evidence'
import { keyboardText as keys, answerText, evidenceText, previewText as t } from './messages'
import { fullPath, locationLabel } from './preview'
import PreviewPage from './PreviewPage.vue'
import PdfView from './PdfView.vue'

const props = defineProps<{ canSummarize?: boolean, hit: Hit, queryId: number, generation: number }>()
const emit = defineEmits<{ moved: [], summarize: [], open: [], notice: [text: string] }>()
const reader = ref<HTMLElement>()
const pages = shallowRef<Preview[]>([])
const current = ref(0)
const loading = ref(false)
const error = ref('')
const copied = ref(false)
let copyTimer: ReturnType<typeof setTimeout>
let requestId = 0
let retry: PreviewRequest = {}
const path = computed(() => fullPath(props.hit.dir, props.hit.name))
const previewExt = computed(() => props.hit.previewExt ?? props.hit.ext)
const first = computed(() => pages.value[0])
const last = computed(() => pages.value.at(-1))
const original = ref(false)
const picture = ref<number>()
function showPicture(ordinal: number) {
  picture.value = ordinal
  original.value = true
}
const location = computed(() => {
  for (const page of pages.value) {
    const mark = page.marks[page.ordinals.indexOf(current.value)]
    if (mark) return page.locs.find(loc => loc.start <= mark[0] && mark[0] < loc.end)
  }
})
const label = computed(() => props.hit.count ? locationLabel(location.value) : t.nameOnly)

function center() {
  const box = reader.value
  const target = box?.querySelector<HTMLElement>('mark.focus')
  if (!box || !target) return
  const top = target.getBoundingClientRect().top - box.getBoundingClientRect().top
  box.scrollTop += top - box.clientHeight * .36
}

async function read(request: PreviewRequest = {}) {
  const id = ++requestId
  loading.value = true
  error.value = ''
  retry = request
  try {
    const page = await backend.preview(props.queryId, props.hit.fileId, request)
    if (id !== requestId || !reader.value) return
    const box = reader.value
    if (!page?.text) {
      if (!request.direction) pages.value = []
      return
    }
    if (!request.direction) {
      pages.value = [page]
      await nextTick()
      if (id === requestId) center()
      return
    }
    // 保留当前窗口及两侧内容。以原窗口在视口中的位置为锚点，向前续读时不跳动。
    const before = request.direction === 'before'
    const anchor = before ? first.value : last.value
    const element = box.querySelector<HTMLElement>('[data-offset="' + anchor?.offset + '"]')
    const top = element?.getBoundingClientRect().top
    pages.value = before ? [page, ...pages.value.slice(0, 2)] : [...pages.value.slice(-2), page]
    await nextTick()
    if (id === requestId && element && top != null) box.scrollTop += element.getBoundingClientRect().top - top
  } catch (reason) {
    if (id === requestId) error.value = typeof reason === 'string' ? reason : t.readFailed
  } finally {
    if (id === requestId) loading.value = false
  }
}

function more(direction: 'before' | 'after') {
  if (loading.value || !first.value || !last.value) return
  const around = direction === 'before' ? first.value.offset : last.value.offset + last.value.text.length
  void read({ around, direction })
}

function scroll() {
  const box = reader.value
  if (!box || loading.value || error.value || box.scrollHeight <= box.clientHeight) return
  if (box.scrollTop < 36 && first.value?.offset) more('before')
  else if (box.scrollHeight - box.scrollTop - box.clientHeight < 36 && last.value?.more) more('after')
}

async function jump(delta: number) {
  const count = props.hit.count
  if (!count) return
  if (picture.value != null) {
    picture.value = undefined
    original.value = false
  }
  const selection = document.getSelection()
  if (reader.value?.contains(selection?.anchorNode ?? null)) selection?.removeAllRanges()
  const from = current.value
  current.value = (current.value + delta + count) % count
  const here = pages.value.some(page => {
    const mark = page.marks[page.ordinals.indexOf(current.value)]
    return mark && (mark[0] > 0 || !page.offset)
  })
  if (here) {
    requestId++
    loading.value = false
    error.value = ''
    await nextTick(center)
  } else await read({ hitIndex: current.value })
  if (current.value !== from && !error.value && location.value) emit('moved')
}

function extend(event: KeyboardEvent) {
  const box = reader.value
  if (!box || event.target !== box || !event.shiftKey || !event.key.startsWith('Arrow')) return
  const selection = document.getSelection()
  const anchor = box.querySelector('mark.focus') ?? box.querySelector('.reading-text')
  if (!selection || !anchor) return
  event.preventDefault()
  if (!box.contains(selection.anchorNode) || selection.isCollapsed && selection.anchorNode === box) {
    selection.collapse(anchor.firstChild ?? anchor, 0)
  }
  const horizontal = event.key === 'ArrowLeft' || event.key === 'ArrowRight'
  const backwards = event.key === 'ArrowLeft' || event.key === 'ArrowUp'
  const original = selection.rangeCount ? selection.getRangeAt(0).cloneRange() : undefined
  selection.modify('extend', backwards ? 'backward' : 'forward', horizontal ? 'character' : 'line')
  if (!box.contains(selection.focusNode) && original) {
    selection.removeAllRanges()
    selection.addRange(original)
  }
}

async function saveExcerpt() {
  const selection = document.getSelection()
  const box = reader.value
  if (!box) return
  let range
  if (selection?.rangeCount && !selection.isCollapsed && box.contains(selection.anchorNode)) {
    range = selectedRange(box, selection.getRangeAt(0), props.hit.fileId)
  } else {
    const paragraph = box.querySelector('mark.focus')?.closest('.reading-text')
    if (paragraph) {
      const text = document.createRange()
      text.selectNodeContents(paragraph)
      range = selectedRange(box, text, props.hit.fileId)
    }
  }
  if (!range) { emit('notice', evidenceText.select); return }
  try {
    await backend.evidenceAdd(props.generation, [range], 'preview')
    emit('notice', evidenceText.added)
  } catch (e) { emit('notice', typeof e === 'string' ? feedback(e) : evidenceText.failed) }
}

async function copy() {
  try {
    await navigator.clipboard.writeText(path.value)
    copied.value = true
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => { copied.value = false }, 1700)
  } catch {
    emit('notice', t.copyFailed)
  }
}

async function reveal() {
  try {
    await backend.reveal(props.hit.fileId, props.generation)
  } catch (reason) {
    emit('notice', typeof reason === 'string' ? reason : t.revealFailed)
  }
}

onMounted(() => void read())
onBeforeUnmount(() => { requestId++; clearTimeout(copyTimer) })
defineExpose({ jump })
</script>

<template>
  <section data-guide="preview" class="preview" :aria-label="t.title">
    <div class="sr-only" aria-live="polite" aria-atomic="true">{{ original && previewExt === 'pdf' ? keys.pdf : hit.count ? keys.hit.replace('{i}', String(current + 1)).replace('{n}', String(hit.count)) : '' }}</div>
    <div class="preview-head">
      <strong :title="path || hit.name">{{ hit.name }}</strong>
      <button v-if="canSummarize && !original" class="add-evidence" :title="evidenceText.add" :aria-label="evidenceText.add" @mousedown.prevent @click="saveExcerpt">
        <svg viewBox="0 0 24 24"><path d="M5 3h14v18l-7-5-7 5ZM9 9h6m-3-3v6"/></svg>
      </button>
      <button v-if="canSummarize" class="summarize" :title="answerText.summarize" :aria-label="answerText.summarize" @click="emit('summarize')">
        <svg viewBox="0 0 24 24"><path d="M5 3h14v18H5zM8 8h8m-8 4h8m-8 4h4" /></svg>
      </button>
      <button data-guide="open" :title="t.open" :aria-label="t.open" :disabled="hit.offline" @click="emit('open')">
        <svg viewBox="0 0 24 24"><path d="M14 4h6v6M20 4 10 14M11 5H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-6"/></svg>
      </button>
      <button :title="t.reveal" :aria-label="t.reveal" :disabled="hit.offline" @click="reveal">
        <svg viewBox="0 0 24 24"><path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>
      </button>
      <button :title="copied ? t.copied : t.copy" :aria-label="t.copy" :disabled="!path" @click="copy">
        <svg viewBox="0 0 24 24"><path v-if="copied" d="m4 12 5 5L20 6"/><path v-else d="M8 8h12v13H8ZM4 16H3V3h12v1"/></svg>
      </button>
    </div>
    <div v-if="hit.container" class="member-notice">{{ t.memberNotice }}</div>
    <div class="preview-tools">
      <div v-if="picture != null || location?.kind === 'embedded' || ['pdf','png','jpg','jpeg','bmp','webp','tif','tiff','heic','heif','hif'].includes(previewExt)" class="view-mode">
        <button :aria-pressed="!original" @click="original = false; picture = undefined; nextTick(center)">{{ t.text }}</button>
        <button :aria-pressed="original" :disabled="hit.offline || (loading && !first)" @click="location?.kind === 'embedded' ? showPicture(location.page ?? 0) : original = true">{{ previewExt === 'pdf' ? t.pdf : t.picture }}</button>
      </div>
      <span :title="label">{{ original ? '' : label }}</span>
      <small v-if="hit.offline">{{ t.offline }}</small>
      <small v-if="first?.partial">{{ t.partial }}</small>
      <div v-if="hit.count" class="jump">
        <button :title="t.previous + ' (Shift+F3)'" :aria-label="t.previous" @click="jump(-1)">
          <svg viewBox="0 0 20 20"><path d="m5 12 5-5 5 5"/></svg>
        </button>
        <span aria-hidden="true">{{ current + 1 }} / {{ hit.count }}</span>
        <button data-guide="next" :title="t.next + ' (F3)'" :aria-label="t.next" @click="jump(1)">
          <svg viewBox="0 0 20 20"><path d="m5 8 5 5 5-5"/></svg>
        </button>
      </div>
    </div>
    <div v-if="first?.lowConfidence?.length" class="preview-error" role="status" :title="t.uncertainPages(first.lowConfidence)">{{ t.uncertain }}</div>
    <div v-if="error" class="preview-error" role="alert">{{ feedback(error) }} <button @click="read(retry)">{{ t.retry }}</button></div>
    <PdfView v-if="original" :file-id="hit.fileId" :query-id="queryId" :current="current"
      :target="picture ?? location?.page" :embedded="picture != null" :loading="loading" />
    <div v-show="!original" ref="reader" class="reader" tabindex="0" role="region" :aria-label="t.title + ' · ' + keys.select" @keydown="extend" :aria-busy="loading" @scroll.passive="scroll">
      <p v-if="!pages.length && !error">{{ loading ? t.loading : t.noText }}</p>
      <button v-if="first?.offset" class="more" :disabled="loading" @click="more('before')">{{ t.before }}</button>
      <PreviewPage v-for="page in pages" :key="page.offset" :page="page" :current="current" :ext="previewExt" :offline="hit.offline" @picture="showPicture" />
      <button v-if="last?.more" class="more" :disabled="loading" @click="more('after')">{{ t.after }}</button>
    </div>
  </section>
</template>
