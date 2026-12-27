<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { nextTick, onUnmounted, ref } from 'vue'
import { backend, type Project } from './backend'
import { folderText as t, toolsText } from './messages'

const props = defineProps<{ active: Project, projects: Project[] }>()
const emit = defineEmits<{ temporary: [], manage: [], selected: [], failed: [message: string] }>()
const trigger = ref<HTMLButtonElement>()
const menu = ref<HTMLElement>()
const open = ref(false)
const busy = ref(false)

function outside(event: Event) {
  const target = event.target as Node
  if (!trigger.value?.contains(target) && !menu.value?.contains(target)) close()
}

function close(restore = false) {
  open.value = false
  document.removeEventListener('pointerdown', outside, true)
  document.removeEventListener('focusin', outside, true)
  if (restore) trigger.value?.focus()
}

onUnmounted(close)

async function show() {
  if (open.value || busy.value) return
  open.value = true
  document.addEventListener('pointerdown', outside, true)
  document.addEventListener('focusin', outside, true)
  await nextTick()
  menu.value?.querySelector<HTMLButtonElement>('[aria-checked=true]')?.focus()
}

function move(event: KeyboardEvent) {
  const items = Array.from(menu.value?.querySelectorAll('button') ?? [])
  const i = items.indexOf(event.target as HTMLButtonElement)
  const pos = { ArrowUp: i - 1, ArrowDown: i + 1, Home: 0, End: items.length - 1 }[event.key]
  if (pos === undefined) return
  event.preventDefault()
  items[(pos + items.length) % items.length]?.focus()
}

async function select(id: number) {
  close()
  if (id === props.active.id) return emit('selected')
  busy.value = true
  try {
    await backend.changeProject({ action: 'select', id })
    emit('selected')
  } catch (error) {
    emit('failed', typeof error === 'string' ? error : t.switchFailed)
  } finally { busy.value = false }
}
</script>

<template>
  <button ref="trigger" class="folder" :aria-label="t.manage + ' ' + active.name"
    :title="active.name" aria-haspopup="menu" :aria-expanded="open" :disabled="busy"
    @click="open ? close() : show()" @keydown.down.prevent="show" @keydown.up.prevent="show"
    @keydown.esc="close(true)">
    <svg viewBox="0 0 24 24"><path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>
    <span>{{ active.name }}</span><svg viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"/></svg>
  </button>
  <div v-if="open" ref="menu" class="project-menu" role="menu" :aria-label="t.manage"
    @keydown="move" @keydown.esc.stop.prevent="close(true)" @keydown.tab="close(true)">
    <div class="choices" role="group" :aria-label="t.projects">
      <button v-for="item in projects" :key="item.id" role="menuitemradio" tabindex="-1"
        :title="item.name" :aria-checked="item.id === active.id" @click="select(item.id)">
        <span>{{ item.name }}</span>
        <svg v-if="item.id === active.id" viewBox="0 0 24 24" aria-hidden="true"><path d="m5 12 4 4L19 6"/></svg>
      </button>
    </div>
    <button role="menuitem" tabindex="-1" @click="close(); emit('temporary')">{{ toolsText.temp }}</button>
    <button class="manage" role="menuitem" tabindex="-1" @click="close(true); emit('manage')">
      {{ t.manageProjects }}
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg>
    </button>
  </div>
</template>

<style scoped>
.folder[aria-expanded=true] { background: var(--active); }
.folder[aria-expanded=true] svg:last-child { transform: rotate(180deg); }
.project-menu {
  position: absolute; top: calc(100% + 7px); right: 0; z-index: 10;
  width: min(265px, 85vw); padding: 5px; border: 1px solid var(--line);
  border-radius: 10px; background: var(--paper); color: var(--ink);
  box-shadow: 0 8px 28px #061a2024, 0 2px 6px #061a200d;
}
.choices { max-height: min(36vh, 320px); overflow-y: auto; overscroll-behavior: contain; }
.project-menu button {
  display: flex; align-items: center; justify-content: space-between; width: 100%;
  padding: 8px 11px; border-radius: 6px; gap: 12px; text-align: left;
}
.project-menu button[aria-checked=true] { background: var(--active); color: var(--green); font-weight: 600; }
.project-menu button:hover { background: var(--soft); }
.project-menu button:focus-visible { outline-offset: -2px; }
.project-menu span { overflow: hidden; text-overflow: ellipsis; }
.project-menu svg { width: 16px; }
.manage { color: var(--green); margin-top: 5px; }
.choices::after { content: ""; display: block; height: 1px; margin: 5px 6px 0; background: var(--line); }
</style>
