<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
let peeked = false
</script>

<script setup lang="ts">
import { ref, watchPostEffect } from 'vue'
import { calm, windowShown } from './motion'

const props = defineProps<{ home?: boolean, loading?: boolean }>()
const waiting = ref(props.home && !peeked)
const peeking = ref(false)

watchPostEffect(cleanup => {
  if (!waiting.value || props.loading || !windowShown.value) return
  // 窗口显示通知和 WebView 恢复绘制的先后次序因平台而异。
  let frame = 0
  function schedule() {
    cancelAnimationFrame(frame)
    if (document.hidden) return
    frame = requestAnimationFrame(() => {
      if (document.hidden) return
      waiting.value = false
      peeking.value = !peeked && !calm()
      peeked = true
    })
  }
  document.addEventListener('visibilitychange', schedule)
  schedule()
  cleanup(() => {
    cancelAnimationFrame(frame)
    document.removeEventListener('visibilitychange', schedule)
  })
})
</script>

<template>
<svg class="folder-art" aria-hidden="true" viewBox="0 0 248 146" fill="none">
  <ellipse cx="124" cy="134" rx="98" ry="5" fill="var(--folder-shadow, #deebe7)"/>
  <g stroke="var(--folder-ink, #17564e)" stroke-width="2.7" stroke-linejoin="round" stroke-linecap="round">
    <path d="M43 122 32 51q-1-9 7-9h34l13 12h94q7 0 8 7l7 66H50q-6 0-7-5Z" fill="var(--folder-back, #7bb7a4)"/>
    <path d="m52 90 4-63 57 5 20 24-7 52Z" fill="white"/>
    <path d="m113 32-2 21 22 3" fill="var(--folder-fold, #daeee4)"/>
    <path d="m67 43 29 3m-30 7 22 2m-23 8 36 3" stroke="var(--folder-back, #91afa7)"/>
    <g :class="{ 'peek-wait': waiting, peeking }"
       @animationend="peeking = false" @animationcancel="peeking = false">
    <path d="M116 82c-2-19 5-31 20-37-22-34-10-45 0-35 7 7 11 19 15 30 6-24 17-37 26-33 8 4 2 24-9 39 12 5 21 18 17 37" fill="#fffdf6"/>
    <path d="m135 21 6 13m29-14-6 14" stroke="#ffb992" stroke-width="5"/>
    <path d="M135 61v3m31-3v3m-19 4 3 2 3-2" stroke-width="3.3"/>
    <path d="M130 69h5m31 0h5" stroke="#f8b88d" stroke-width="4"/>
    </g>
    <path d="M44 128q5 0 7-8l10-35q1-6 7-6h137q7 0 5 7l-11 38q-2 7-10 7H53q-7 0-9-3Z" fill="var(--folder-front, #ffce79)"/>
    <path d="M122 82c0-10 16-11 16-1 0 8-16 10-16 1Zm41 0c0-10 16-11 16-1 0 8-16 10-16 1Z" fill="#fffdf6"/>
    <circle cx="125" cy="102" r="9" fill="#fff8e1"/>
    <path d="m132 109 8 8m63-74 7-7m-5 19 10 1M18 87l-6-2m11-8-4-6"/>
  </g>
</svg>
</template>

<style scoped>
.folder-art { width: auto; stroke: none; }
:root:not([data-theme-color="default"]) .folder-art {
  --folder-ink: color-mix(in srgb, var(--tint) 52%, #131827);
  --folder-back: color-mix(in srgb, var(--tint) 80%, white);
  --folder-front: color-mix(in srgb, var(--tint) 52%, white);
  --folder-fold: color-mix(in srgb, var(--tint) 17%, white);
  --folder-shadow: var(--soft);
}
</style>
