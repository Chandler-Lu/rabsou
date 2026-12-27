<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { version } from '../package.json'
import companions from './settings-companions.png'
import { backend, type ReleaseCheck } from './backend'
import { aboutText as t, displayName, guideText, keyboardText } from './messages'

const emit = defineEmits<{ guide: [], shortcuts: [] }>()
const props = defineProps<{ disabled: boolean }>()
const author = 'https://www.yeslu.cn/'
const project = 'https://github.com/Chandler-Lu/rabsou'
const releases = project + '/releases'
const latest = releases + '/latest'
const checking = ref(false)
const result = ref<ReleaseCheck | { status: 'failed' }>()
const openFailed = ref(false)
const notice = ref<HTMLElement>()
const hasUpdate = computed(() => !props.disabled && result.value?.status === 'available')

async function openPage(url: string) {
  openFailed.value = false
  try { await backend.openProjectPage(url) }
  catch {
    openFailed.value = true
    await nextTick()
    notice.value?.scrollIntoView({ block: 'nearest' })
  }
}

async function check() {
  if (checking.value || props.disabled) return
  openFailed.value = false
  checking.value = true
  result.value = undefined
  try { result.value = await backend.checkUpdate() }
  catch { result.value = { status: 'failed' } }
  finally { checking.value = false }
  await nextTick()
  notice.value?.scrollIntoView({ block: 'nearest' })
}
</script>

<template>
  <section class="about divider" aria-labelledby="about-heading">
    <h3 id="about-heading">{{ t.title }}</h3>
    <img :src="companions" width="150" height="100" :alt="t.illustration" />
    <div class="details">
      <div class="line">
        <div class="version">
          <strong>{{ displayName }}</strong>
          <small :class="{ available: hasUpdate }">v{{ version }}</small>
          <a v-if="hasUpdate" :href="latest" @click.prevent="openPage(latest)">{{ t.releases }}</a>
        </div>
        <button type="button" class="link check-update" :disabled="checking || disabled" @click="check">
          {{ checking ? t.checking : t.check }}
        </button>
      </div>
      <button type="button" class="link show-shortcuts" @click="emit('shortcuts')">{{ keyboardText.title }}</button>
      <button type="button" class="link restart-guide" @click="emit('guide')">{{ guideText.restart }}</button>
      <div>{{ t.author }} <a :href="author" @click.prevent="openPage(author)">Chandler-Lu</a></div>
      <div>{{ t.project }} <a :href="project" @click.prevent="openPage(project)">{{ t.source }}</a></div>
    </div>
    <div v-if="disabled || result || openFailed" ref="notice" class="notice">
      <p v-if="disabled">{{ t.disabled }}</p>
      <p v-else-if="result" role="status">
        <template v-if="result.status === 'available'">
          {{ t.available(result.tag) }}
        </template>
        <template v-else>
          {{ t[result.status] }}
          <a :href="releases" @click.prevent="openPage(releases)">{{ t.releases }}</a>
        </template>
      </p>
      <p v-if="openFailed" role="alert">{{ t.openFailed }}</p>
    </div>
  </section>
</template>

<style scoped>
.about { display: grid; grid-template-columns: 34% 1fr; gap: 10px 18px; align-items: center; }
.about h3 { grid-column: 1 / -1; margin: 0; font-size: 14px; }
.about img { width: 100%; height: auto; }
.details { display: grid; gap: 5px; font-size: 13px; color: var(--muted); }
.details .line { flex-wrap: wrap; gap: 6px; }
.version { display: flex; flex-wrap: wrap; align-items: baseline; gap: 5px; }
.version small.available { color: var(--warning); font-weight: 600; }
.details strong { color: var(--ink); font-size: 17px; }
.details small { font-size: 13px; font-weight: 400; }
.check-update { padding-inline: 12px; background: var(--mist); }
.about a { margin-left: 4px; color: var(--green); text-decoration: underline; text-underline-offset: 3px; }
.about a:hover { text-decoration-thickness: 2px; }
.about a:focus-visible { outline: 2px solid var(--focus); outline-offset: 3px; }
.notice { grid-column: 1 / -1; text-align: center; scroll-margin-bottom: var(--space); }
@media (max-width: 440px) {
  .about { grid-template-columns: 1fr; }
  .about img { width: 144px; justify-self: center; }
}
</style>
