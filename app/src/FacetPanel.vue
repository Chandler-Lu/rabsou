<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import type { Bucket, Facets } from './backend'
import type { Filters } from './filters'
import { filterText, toolsText as t } from './messages'
const props = defineProps<{ data?: Facets, filters: Filters, progress?: string }>()
const emit = defineEmits<{ apply: [filters: Filters] }>()
function category(key: string) {
  return ({ pdf: 'PDF', word: 'Word', excel: 'Excel', powerpoint: 'PowerPoint', ofd: 'OFD',
    web: t.web, text: t.text, image: t.image } as Record<string,string>)[key] ?? t.other
}
function extension(key: string) {
  return key === '*' ? t.other : key.toUpperCase() || filterText.noExtension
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
    <div class="buckets">
      <p v-if="progress" class="tally">{{ progress }}</p>
      <template v-for="kind of (['types', 'folders', 'years'] as const)" :key="kind">
        <h3>{{ t[kind] }}</h3>
        <template v-for="row of data?.[kind]" :key="row.key">
          <details v-if="kind === 'types' && row.children?.length">
            <summary>
              <span :title="category(row.key)">{{ category(row.key) }}</span><small>{{ row.count.toLocaleString('en-US') }}</small>
            </summary>
            <button v-if="row.children.length > 1 && !row.children.some(b => b.key === '*')" @click="select(kind,row)">
              <span :title="category(row.key)">{{ category(row.key) }}</span><small>{{ row.count.toLocaleString('en-US') }}</small>
            </button>
            <button v-for="child of row.children" :key="child.key" :disabled="child.key === '*'" @click="select(kind,child)">
              <span :title="extension(child.key)">{{ extension(child.key) }}</span><small>{{ child.count.toLocaleString('en-US') }}</small>
            </button>
          </details>
          <button v-else :disabled="row.key === '*'" :title="row.label" @click="select(kind,row)">
            <span>{{ row.key === '*' ? t.other : row.label }}</span><small>{{ row.count.toLocaleString('en-US') }}</small>
          </button>
        </template>
      </template>
      <p v-if="data?.approx">{{ t.extra.replace('{n}', String(data.approx)) }}</p>
    </div>
    <label class="hide-similar" :title="filterText.similarHint">
      <input type="checkbox" :checked="filters.hideSimilar"
        @change="emit('apply', { ...filters, hideSimilar: !filters.hideSimilar })" />
      {{ filterText.hideSimilar }}
    </label>
  </div>
</template>
<style scoped>
.tally { margin: 5px 0; color: var(--green); font-size: var(--text-sm); overflow-wrap: anywhere; }
.facets {
  flex: 0 0 clamp(148px, 19vw, 200px); min-width: 0; display: flex; flex-direction: column;
  background: var(--paper); border-right: 1px solid var(--line); font-size: var(--text-base);
}
.hide-similar { display: flex; align-items: center; gap: 8px; padding: 11px 16px; border-top: 1px solid var(--line); }
.buckets { flex: 1; overflow: auto; padding: 4px 10px 12px; }
h3, p { font-size: var(--text-sm); color: var(--muted); margin: 12px 6px 4px; }
@media (max-width: 830px) {
  .buckets { padding-inline: 5px; }
  .hide-similar { padding-inline: 11px; }
}
summary, button {
  display: flex; align-items: center; gap: 4px; width: 100%; padding: 5px 6px;
  border-radius: var(--radius-sm); cursor: pointer; text-align: start;
}
summary::-webkit-details-marker { display: none; }
summary::before {
  content: ''; flex: none; border: 5px solid currentColor;
  clip-path: polygon(12% 5%, 92% 50%, 12% 95%);
}
details[open] summary::before { transform: rotate(90deg); }
span { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
details button { padding-inline-start: 20px; }
small { flex: none; white-space: nowrap; color: var(--muted); font-variant-numeric: tabular-nums; }
summary:hover, button:enabled:hover { background: var(--active); }
.hide-similar input { flex: none; }
.hide-similar:hover { background: var(--mist); }
.hide-similar:has(:checked) { background: var(--active); color: var(--green); font-weight: 600; }
</style>
