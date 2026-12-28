<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import type { useGuide } from './guide'
import { animate } from './motion'
import FolderArt from './FolderArt.vue'
import { guideText as t, previewText } from './messages'

const props = defineProps<{
  guide: ReturnType<typeof useGuide>, count?: number, offline?: boolean, empty: boolean, failed: boolean,
  noResults: boolean, done: number, total: number, indexing: boolean
}>()
const emit = defineEmits<{ search: [word: string], open: [], jump: [] }>()
const outline = ref<HTMLElement>()
const card = ref<HTMLElement>()
const step = computed(() => props.guide.step)
const repeat = computed(() => step.value > 1 && props.count == null)
const anchor = computed(() => step.value === 1 ? '' : repeat.value || step.value === 2 ? 'search'
  : step.value === 3 ? 'preview' : 'open')
const title = computed(() => [ '', t.welcome, t.search, t.preview, t.open ][step.value])
const spot = ref<Record<string,string>>()
const position = ref<Record<string,string>>()
let observed: Element | null = null
let observer: ResizeObserver | undefined
let mutations: MutationObserver | undefined
let frame = 0
function target() {
  return anchor.value ? document.querySelector<HTMLElement>('[data-guide="' + anchor.value + '"]') : null
}
function measure() {
  frame = 0
  const panel = card.value
  if (!panel || props.guide.collapsed) return
  const element = target()
  if (element !== observed) {
    if (observed) observer?.unobserve(observed)
    observed = element
    if (element) observer?.observe(element)
  }
  const area = element?.getBoundingClientRect()
  // 预览栏可贴着窗口边缘，四边都给 3px 描边和外侧留白预留空间。
  const inset = 6
  if (!area?.width || !area.height || area.right <= inset || area.bottom <= inset
      || area.left >= innerWidth - inset || area.top >= innerHeight - inset) {
    spot.value = undefined
    position.value = undefined
    return
  }
  const px = (n: number) => Math.round(n) + 'px'
  spot.value = {
    top: px(Math.max(inset, area.top - 4)), bottom: px(Math.max(inset, innerHeight - area.bottom - 4)),
    left: px(Math.max(inset, area.left - 4)), right: px(Math.max(inset, innerWidth - area.right - 4)),
  }
  const gap = 17, margin = 12
  const width = panel.offsetWidth, height = panel.offsetHeight
  const maxY = innerHeight - height - margin
  const maxX = innerWidth - width - margin
  // 两步共用预览栏左侧的空间，窄窗口下收窄卡片，露出命中和高亮框。
  const preview = element?.closest('[data-guide="preview"]')?.getBoundingClientRect()
  const space = preview ? Math.floor(preview.left - gap - margin) : 0
  let left = area.left, top = area.bottom + gap
  if (preview && space >= 200) {
    left = preview.left - width - gap
    top = innerWidth < 740 ? margin : preview.top
  } else if (area.left >= width + 2 * gap && anchor.value !== 'search') {
    left = area.left - width - gap
    top = area.top
  } else if (top > maxY && area.top - height > gap) {
    top = area.top - height - gap
  } else if (top > maxY && anchor.value === 'preview') {
    left = margin
    top = margin
  }
  position.value = {
    left: px(Math.max(margin, Math.min(left, maxX))),
    top: px(Math.max(margin, Math.min(top, maxY))),
    maxWidth: space >= 200 ? px(space) : '',
  }
}
function schedule() {
  if (!frame) frame = requestAnimationFrame(measure)
}
function reveal() {
  if (!card.value) return
  observed?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  schedule()
}
function outside(e: PointerEvent) {
  if (props.guide.busy || !(e.target instanceof Element) || e.target.closest('.guide-card,.guide-mini,.result')) return
  if (!target()?.contains(e.target)) props.guide.collapsed = true
}
function keyboard(e: KeyboardEvent) {
  if (e.isComposing || document.querySelector('dialog[open]')) return
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopImmediatePropagation()
    props.guide.send('finish')
  } else if (e.key === 'Enter' && e.target === card.value) {
    e.preventDefault()
    if (step.value === 4 && !repeat.value) {
      if (!props.offline) emit('open')
    } else if (step.value === 3 && (props.count ?? 0) > 1) emit('jump')
    else if (step.value === 1 && props.guide.paths.length) card.value?.querySelector('input')?.focus()
    else if (step.value === 1) void props.guide.choose()
    else props.guide.focusTarget(2)
  }
}
async function enter() {
  const before = spot.value && outline.value?.getBoundingClientRect()
  await nextTick()
  observer?.disconnect()
  observed = null
  if (!card.value) return
  observer?.observe(card.value)
  measure()
  card.value.focus({ preventScroll: true })
  await nextTick()
  if (before && spot.value && outline.value) {
    const next = outline.value.getBoundingClientRect()
    animate(outline.value, [
      { transform: 'translate(' + (before.x - next.x) + 'px,' + (before.y - next.y) + 'px)' },
      { transform: 'none' },
    ], 'slow')
  }
}
watch(() => props.guide.paths.length > 0, async naming => {
  await nextTick()
  if (step.value !== 1) return
  card.value?.querySelector<HTMLElement>(naming ? 'form input' : '.start-options .primary')?.focus()
})
watch([step, () => props.guide.collapsed], enter)
watch(anchor, () => nextTick(schedule))
onMounted(() => {
  observer = new ResizeObserver(reveal)
  mutations = new MutationObserver(schedule)
  mutations.observe(document.querySelector('#app')!, { childList: true, subtree: true })
  window.addEventListener('resize', reveal)
  window.addEventListener('scroll', schedule, true)
  window.addEventListener('pointerdown', outside, true)
  window.addEventListener('keydown', keyboard, true)
  void enter()
})
onUnmounted(() => {
  observer?.disconnect()
  mutations?.disconnect()
  cancelAnimationFrame(frame)
  window.removeEventListener('resize', reveal)
  window.removeEventListener('scroll', schedule, true)
  window.removeEventListener('pointerdown', outside, true)
  window.removeEventListener('keydown', keyboard, true)
})
</script>

<template>
  <Teleport to="body">
    <button v-if="guide.collapsed" class="guide-mini" @click="guide.collapsed = false">
      <span>{{ step }} / 4 · {{ title }}</span><strong>{{ t.continue }}</strong>
    </button>
    <div v-else class="guide-layer">
      <div ref="outline" class="guide-spot" aria-hidden="true" :class="{ full: !spot }" :style="spot" />
      <section ref="card" class="guide-card" :class="{ centered: !position, welcome: step === 1 }"
        :style="position" role="dialog" aria-labelledby="guide-title" aria-describedby="guide-copy" tabindex="-1">
        <div class="guide-heading">
          <span>{{ step }} / 4</span>
          <i v-for="n in 4" :key="n" :class="{ filled: n <= step }" />
          <button class="guide-skip" @click="guide.send('finish')">{{ t.skip }}</button>
        </div>
        <FolderArt v-if="step === 1 && !guide.paths.length" width="134" height="79" />
        <h2 id="guide-title" aria-live="polite">{{ title }}</h2>
        <div id="guide-copy">
          <template v-if="step === 1">
            <form v-if="guide.paths.length" @submit.prevent="guide.create(false)">
              <label>{{ t.name }}<input v-model="guide.name" :disabled="guide.busy" required maxlength="100" /></label>
              <div class="guide-form-actions">
                <button type="button" class="secondary" :disabled="guide.busy"
                  @click="guide.paths = []; guide.error = ''">{{ t.back }}</button>
                <button type="submit" class="primary" :disabled="guide.busy || !guide.name.trim()">{{ t.create }}</button>
              </div>
            </form>
            <div v-else class="start-options">
              <button class="primary" :disabled="guide.busy" @click="guide.choose">{{ t.own }}</button>
              <button class="secondary" :disabled="guide.busy" @click="guide.create(true)">{{ t.try }}</button>
            </div>
          </template>
          <template v-else-if="step === 2 || repeat">
            <p>{{ failed ? t.failed : empty ? t.empty : noResults ? t.notFound : t.type }}</p>
            <p v-if="indexing">{{ total ? t.progress(done,total) : t.building }}</p>
            <div class="guide-buttons">
              <button v-for="word in guide.words" :key="word" class="suggest" @click="emit('search', word)">{{ word }}</button>
              <button v-if="!empty && !failed" class="link" @click="guide.focusTarget(2)">{{ t.toSearch }}</button>
              <button v-if="empty || failed || noResults" class="link" @click="guide.send('restart')">{{ t.change }}</button>
            </div>
          </template>
          <template v-else-if="step === 3">
            <p>{{ (count ?? 0) > 1 ? t.move : t.single }}</p>
            <button v-if="(count ?? 0) > 1" class="primary" @click="emit('jump')">{{ previewText.next }}</button>
            <div v-else class="guide-buttons">
              <button class="link" @click="guide.send('restart')">{{ t.change }}</button>
              <button class="link" @click="guide.focusTarget(2)">{{ t.toSearch }}</button>
            </div>
          </template>
          <template v-else>
            <p>{{ offline ? previewText.offline : t.openHint }}</p>
            <div class="guide-buttons finish">
              <button class="link" @click="guide.send('finish')">{{ t.finish }}</button>
              <button class="primary" :disabled="offline" @click="emit('open')">{{ previewText.open }}</button>
            </div>
          </template>
          <p v-if="guide.error" role="alert">{{ guide.error }}</p>
        </div>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.guide-layer { position: fixed; inset: 0; pointer-events: none; z-index: var(--z-guide); }
.guide-spot { position: absolute; border-radius: var(--radius-md); outline: 3px solid var(--green); box-shadow: var(--shadow-mask); }
.guide-spot.full { inset: 0; background: rgb(5 29 30 / 38%); outline: none; }
.guide-card, .guide-mini { pointer-events: auto; position: fixed; padding: 18px 20px; border: 1px solid var(--edge); border-radius: var(--radius-lg); background: var(--paper); box-shadow: var(--shadow-sheet); }
.guide-card { width: min(310px, calc(100vw - 24px)); max-height: calc(100vh - 24px); overflow: auto; outline: none; }
.guide-card.welcome { width: min(435px, calc(100vw - 24px)); text-align: center; padding: 20px 26px 26px; }
.centered { left: 50%; top: 50%; transform: translate(-50%, -50%); }
.guide-heading, .guide-buttons, .guide-mini { display: flex; align-items: center; gap: 6px; }
.guide-heading { font-size: var(--text-sm); color: var(--muted); }
.guide-heading span { margin-right: 3px; font-weight: 600; }
.guide-heading i { height: 4px; border-radius: var(--radius-sm); background: var(--line); width: 19px; }
.guide-heading .filled { background: var(--green); }
.guide-skip { margin-left: auto; padding: 3px 0 3px 8px; }
.guide-card h2 { font-size: var(--text-xl); margin: 9px 0 8px; line-height: 1.45; }
.welcome h2 { font-size: var(--text-2xl); margin: 10px auto 20px; text-wrap: balance; }
.guide-card :deep(svg) { margin: 8px auto; }
.start-options { display: grid; gap: 10px; }
.guide-card button { min-height: 27px; }
.guide-card .primary, .guide-card .secondary { padding: 8px 12px; border-radius: var(--radius-md); }
.secondary { border: 1px solid var(--edge); color: var(--green); }
.secondary:enabled:hover { background: var(--mist); }
.guide-form-actions { display: flex; flex-wrap: wrap; align-items: center; justify-content: flex-end; gap: 12px; margin-top: 20px; }
.guide-card .guide-form-actions button { min-width: 88px; min-height: 38px; padding: 7px 18px; }
.guide-card p { color: var(--muted); margin-bottom: 10px; }
.guide-card [role="alert"] { color: var(--warning); }
.guide-buttons { flex-wrap: wrap; gap: 8px 15px; }
.guide-buttons.finish { justify-content: flex-end; }
.guide-card .link, .guide-mini strong { color: var(--green); }
.suggest { background: var(--active); color: var(--green); font-weight: 600; padding: 4px 10px; border-radius: var(--radius-md); }
.guide-card input { border: 1px solid var(--edge); width: 100%; padding: 7px 10px; border-radius: var(--radius-md); margin-top: 6px; }
.guide-card label { text-align: left; display: block; }
.guide-mini { z-index: var(--z-guide); bottom: 55px; right: 16px; gap: 16px; padding: 10px 14px; max-width: calc(100vw - 32px); }
.guide-mini span { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.guide-mini strong { flex-shrink: 0; }
</style>
