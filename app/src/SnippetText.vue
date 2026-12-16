<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed } from 'vue'
import type { Snippet } from './backend'

const props = defineProps<{ item: Snippet }>()
const pieces = computed(() => {
  const { text, marks } = props.item
  const parts = []
  let last = 0
  for (const [start, end] of marks) {
    parts.push({ plain: text.slice(last, start), match: text.slice(start, end) })
    last = end
  }
  return { parts, tail: text.slice(last) }
})
</script>

<template>
  <template v-for="(piece, i) of pieces.parts" :key="i">{{ piece.plain }}<mark>{{ piece.match }}</mark></template>{{ pieces.tail }}
</template>
