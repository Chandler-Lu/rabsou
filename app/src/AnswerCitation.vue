<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { onBeforeUnmount, ref, useId } from 'vue'
import type { Reference } from './backend'
import { answerText as t } from './messages'
import { sourceLabel } from './preview'

defineProps<{ sources: Reference[] }>()
const emit = defineEmits<{ jump: [source: Reference], hover: [source?: Reference], focus: [source?: Reference] }>()
const id = useId()
const trigger = ref<HTMLButtonElement>()
const list = ref<HTMLElement>()
const expanded = ref(false)
let panel: Element | null = null
let openedAt = 0

// 聚焦出处时，浏览器可能先滚动正文、再延迟派发事件。仅在打开后实际移动时收起。
function onScroll() {
  if (panel && panel.scrollTop !== openedAt) dismiss()
}

function dismiss() {
  list.value?.hidePopover()
}
function detach() {
  window.removeEventListener('resize', dismiss)
  panel?.removeEventListener('scroll', onScroll)
  panel = null
}
onBeforeUnmount(detach)

function toggle(event: ToggleEvent) {
  expanded.value = event.newState === 'open'
  if (!expanded.value) {
    detach()
    emit('hover')
    emit('focus')
    return
  }
  const anchor = trigger.value!
  const rect = anchor.getBoundingClientRect()
  const style = list.value!.style
  const above = rect.top > innerHeight - rect.bottom
  style.left = Math.max(12, Math.min(rect.left, innerWidth - 332)) + 'px'
  style.top = above ? 'auto' : rect.bottom + 5 + 'px'
  style.bottom = above ? innerHeight - rect.top + 5 + 'px' : 'auto'
  style.maxHeight = Math.min(264, (above ? rect.top : innerHeight - rect.bottom) - 18) + 'px'
  window.addEventListener('resize', dismiss)
  panel = anchor.closest('.scroll')
  openedAt = panel?.scrollTop ?? 0
  panel?.addEventListener('scroll', onScroll)
}

function visit(source: Reference) {
  dismiss()
  emit('jump', source)
}
</script>

<template>
  <span class="references">
    <button class="citation" :aria-label="t.source(sources[0].id)"
      :title="sources[0].name + ' · ' + sourceLabel(sources[0].location)"
      @pointerenter="emit('hover', sources[0])" @pointerleave="emit('hover')"
      @focus="emit('focus', sources[0])" @blur="emit('focus')" @click="visit(sources[0])">{{ sources[0].id }}</button>
    <template v-if="sources.length > 1">
      <button ref="trigger" class="more-sources" :popovertarget="id" :aria-expanded="expanded"
        :aria-label="t.source(sources.slice(1).map(s => s.id).join(', '))"
        :title="t.sources + ' +' + (sources.length - 1)">+{{ sources.length - 1 }}</button>
      <span :id="id" ref="list" class="citation-list" popover="auto" role="group" :aria-label="t.sources" @beforetoggle="toggle">
        <template v-if="expanded">
          <button v-for="source in sources.slice(1)" :key="source.id"
            @pointerenter="emit('hover', source)" @pointerleave="emit('hover')"
            @focus="emit('focus', source)" @blur="emit('focus')" @click="visit(source)">
            <strong>{{ source.id }}</strong>
            <bdi>{{ source.name }}</bdi>
            <small>{{ sourceLabel(source.location) }}</small>
          </button>
        </template>
      </span>
    </template>
  </span>
</template>

<style scoped>
.references {
  display: inline-flex; vertical-align: .2em; margin-inline: 2px;
  font-size: var(--text-xs); line-height: 1.4; white-space: nowrap;
  color: var(--muted); background: var(--mist); border-radius: var(--radius-sm);
}
.references > button { min-height: 0; padding-inline: var(--space-1); font-weight: 500; border-radius: var(--radius-sm); }
.references .more-sources { padding-left: 2px; }
.references button:is(:hover, :focus-visible, [aria-expanded=true]) { background: var(--soft); color: var(--green); }
.citation-list {
  position: fixed; inset: auto; margin: 0; width: min(320px, calc(100vw - 24px));
  padding: var(--space-1); border: 1px solid var(--line); border-radius: var(--radius-md);
  background: var(--paper); color: var(--ink); box-shadow: var(--shadow-pop); overflow: auto;
  overscroll-behavior: contain; font-size: var(--text-base);
}
.citation-list button {
  width: 100%; display: flex; gap: var(--space-2); align-items: center;
  padding: var(--space-2); text-align: left;
}
.citation-list strong { min-width: 2em; text-align: center; color: var(--green); font-size: var(--text-sm); }
.citation-list bdi { flex: 1; overflow: hidden; text-overflow: ellipsis; }
.citation-list small { color: var(--muted); max-width: 45%; white-space: normal; overflow-wrap: anywhere; }
</style>
