<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { colorModes, themeColors, themeIcon, type Appearance, type ThemeColor } from './appearance'
import { settingsText as t } from './messages'

defineProps<{ disabled: boolean }>()
const themeColor = defineModel<ThemeColor>('themeColor', { required: true })
const colorMode = defineModel<Appearance['colorMode']>('colorMode', { required: true })
</script>

<template>
  <div class="line appearance" role="group" aria-labelledby="appearance-label">
    <span id="appearance-label">{{ t.appearance }}</span>
    <div class="segmented">
      <label v-for="mode in colorModes" :key="mode">
        <input type="radio" name="color-mode" :value="mode" v-model="colorMode" :disabled="disabled" />
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <template v-if="mode === 'system'">
            <circle cx="12" cy="12" r="9" />
            <path d="M12 3a9 9 0 0 1 0 18Z" fill="currentColor" />
          </template>
          <template v-else-if="mode === 'light'">
            <circle cx="12" cy="12" r="4" />
            <path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.4 1.4m11.2 11.2L19 19M5 19l1.4-1.4M17.6 6.4 19 5" />
          </template>
          <path v-else d="M20.8 14.4A9 9 0 0 1 9.6 3.2a9 9 0 1 0 11.2 11.2Z" />
        </svg>
        {{ t.modes[mode] }}
      </label>
    </div>
  </div>
  <fieldset class="palette" :disabled="disabled">
    <legend>{{ t.themeColor }}</legend>
    <div class="swatches">
      <label v-for="color in themeColors" :key="color">
        <input type="radio" name="theme-color" :value="color" v-model="themeColor" />
        <span class="sample">
          <img :src="themeIcon(color)" width="34" height="34" alt="" />
          <svg v-if="themeColor === color" viewBox="0 0 16 16" aria-hidden="true">
            <path d="m4 8 2.6 2.6L12 5.4" />
          </svg>
        </span>
        {{ t.colors[color] }}
      </label>
    </div>
  </fieldset>
</template>

<style scoped>
.appearance .segmented { min-width: 62%; }
.appearance label { white-space: nowrap; }
.appearance svg { width: 16px; }
.palette legend { padding: 0; }
.swatches { margin: 8px -5px 0; display: grid; grid-template-columns: repeat(8, minmax(0, 1fr)); }
.swatches label { position: relative; display: grid; justify-items: center; gap: 6px; padding: 4px 0 2px; font-size: 12px; color: var(--muted); border-radius: 7px; }
.swatches input { position: absolute; width: 1px; height: 1px; opacity: 0; }
.sample { position: relative; border-radius: 9px; display: flex; }
.swatches label:has(:checked) { color: var(--green); font-weight: 600; }
.swatches label:has(:checked) .sample { outline: 2px solid var(--green); outline-offset: 1px; }
.sample svg {
  position: absolute; bottom: -4px; right: -5px; width: 16px; height: 16px;
  border: 1.5px solid var(--paper); border-radius: 50%; background: var(--accent); color: var(--contrast); stroke-width: 2.5;
}
.swatches label:has(:enabled):hover { background: var(--mist); color: var(--green); }
.swatches label:has(:disabled) { cursor: default; }
[data-keyboard] .swatches label:has(:focus-visible) { outline: 2px solid var(--focus); outline-offset: 1px; }
@media (max-width: 480px) {
  .swatches { grid-template-columns: repeat(4, minmax(0, 1fr)); row-gap: 6px; }
  .appearance { flex-wrap: wrap; }
  .appearance .segmented { flex: 1; }
}
</style>
