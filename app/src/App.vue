<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import icon from '../src-tauri/icons/icon.svg'
import { appName } from './messages'
</script>

<template>
  <main>
    <img :src="icon" alt="" width="72" height="72" />
    <h1>{{ appName }}</h1>
  </main>
</template>

<style>
:root {
  color-scheme: light dark;
  font-family: system-ui, sans-serif;
}

body {
  margin: 0;
}

main {
  display: grid;
  min-height: 100vh;
  place-content: center;
  justify-items: center;
  gap: 12px;
}

h1 {
  margin: 0;
  font-size: 24px;
}
</style>
