<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed } from 'vue'
import { isSpreadsheet } from './filters'
import type { Preview } from './backend'
import { locationLabel, previewRows } from './preview'

const props = defineProps<{ page: Preview, current: number, ext: string, offline?: boolean }>()
const emit = defineEmits<{ picture: [ordinal: number] }>()
const rows = computed(() => previewRows(props.page, props.current, props.ext))
const gutter = computed(() => Math.max(4.5, (props.page.locs.at(-1)?.label.length ?? 0) + 1.5) + 'ch')
</script>

<template>
  <div class="preview-page" :data-offset="page.offset" :style="{ '--gutter': gutter }" :role="isSpreadsheet(ext) ? 'table' : undefined">
    <template v-for="row in rows" :key="row.loc.start">
      <button v-if="row.heading && row.loc.kind === 'embedded'" class="page-label" :disabled="offline"
        @click="emit('picture', row.loc.page ?? 0)">{{ locationLabel(row.loc) }}</button>
      <div v-else-if="row.heading" class="page-label">{{ locationLabel(row.loc) }}</div>
      <div class="reading-row" :class="row.loc.kind" :role="row.loc.kind === 'cell' ? 'row' : undefined">
        <span v-if="row.loc.kind === 'line'" aria-hidden="true" class="line-number">{{ row.loc.label }}</span>
        <span v-if="row.loc.kind === 'cell'" class="address" role="rowheader">{{ row.loc.label }}</span>
        <div class="reading-text" :data-start="page.offset + row.loc.start" :data-level="row.loc.heading"
          :role="row.loc.heading ? 'heading' : row.loc.kind === 'cell' ? 'cell' : undefined"
          :aria-level="row.loc.heading">
          <template v-for="(piece, i) in row.pieces" :key="i"><mark
            v-if="piece.style === 'hit' || piece.style === 'focus'" :class="piece.style"
            :data-break="piece.text === '\n' || undefined">{{ piece.text }}</mark><span
              v-else-if="piece.style" :class="piece.style">{{ piece.text }}</span><template v-else>{{ piece.text }}</template></template>
        </div>
      </div>
    </template>
  </div>
</template>
