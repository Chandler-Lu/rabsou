<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { onUnmounted, ref, useId } from 'vue'
import type { Answer } from './backend'
import { formatAnswer, type CopyFormat } from './answerCopy'
import { answerText as t } from './messages'

const props = defineProps<{ answer: Answer, canRegenerate: boolean }>()
const emit = defineEmits<{ regenerate: [] }>()
const menuId = useId()
const trigger = ref<HTMLButtonElement>()
const menu = ref<HTMLElement>()
const status = ref<'copied' | 'copyFailed'>()
const preferred = ref<CopyFormat>('markdown')
const key = 'rabsou.answer.copyFormat'

function dismiss() {
  menu.value?.hidePopover()
}

function detach() {
  window.removeEventListener('resize', dismiss)
  document.removeEventListener('scroll', dismiss, true)
}
onUnmounted(detach)

function toggle(event: ToggleEvent) {
  if (event.newState === 'closed') return detach()
  status.value = undefined
  try { preferred.value = localStorage.getItem(key) === 'plain' ? 'plain' : 'markdown' } catch { /* 无存储权限时使用默认格式 */ }
  // 菜单在弹窗的滚动区域外显示，查看靠近窗口顶部的旧回答时向下展开。
  const rect = trigger.value!.getBoundingClientRect()
  const style = menu.value!.style
  style.right = Math.min(innerWidth - rect.right, rect.left) + 'px'
  style.bottom = rect.top >= 110 ? innerHeight - rect.top + 6 + 'px' : 'auto'
  style.top = rect.top >= 110 ? 'auto' : rect.bottom + 6 + 'px'
  window.addEventListener('resize', dismiss)
  document.addEventListener('scroll', dismiss, true)
}

async function copy(format: CopyFormat) {
  dismiss()
  try {
    await navigator.clipboard.writeText(formatAnswer(props.answer, format))
    status.value = 'copied'
    preferred.value = format
    try { localStorage.setItem(key, format) } catch { /* 仅记住本次选择 */ }
  } catch { status.value = 'copyFailed' }
}
</script>

<template>
  <div class="turn-actions">
    <small v-if="status" role="status" :class="{ caution: status === 'copyFailed' }">{{ t[status] }}</small>
    <div class="tools">
      <button ref="trigger" class="copy-answer" :popovertarget="menuId">
        <svg viewBox="0 0 20 20" aria-hidden="true"><rect x="7" y="7" width="10.5" height="11" rx="2"/><path d="M4 13H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1v1"/></svg>
        {{ t.copy }}
        <svg class="chevron" viewBox="0 0 16 16" aria-hidden="true"><path d="m3 6 5 5 5-5"/></svg>
      </button>
      <div :id="menuId" ref="menu" class="copy-menu" popover="auto" @beforetoggle="toggle">
        <button v-for="format in [preferred, preferred === 'markdown' ? 'plain' as const : 'markdown' as const]" :key="format"
          :class="format" @click="copy(format)">{{ format === 'markdown' ? t.markdown : t.plain }}</button>
      </div>
      <button v-if="canRegenerate" class="regenerate" @click="emit('regenerate')">
        <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M3 3v5h5M3.5 7.5A7 7 0 1 1 3.4 12"/></svg>
        {{ t.regenerate }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.turn-actions { display: flex; align-items: center; justify-content: flex-end; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
.tools {
  display: inline-flex; align-items: center; border: 1px solid var(--line); border-radius: 8px;
  color: var(--green); font-size: 13px;
}
.tools > button { display: flex; align-items: center; gap: 6px; padding: 0 11px; white-space: nowrap; }
.tools:has(.regenerate) .copy-answer { border-radius: 7px 0 0 7px; }
.tools .regenerate { border-radius: 0 7px 7px 0; border-left: 1px solid var(--line); }
svg { width: 15px; height: 15px; }
.chevron { width: 12px; }
.tools:has(:popover-open) .copy-answer { background: var(--active); }
.tools:has(:popover-open) .chevron { transform: rotate(180deg); }
.copy-menu {
  position: fixed; inset: auto; margin: 0; width: max-content; padding: 5px;
  background: var(--paper); color: var(--ink); border: 1px solid var(--line); border-radius: 9px;
  box-shadow: 0 8px 28px #061a2024, 0 2px 6px #061a200d;
}
.copy-menu button { display: block; text-align: start; width: 100%; padding: 6px 10px; }
</style>
