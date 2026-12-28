<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
const stack: HTMLDialogElement[] = []
const closing = new Set<() => void>()
function finishClosing() {
  for (const finish of [...closing]) finish()
}
function removeLayer(box: HTMLDialogElement) {
  const index = stack.indexOf(box)
  if (index >= 0) stack.splice(index, 1)
  stack.at(-1)?.removeAttribute('data-covered')
  if (!stack.length) {
    window.removeEventListener('keydown', finishClosing, true)
    window.removeEventListener('pointerdown', finishClosing, true)
  }
}
</script>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref } from 'vue'
import { folderText, evidenceText } from './messages'
import { calm, duration } from './motion'
import Icon from './Icon.vue'

const props = defineProps<{ label: string, size?: 'confirm' | 'form' | 'content' | 'settings', page?: boolean }>()
const emit = defineEmits<{ cancel: [event: Event, fromButton: boolean], close: [] }>()
const box = ref<HTMLDialogElement>()
const visible = ref(false)
let trigger: HTMLElement | undefined
let finish: (() => void) | undefined

function restore() {
  const target = trigger
  trigger = undefined
  if (target?.isConnected && (props.page || document.activeElement === document.body)) target.focus({ preventScroll: true })
}

function showModal() {
  finishClosing()
  const el = box.value
  if (!el || el.open || visible.value) return
  trigger = document.activeElement instanceof HTMLElement ? document.activeElement : undefined
  if (props.page) {
    el.closest('.settings')?.removeAttribute('data-returning')
    visible.value = true
    void nextTick(() => {
      if (!visible.value) return
      el.querySelector<HTMLElement>('.scroll')?.scrollTo(0, 0)
      el.querySelector<HTMLElement>('.sheet-back')?.focus()
    })
    return
  }
  const parent = stack.at(-1)
  el.showModal()
  parent?.setAttribute('data-covered', '')
  stack.push(el)
  window.addEventListener('keydown', finishClosing, true)
  window.addEventListener('pointerdown', finishClosing, true)
}

function closed() {
  const el = box.value
  if (!el || el.open) return
  removeLayer(el)
  restore()
  emit('close')
}

function close() {
  const el = box.value
  if (!el) return
  if (props.page) {
    if (!visible.value) return
    visible.value = false
    const settings = el.closest('.settings')
    if (settings && !calm()) {
      settings.setAttribute('data-returning', '')
      setTimeout(() => settings.removeAttribute('data-returning'), duration('base'))
    }
    emit('close')
    void nextTick(restore)
    return
  }
  if (!el.open || finish) return
  if (calm() || el !== stack.at(-1)) {
    el.close()
    removeLayer(el)
    restore()
    return
  }
  el.dataset.closing = ''
  const timer = setTimeout(() => finish?.(), duration('fast') + 10)
  finish = () => {
    clearTimeout(timer)
    if (finish) closing.delete(finish)
    finish = undefined
    delete el.dataset.closing
    el.close()
    removeLayer(el)
    restore()
  }
  closing.add(finish)
}

// 二级页共用设置的原生对话框，先消费本页的 Escape，保留原生窗口。
function pageEscape(event: KeyboardEvent) {
  if (!props.page || event.isComposing || event.defaultPrevented || event.target instanceof HTMLSelectElement) return
  event.stopPropagation()
  cancel(event)
}
function cancel(event?: Event, fromButton = false) {
  event?.preventDefault()
  const child = box.value?.querySelector<HTMLElement>(':scope > .sheet-page[open]')
  if (child) {
    child.dispatchEvent(new Event('cancel', { cancelable: true }))
    return
  }
  const request = new Event('cancel', { cancelable: true })
  emit('cancel', request, fromButton)
  if (!request.defaultPrevented) close()
}
onBeforeUnmount(() => {
  finish?.()
  if (box.value && !props.page) removeLayer(box.value)
})
defineExpose({
  showModal, close,
  get open() { return props.page ? visible.value : !!box.value?.open && !finish },
  querySelector: <T extends Element = HTMLElement>(selector: string) => box.value?.querySelector<T>(selector),
  querySelectorAll: <T extends Element = HTMLElement>(selector: string) => box.value?.querySelectorAll<T>(selector) ?? [],
})
</script>

<template>
  <component :is="page ? 'div' : 'dialog'" ref="box" class="sheet" :class="{ 'sheet-page': page }"
    :data-size="size ?? 'form'" :aria-labelledby="label" :role="page ? 'group' : undefined"
    :open="page && visible ? true : undefined" @close="closed" @cancel="cancel" @keydown.esc="pageEscape">
    <div class="heading">
      <button v-if="page" type="button" class="sheet-back" :aria-label="evidenceText.back" @click="cancel()"><Icon name="left" /></button>
      <h2 :id="label" :tabindex="page ? -1 : undefined"><slot name="title" /></h2>
      <slot name="tools" />
      <button v-if="!page" type="button" class="sheet-close close" :aria-label="folderText.close" @click="cancel(undefined, true)"><Icon name="close" /></button>
    </div>
    <slot />
  </component>
</template>
