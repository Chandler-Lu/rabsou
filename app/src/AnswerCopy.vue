<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { ref } from 'vue'
import type { Answer } from './backend'
import { formatAnswer, type CopyFormat } from './answerCopy'
import { answerText as t } from './messages'

const props = defineProps<{ answer: Answer }>()
const menu = ref<HTMLDetailsElement>()
const status = ref<'copied' | 'copyFailed'>()
const preferred = ref<CopyFormat>('markdown')
const key = 'rabsou.answer.copyFormat'

function refresh() {
  if (!menu.value?.open) return
  status.value = undefined
  try { preferred.value = localStorage.getItem(key) === 'plain' ? 'plain' : 'markdown' } catch { /* 无存储权限时使用默认格式 */ }
}

async function copy(format: CopyFormat) {
  menu.value!.open = false
  try {
    await navigator.clipboard.writeText(formatAnswer(props.answer, format))
    status.value = 'copied'
    preferred.value = format
    try { localStorage.setItem(key, format) } catch { /* 仅记住本次选择 */ }
  } catch { status.value = 'copyFailed' }
}
</script>

<template>
  <small v-if="status" role="status" :class="{ caution: status === 'copyFailed' }">{{ t[status] }}</small>
  <details ref="menu" class="copy-answer" @toggle="refresh" @keydown.esc.prevent.stop="menu!.open = false">
    <summary>{{ t.copy }}</summary>
    <button v-for="format in [preferred, preferred === 'markdown' ? 'plain' as const : 'markdown' as const]" :key="format"
      :class="format" @click="copy(format)">{{ format === 'markdown' ? t.markdown : t.plain }}</button>
  </details>
</template>

<style scoped>
.copy-answer { font-size: 13px; }
summary { color: var(--green); cursor: pointer; padding: 7px 10px; }
.copy-answer button { display: block; text-align: start; width: 100%; }
</style>
