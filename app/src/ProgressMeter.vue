<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
defineOptions({ inheritAttrs: false })
defineProps<{ max: number, value: number }>()
</script>

<template>
  <div class="meter">
    <progress v-bind="$attrs" :max="max" :value="value" />
    <i :style="{ transform: 'scaleX(' + Math.min(1, value / (max || 1)) + ')' }" />
  </div>
</template>

<style scoped>
.meter { position: relative; width: 150px; height: 6px; overflow: hidden; background: var(--soft); border-radius: var(--radius-pill); }
progress, i { position: absolute; inset: 0; height: 100%; width: 100%; }
progress { opacity: 0; margin: 0; }
i { background: var(--green); transform-origin: left; }
@media (forced-colors: active) { progress { opacity: 1; } i { display: none; } }
</style>
