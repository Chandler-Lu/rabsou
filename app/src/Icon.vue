<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
const boxes = {
  close: '0 0 24 24',
  warning: '0 0 24 24',
  folder: '0 0 24 24',
  right: '0 0 24 24',
  refresh: '0 0 24 24',
  search: '0 0 24 24',
  spark: '0 0 20 20',
  filter: '0 0 24 24',
  sort: '0 0 16 16',
  file: '0 0 32 38',
  archive: '0 0 20 20',
  play: '0 0 20 20',
  pause: '0 0 20 20',
  settings: '0 0 24 24',
  columns: '0 0 24 20',
  down: '0 0 24 24',
  system: '0 0 24 24',
  light: '0 0 24 24',
  dark: '0 0 24 24',
  check: '0 0 24 24',
  rabbit: '0 0 128 128',
  chat: '0 0 24 24',
  ocr: '0 0 24 24',
  document: '0 0 24 24',
  plug: '0 0 24 24',
  pulse: '0 0 24 24',
  keyboard: '0 0 24 24',
  history: '0 0 24 24',
  copy: '0 0 20 20',
  retry: '0 0 20 20',
  bookmark: '0 0 24 24',
  open: '0 0 24 24',
  up: '0 0 20 20',
  left: '0 0 20 20',
  minus: '0 0 20 20',
  plus: '0 0 20 20',
}
defineProps<{ name: keyof typeof boxes, label?: string, facets?: boolean, preview?: boolean }>()
</script>

<template>
  <svg :viewBox="boxes[name]" aria-hidden="true">
    <template v-if="name === 'close'">
      <path d="m6 6 12 12M6 18 18 6"/>
    </template>
    <template v-else-if="name === 'warning'">
      <path d="M12 3 2 21h20L12 3ZM12 10v4m0 3v.2"/>
    </template>
    <template v-else-if="name === 'folder'">
      <path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>
    </template>
    <template v-else-if="name === 'right'">
      <path d="m9 6 6 6-6 6"/>
    </template>
    <template v-else-if="name === 'refresh'">
      <path d="M3 11a9 9 0 1 1 2 7M3 4v7h7"/>
    </template>
    <template v-else-if="name === 'search'">
      <circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/>
    </template>
    <template v-else-if="name === 'spark'">
      <path d="M8 3Q9 10 15 11Q9 12 8 18Q7 12 1 11Q7 10 8 3ZM15 2v5m-2.5-2.5h5"/>
    </template>
    <template v-else-if="name === 'filter'">
      <path d="M3 7h3m5 0h10M3 17h10m5 0h3"/><circle cx="8.5" cy="7" r="2.5"/><circle cx="15.5" cy="17" r="2.5"/>
    </template>
    <template v-else-if="name === 'sort'">
      <path d="M3 3h10M3 8h7M3 13h4"/>
    </template>
    <template v-else-if="name === 'file'">
      <path d="M5 1h14l10 10v23a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3Z"/><path d="M19 1v11h10"/><text x="15.5" y="28" text-anchor="middle">{{ label }}</text>
    </template>
    <template v-else-if="name === 'archive'">
      <path d="M2 3h16v4H2zM3.5 7v10h13V7M8 10h4"/>
    </template>
    <template v-else-if="name === 'play'">
      <path d="M6 4l9 6-9 6Z"/>
    </template>
    <template v-else-if="name === 'pause'">
      <path d="M7 4v12M13 4v12"/>
    </template>
    <template v-else-if="name === 'settings'">
      <circle cx="12" cy="12" r="3"/><path d="M10 3h4l.7 2.1 2 .9 2-.9 2 3.5-1.6 1.6v3.6l1.6 1.6-2 3.5-2-.9-2 .9L14 21h-4l-.7-2.1-2-.9-2 .9-2-3.5 1.6-1.6v-3.6L3.3 8.6l2-3.5 2 .9 2-.9Z"/>
    </template>
    <template v-else-if="name === 'columns'">
      <path v-if="facets" class="enabled" d="M2 3h6v14H2z"/>
      <path v-if="preview" class="enabled" d="M16 3h6v14h-6z"/>
      <rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 3v14M16 3v14"/>
    </template>
    <template v-else-if="name === 'down'">
      <path d="m6 9 6 6 6-6"/>
    </template>
    <template v-else-if="name === 'system'">
      <circle cx="12" cy="12" r="9" />
      <path d="M12 3a9 9 0 0 1 0 18Z" fill="currentColor" />
    </template>
    <template v-else-if="name === 'light'">
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.4 1.4m11.2 11.2L19 19M5 19l1.4-1.4M17.6 6.4 19 5" />
    </template>
    <template v-else-if="name === 'dark'">
      <path d="M20.8 14.4A9 9 0 0 1 9.6 3.2a9 9 0 1 0 11.2 11.2Z" />
    </template>
    <template v-else-if="name === 'check'">
      <path d="m5 12 4 4L19 6"/>
    </template>
    <template v-else-if="name === 'rabbit'">
      <path d="M44 50C14 16 38 5 52 45M60 44C60 5 89 9 68 48M75 89l20 19"/>
      <circle cx="56" cy="70" r="26"/><circle cx="66" cy="65" r="1"/>
    </template>
    <template v-else-if="name === 'chat'">
      <path d="M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-5 3v-3a2 2 0 0 1-1-2V6a2 2 0 0 1 2-2ZM8 9h8m-8 4h5"/>
    </template>
    <template v-else-if="name === 'ocr'">
      <path d="M3 8V4h4m10 0h4v4M3 16v4h4m10 0h4v-4M8 9V8h8v1m-4 0v7m-2 0h4"/>
    </template>
    <template v-else-if="name === 'document'">
      <path d="M5 3h14v18H5zM8 8h8m-8 4h8m-8 4h4" />
    </template>
    <template v-else-if="name === 'plug'">
      <path d="M9 3v5m6-5v5M5 8h14m-12 0v4a5 5 0 0 0 10 0V8m-5 9v4"/>
    </template>
    <template v-else-if="name === 'pulse'">
      <path d="M4 5h16v14H4zM2 12h5l2-4 4 8 2-4h7"/>
    </template>
    <template v-else-if="name === 'keyboard'">
      <rect x="2" y="5" width="20" height="14" rx="2"/><path d="M6 9h.1m3.9 0h.1m3.9 0h.1m3.9 0h.1M6 12h.1m3.9 0h.1m3.9 0h.1m3.9 0h.1M8 15h8"/>
    </template>
    <template v-else-if="name === 'history'">
      <path d="M3 4v6h6M3 10a9 9 0 1 1 2 8M11 8v5l3 2"/>
    </template>
    <template v-else-if="name === 'copy'">
      <rect x="7" y="7" width="10.5" height="11" rx="2"/><path d="M4 13H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1v1"/>
    </template>
    <template v-else-if="name === 'retry'">
      <path d="M3 3v5h5M3.5 7.5A7 7 0 1 1 3.4 12"/>
    </template>
    <template v-else-if="name === 'bookmark'">
      <path d="M5 3h14v18l-7-5-7 5ZM9 9h6m-3-3v6"/>
    </template>
    <template v-else-if="name === 'open'">
      <path d="M14 4h6v6M20 4 10 14M11 5H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-6"/>
    </template>
    <template v-else-if="name === 'up'">
      <path d="m5 12 5-5 5 5"/>
    </template>
    <template v-else-if="name === 'left'">
      <path d="m12 5-5 5 5 5"/>
    </template>
    <template v-else-if="name === 'minus'">
      <path d="M4 10h12"/>
    </template>
    <template v-else-if="name === 'plus'">
      <path d="M4 10h12M10 4v12"/>
    </template>
  </svg>
</template>

<style scoped>
.enabled { fill: currentColor; stroke: none; opacity: .35; }
</style>
