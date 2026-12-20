<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import type { Bucket, Facets } from './backend'
import type { Filters } from './filters'
import { duplicatesText, filterText, toolsText as t } from './messages'
const props = defineProps<{ data: Facets, filters: Filters, temporary: boolean }>()
const emit = defineEmits<{ apply: [filters: Filters], duplicates: [] }>()
function category(key: string) {
  return ({ pdf: 'PDF', word: 'Word', excel: 'Excel', powerpoint: 'PowerPoint', ofd: 'OFD',
    web: t.web, text: t.text, image: t.image } as Record<string,string>)[key] ?? t.other
}
function select(kind: 'types' | 'folders' | 'years', row: Bucket) {
  const value = { ...props.filters }
  if (kind === 'types') {
    const exts = row.children?.length ? row.children.map(b => b.key) : [row.key]
    value.types = exts.filter(Boolean).join(', ')
    value.noExtension = exts.includes('')
  } else if (kind === 'folders') {
    const split = row.key.indexOf('/')
    const rootId = Number(row.key.slice(0, split))
    const prefix = row.key.slice(split + 1)
    value.roots = [rootId]
    value.folders = prefix ? [{ rootId, prefix }] : []
  } else {
    const start = row.key + '-01-01'
    const end = row.key + '-12-31'
    if (!value.since || value.since < start) value.since = start
    if (!value.until || value.until > end) value.until = end
  }
  emit('apply', value)
}
</script>
<template>
  <div class="facets" role="complementary" :aria-label="t.facets">
    <template v-for="kind of (['types', 'folders', 'years'] as const)" :key="kind">
      <h3>{{ t[kind] }}</h3>
      <template v-for="row of data[kind]" :key="row.key">
        <details v-if="kind === 'types' && row.children?.length">
          <summary>{{ category(row.key) }} <small>{{ row.count }}</small></summary>
          <button v-if="row.children.length > 1 && !row.children.some(b => b.key === '*')" @click="select(kind,row)">
            {{ category(row.key) }} <small>{{ row.count }}</small>
          </button>
          <button v-for="child of row.children" :key="child.key" :disabled="child.key === '*'" @click="select(kind,child)">
            {{ child.key === '*' ? t.other : child.key.toUpperCase() || filterText.noExtension }} <small>{{ child.count }}</small>
          </button>
        </details>
        <button v-else :disabled="row.key === '*'" :title="row.label" @click="select(kind,row)">
          <span>{{ row.key === '*' ? t.other : row.label }}</span><small>{{ row.count }}</small>
        </button>
      </template>
    </template>
    <p v-if="data.approx">{{ t.extra.replace('{n}', String(data.approx)) }}</p>
    <button v-if="!temporary" class="dupes" @click="emit('duplicates')">{{ duplicatesText.title }}</button>
  </div>
</template>
<style scoped>
.facets { flex: 0 0 200px; overflow: auto; background: var(--paper); border-right: 1px solid var(--line); padding: 4px 10px 12px; font-size: 13px; }
h3, p { font-size: 12px; color: var(--muted); margin: 12px 6px 4px; }
summary, button { padding: 5px 6px; border-radius: 5px; cursor: pointer; }
button { width: 100%; display: flex; justify-content: space-between; text-align: start; }
span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
details button { padding-inline-start: 22px; }
small { float: right; margin-inline-start: 6px; color: var(--muted); font-variant-numeric: tabular-nums; }
summary:hover, button:enabled:hover { background: var(--active); }
.dupes { margin-top: 10px; color: var(--green); }
@media (max-width: 710px) {
  .facets { position: absolute; inset: 0 auto 0 0; width: 200px; z-index: 4; box-shadow: 6px 0 16px #061a2014; }
}
</style>
