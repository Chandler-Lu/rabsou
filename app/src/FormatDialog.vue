<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { computed, ref } from 'vue'
import { backend, type Formats } from './backend'
import { formatsText as t, folderText as f } from './messages'
import { feedback } from './locales/feedback'

const dialog = ref<InstanceType<typeof Sheet>>()
const data = ref<Formats>()
const draft = ref(new Map<string,string>())
const previous = new Map<string,string>()
const busy = ref(false)
const error = ref('')
const ext = ref('')
const target = ref('txt')
const tabs = ['custom', 'unknown', 'builtins'] as const
const tab = ref<typeof tabs[number]>('custom')
const categories = computed(() => {
  const builtins = data.value?.builtins ?? {}
  const labels: Record<string,string> = {
    plain: t.plain, office: 'Office', legacy: t.legacy, pdf: 'PDF', image: t.image,
    archive: t.archive, iwork: 'iWork', odf: 'OpenDocument', ofd: 'OFD',
    epub: t.books, mobi: t.books, chm: t.books, ipynb: t.notes, xmind: t.notes,
    html: t.web, eml: t.web, rtf: t.web,
  }
  const groups = new Map<string,string[]>()
  for (const [key, values] of Object.entries(builtins)) {
    const name = labels[key] ?? key
    groups.set(name, [...(groups.get(name) ?? []), ...values])
  }
  return groups
})
const extensions = computed(() => Object.values(data.value?.builtins ?? {}).flat().sort())
const unknown = computed(() => data.value?.unknown.filter(item => !draft.value.has(item.ext)) ?? [])

async function show() {
  if (busy.value) return
  tab.value = 'custom'
  error.value = ext.value = ''
  target.value = 'txt'
  previous.clear()
  data.value = undefined
  draft.value.clear()
  busy.value = true
  dialog.value?.showModal()
  try {
    data.value = await backend.formatsGet()
    draft.value = new Map(Object.entries(data.value.rules))
  } catch (e) { error.value = feedback(String(e)) }
  finally { busy.value = false }
}

function add(name: string, as: string) {
  const key = name.trim().replace(/^\./, '').toLowerCase()
  if (!/^[a-z0-9_-]{1,16}$/.test(key)) { error.value = t.invalid; return false }
  if (draft.value.size >= 200 && !draft.value.has(key)) { error.value = t.full; return false }
  draft.value.set(key, as)
  error.value = ''
  return true
}
function insert() {
  if (add(ext.value, target.value)) ext.value = ''
}
function ignored(group: string[]) {
  return group.every(name => draft.value.get(name) === 'ignore')
}
function toggle(group: string[]) {
  error.value = ''
  if (ignored(group)) {
    for (const name of group) {
      const saved = previous.get(name)
      if (saved) draft.value.set(name, saved)
      else draft.value.delete(name)
      previous.delete(name)
    }
  } else {
    if (new Set([...draft.value.keys(), ...group]).size > 200) { error.value = t.full; return }
    for (const name of group) {
      const old = draft.value.get(name)
      if (old && old !== 'ignore') previous.set(name, old)
      draft.value.set(name, 'ignore')
    }
  }
}
async function save() {
  if (!data.value || busy.value) return
  if (ext.value.trim() && !add(ext.value, target.value)) { tab.value = 'custom'; return }
  busy.value = true
  try {
    await backend.formatsSet(Object.fromEntries(draft.value))
    dialog.value?.close()
  } catch (e) { error.value = feedback(String(e)) }
  finally { busy.value = false }
}
defineExpose({ show })
</script>
<template>
  <Sheet page size="content" class="sheet formats" ref="dialog" label="formats-title">
    <template #title>{{ t.title }}</template>
    <template #tools>
      <small>{{ draft.size }} / 200</small>
    </template>
    <div class="scroll">
      <p>{{ t.hint }}</p>
      <div class="segmented">
        <label v-for="key of tabs" :key="key">
          <input type="radio" name="format-tab" v-model="tab" :value="key" @change="error = ''" />
          {{ t[key] }}<span v-if="key === 'unknown' && unknown.length">{{ unknown.length }}</span>
        </label>
      </div>
      <fieldset v-if="data" :disabled="busy" class="stack">
        <template v-if="tab === 'custom'">
          <form class="rule" @submit.prevent="insert">
            <input v-model="ext" :aria-label="t.ext" :placeholder="t.ext" autocomplete="off" autocapitalize="none" />
            <span aria-hidden="true">→</span>
            <select v-model="target" :aria-label="t.as">
              <option value="ignore">{{ t.ignore }}</option>
              <option v-for="name in extensions" :key="name" :value="name">.{{ name }}</option>
            </select>
            <button class="link" :disabled="!ext.trim()">{{ t.add }}</button>
          </form>
          <p v-if="!draft.size">{{ t.emptyRules }}</p>
          <div class="rule" v-for="[name, value] in draft" :key="name">
            <bdi>.{{ name }}</bdi><span aria-hidden="true">→</span>
            <bdi>{{ value === 'ignore' ? t.ignore : '.' + value }}</bdi>
            <button class="link" :aria-label="t.remove + ' .' + name" @click="draft.delete(name); previous.delete(name); error = ''">{{ t.remove }}</button>
          </div>
        </template>
        <template v-if="tab === 'unknown'">
          <p v-if="!unknown.length">{{ t.empty }}</p>
          <div v-for="item in unknown" :key="item.ext" class="line unknown-row">
            <bdi>.{{ item.ext }}</bdi><small>× {{ item.count }}</small>
            <button class="link" @click="add(item.ext, 'txt')">{{ t.text }}</button>
          </div>
        </template>
        <template v-if="tab === 'builtins'">
          <div class="line builtin" v-for="[name, group] in categories" :key="name">
            <div><strong>{{ name }}</strong><p>{{ group.join(' · ') }}</p></div>
            <button class="link" :aria-pressed="ignored(group)" @click="toggle(group)">{{ ignored(group) ? t.restore : t.ignore }}</button>
          </div>
        </template>
      </fieldset>
    </div>
    <p role="alert" v-if="error">{{ error }}</p>
    <div class="actions">
      <button @click="dialog?.close()">{{ f.cancel }}</button>
      <button class="primary" :disabled="busy || !data" @click="save">{{ f.save }}</button>
    </div>
  </Sheet>
</template>
<style scoped>

.segmented label { text-align: center; cursor: pointer; overflow-wrap: anywhere; }
.rule { display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr) auto; gap: 10px; align-items: center; }
.rule bdi { overflow-wrap: anywhere; }
.link { flex: none; padding-inline: 8px; }
.unknown-row small { margin-right: auto; }
.builtin + .builtin { border-top: 1px solid var(--line); padding-top: var(--row-gap); }
.builtin strong { font-weight: 550; }
.builtin p { margin-top: 3px; }
</style>
