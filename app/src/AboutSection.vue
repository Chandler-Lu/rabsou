<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { updates } from './updates'
import { version } from '../package.json'
import companions from './settings-companions.png'
import { backend, type ReleaseCheck } from './backend'
import { aboutText as t, displayName } from './messages'

const props = defineProps<{ disabled: boolean, saving?: boolean }>()
const automatic = defineModel<boolean>('automatic', { default: false })
const author = 'https://www.yeslu.cn/'
const project = 'https://github.com/Chandler-Lu/rabsou'
const releases = project + '/releases'
const latest = releases + '/latest'
const { checking, available } = updates
const manual = ref<ReleaseCheck | { status: 'failed' }>()
const result = computed(() => manual.value ?? (available.value
  ? { status: 'available' as const, tag: available.value } : undefined))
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
  manual.value = undefined
  try { manual.value = await updates.check() }
  catch { manual.value = { status: 'failed' } }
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
      <label class="line switch auto-update">{{ t.automatic }}
        <input v-model="automatic" type="checkbox" :disabled="disabled || saving" aria-describedby="update-hint" />
      </label>
      <p id="update-hint">{{ t.automaticHint }}</p>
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
.auto-update { color: var(--ink); margin-top: 4px; }
#update-hint { margin-bottom: 4px; }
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
