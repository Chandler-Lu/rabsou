<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import { nextTick, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { backend, type PageMark } from './backend'
import { previewText as t } from './messages'

const props = defineProps<{ queryId: number, fileId: number, current: number, target?: number, embedded?: boolean, loading: boolean }>()
const page = ref(props.target ?? 0)
const count = ref(0)
const zoom = ref(100)
const viewport = ref<HTMLElement>()
const src = ref('')
const error = ref('')
const marks = shallowRef<PageMark[]>([])
let serial = 0

function clear() {
  if (src.value) URL.revokeObjectURL(src.value)
  src.value = ''
  marks.value = []
}

function center() {
  const box = viewport.value
  if (!box) return
  const mark = box.querySelector<HTMLElement>('.focus')
  box.scrollTop = mark ? mark.offsetTop - box.clientHeight * .35 : 0
  box.scrollLeft = mark ? mark.offsetLeft - box.clientWidth * .25 : 0
}

async function render() {
  const id = ++serial
  const number = page.value
  const scale = zoom.value / 50
  clear()
  error.value = ''
  try {
    const bytes = await backend.pageImage(props.queryId, props.fileId, number, scale, n => {
      if (id === serial) count.value = n
    })
    if (id !== serial) return
    src.value = URL.createObjectURL(new Blob([bytes], { type: 'image/webp' }))
    const boxes = await backend.pageMarks(props.queryId, props.fileId, number, scale)
    if (id !== serial) return
    marks.value = boxes
    await nextTick()
    if (id === serial) center()
  } catch (reason) {
    if (id === serial) {
      clear()
      error.value = typeof reason === 'string' ? reason : t.pageFailed
    }
  }
}

watch([page, zoom], render, { immediate: true })
watch([() => props.current, () => props.target, () => props.loading], () => {
  if (props.loading) return
  if (page.value !== (props.target ?? 0)) page.value = props.target ?? 0
  else void nextTick(center)
})
onBeforeUnmount(() => { serial++; clear() })
</script>

<template>
  <div class="pdf-tools">
    <button v-if="!embedded" :disabled="!page" :aria-label="t.previousPage" :title="t.previousPage" @click="page--">
      <svg viewBox="0 0 20 20"><path d="m12 5-5 5 5 5"/></svg>
    </button>
    <span v-if="embedded">{{ t.embedded(page + 1) }}</span>
    <span v-else aria-live="polite">{{ page + 1 }} / {{ count || '…' }}</span>
    <button v-if="!embedded" :disabled="page + 1 >= count" :aria-label="t.nextPage" :title="t.nextPage" @click="page++">
      <svg viewBox="0 0 20 20"><path d="m8 5 5 5-5 5"/></svg>
    </button>
    <button :disabled="zoom <= 75" :aria-label="t.zoomOut" :title="t.zoomOut" @click="zoom -= 25">
      <svg viewBox="0 0 20 20"><path d="M4 10h12"/></svg>
    </button>
    <button :title="t.fit" :aria-label="t.fit" @click="zoom = 100">{{ zoom }}%</button>
    <button :disabled="zoom >= 200" :aria-label="t.zoomIn" :title="t.zoomIn" @click="zoom += 25">
      <svg viewBox="0 0 20 20"><path d="M4 10h12M10 4v12"/></svg>
    </button>
  </div>
  <div ref="viewport" class="pdf-viewport" tabindex="0" :aria-label="t.pageView" :aria-busy="!src && !error">
    <div v-if="error" class="preview-error" role="alert">{{ feedback(error) }} <button @click="render">{{ t.retry }}</button></div>
    <p v-else-if="!src">{{ t.loading }}</p>
    <div v-else class="pdf-paper" :style="{ width: zoom + '%' }">
      <img :src="src" :alt="t.page(page + 1)" @load="center" @error="error = t.pageFailed" />
      <i v-for="(m, i) in marks" :key="i" :class="{ focus: m.ordinal === current }"
        :style="{ left: m.x*100+'%', top: m.y*100+'%', width: m.w*100+'%', height: m.h*100+'%' }" />
    </div>
  </div>
</template>

<style scoped>
.pdf-tools { display: flex; align-items: center; font-size: 12px; padding: 4px 9px; color: var(--muted); }
.pdf-tools span { margin-inline: 3px; }
.pdf-tools button:nth-of-type(3) { margin-left: auto; }
@container preview (max-width: 245px) {
  .pdf-tools { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; justify-items: center; }
  .pdf-tools span { white-space: nowrap; }
}
.pdf-viewport { flex: 1; overflow: auto; background: var(--mist); padding: 12px; outline-offset: -2px; }
.pdf-viewport p { text-align: center; color: var(--muted); font-size: 13px; }
.pdf-paper { position: relative; margin: auto; box-shadow: 0 1px 5px #142e3526; }
.pdf-paper img { display: block; width: 100%; }
.pdf-paper i { position: absolute; background: #ffe35a80; outline: 1px solid #d2a60599; mix-blend-mode: multiply; }
.pdf-paper i.focus { background: #ffb73b99; outline: 1px solid #cf7200; }
</style>
