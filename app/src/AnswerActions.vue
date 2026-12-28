<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Icon from './Icon.vue'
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
        <Icon name="copy" />
        {{ t.copy }}
        <Icon name="down" class="chevron" />
      </button>
      <div :id="menuId" ref="menu" class="copy-menu" popover="auto" @beforetoggle="toggle">
        <button v-for="format in [preferred, preferred === 'markdown' ? 'plain' as const : 'markdown' as const]" :key="format"
          :class="format" @click="copy(format)">{{ format === 'markdown' ? t.markdown : t.plain }}</button>
      </div>
      <button v-if="canRegenerate" class="regenerate" @click="emit('regenerate')">
        <Icon name="retry" />
        {{ t.regenerate }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.turn-actions { display: flex; align-items: center; justify-content: flex-end; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
.tools {
  display: inline-flex; align-items: center; border: 1px solid var(--line); border-radius: var(--radius-md);
  color: var(--green); font-size: var(--text-base);
}
.tools > button { display: flex; align-items: center; gap: 6px; padding: 0 11px; white-space: nowrap; }
.tools:has(.regenerate) .copy-answer { border-radius: var(--radius-md) 0 0 var(--radius-md); }
.tools .regenerate { border-radius: 0 var(--radius-md) var(--radius-md) 0; border-left: 1px solid var(--line); }
svg { width: 15px; height: 15px; }
.chevron { width: 12px; }
.tools:has(:popover-open) .copy-answer { background: var(--active); }
.tools:has(:popover-open) .chevron { transform: rotate(180deg); }
.copy-menu {
  position: fixed; inset: auto; margin: 0; width: max-content; padding: 5px;
  background: var(--paper); color: var(--ink); border: 1px solid var(--line); border-radius: var(--radius-md);
  box-shadow: var(--shadow-pop);
}
.copy-menu button { display: block; text-align: start; width: 100%; padding: 6px 10px; }
</style>
