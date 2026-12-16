<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { backend, type Log, type Outbound, type Privacy, type Status } from './backend'
import { folderText as f, privacyText as t } from './messages'

const props = defineProps<{ status?: Status | null }>()
const emit = defineEmits<{ warning: [message: string] }>()
const sheet = ref<HTMLDialogElement>()
const consent = ref<HTMLDialogElement>()
const rules = ref<Privacy>()
const trusted = ref('')
const label = ref(t.unknown)
const message = ref('')
const empty = () => ({ key: '', secret: '', remove: false })
const keys = ref({ image: empty(), pdf: empty() })
const custom = computed(() => ['http', 'vision'].includes(rules.value?.policy.image ?? ''))
const whole = computed(() => ['mineru', 'uniparser'].includes(rules.value?.policy.pdf ?? ''))
const enabled = computed(() => rules.value && (whole.value || rules.value.policy.image === 'baidu'
  || (custom.value && !!rules.value.policy.endpoint.trim())))
const history = ref<Log[] | null>(null)
const busy = ref(false)
const more = ref(false)
const queue = ref<Outbound[]>([])
const first = computed(() => queue.value[0])
const folders = computed(() => (props.status?.roots ?? []).flatMap(folder => {
  const rule = rules.value?.roots.find(r => r.id === folder.id)
  return rule ? [{ folder, rule }] : []
}))
let version = 0
function summary(data: Privacy) {
  label.value = data.policy.image === 'local' && data.policy.pdf === 'local' ? t.local : data.bypass ? t.bypass : t.summary[data.policy.global]
}

watch(() => !!props.status, async ready => {
  if (!ready) return
  const pending = ++version
  try {
    const data = await backend.privacy()
    if (version === pending) summary(data)
  } catch { label.value = t.unknown }
}, { immediate: true })

onMounted(() => {
  if (!window.__TAURI__) return
  void backend.approvals(async event => {
    queue.value = queue.value.filter(r => r.requestId !== event.requestId)
    if (!event.closed) queue.value.push(event)
    await nextTick()
    if (!first.value) consent.value?.close()
    else if (!consent.value?.open) consent.value?.showModal()
  }).catch(() => emit('warning', t.error))
})

async function answer(allow: boolean) {
  const request = first.value
  if (!request) return
  queue.value.shift()
  if (!first.value) consent.value?.close()
  else void nextTick(() => consent.value?.querySelector('button')?.focus())
  try { await backend.confirm(request.requestId, allow) }
  catch { emit('warning', t.failed) }
}

async function show() {
  if (busy.value) return
  version++
  busy.value = true
  try {
    const data = await backend.privacy()
    summary(data)
    rules.value = data
    trusted.value = data.policy.trusted.join('\n')
    message.value = ''
    history.value = null
    await nextTick()
    sheet.value?.showModal()
  } catch { emit('warning', t.error) }
  finally { busy.value = false }
}

function changed(service: 'image' | 'pdf') {
  const policy = rules.value!.policy
  keys.value[service] = empty()
  if (service === 'image') {
    if (policy.image === 'local' && policy.pdf === 'pages') policy.pdf = 'local'
    if (!custom.value) policy.endpoint = ''
    if (policy.image !== 'vision') policy.model = ''
  }
  policy.global = enabled.value ? 'manual' : 'off'
}

async function credentials(draft: Privacy) {
  for (const kind of ['image', 'pdf'] as const) {
    if (kind === 'pdf' ? !whole.value : draft.policy.image === 'local') continue
    const { key, secret, remove } = keys.value[kind]
    if (!remove && !key && !secret) continue
    if (!remove && (!key.trim() || (kind === 'image' && draft.policy.image === 'baidu' && !secret.trim()))) throw t.incomplete
    await backend.credential(draft.policy, kind === 'pdf', remove ? null : { key: key.trim(), secret: secret.trim() })
    keys.value[kind] = empty()
  }
}

async function save() {
  if (!rules.value || busy.value) return
  busy.value = true
  const draft = rules.value
  draft.policy.trusted = trusted.value.split('\n').map(line => line.trim()).filter(Boolean)
  try {
    await credentials(draft)
    summary(await backend.savePrivacy({ ...draft, roots: folders.value.map(row => row.rule) }))
    sheet.value?.close()
  } catch (e) { message.value = typeof e === 'string' ? e : t.failed }
  finally { busy.value = false }
}

async function logs() {
  busy.value = true
  message.value = ''
  try {
    const page = await backend.history(history.value?.at(-1)?.id)
    history.value = [...(history.value ?? []), ...page]
    more.value = page.length === 50
  } catch { message.value = t.failed }
  finally { busy.value = false }
}

defineExpose({ show })
</script>

<template>
  <button class="local" :class="{ automatic: label === t.summary.auto }" :title="t.title" @click="show"><i></i>{{ label }}</button>
  <Teleport to="body">
    <dialog class="privacy" ref="sheet" @close="keys = { image: empty(), pdf: empty() }" aria-labelledby="privacy-heading">
      <div class="line heading">
        <h2 id="privacy-heading">{{ history ? t.logs : t.title }}</h2>
        <button v-if="history" @click="history = null; message = ''">{{ t.settings }}</button>
        <button v-else :disabled="busy" @click="logs">{{ t.logs }} ›</button>
      </div>
      <div v-if="history" class="scroll">
        <p v-if="!history.length">{{ t.noRecords }}</p>
        <article v-for="log in history" :key="log.id">
          <div class="line"><strong>{{ t.purpose[log.purpose] }} · {{ t.modes[log.mode] }}</strong>
            <time>{{ new Date(log.at).toLocaleString() }}</time></div>
          <div class="line"><bdi>{{ log.endpoint }}</bdi><span :class="{ caution: !log.ok }">{{ log.ok ? t.success : t.failure }}</span></div>
          <p v-for="(file, i) in log.files" :key="i">{{ file.path }} · {{ t.counts(file.pages, file.chars) }}</p>
        </article>
        <button v-if="more" :disabled="busy" @click="logs">{{ t.more }}</button>
      </div>
      <div v-else-if="rules" class="scroll">
        <fieldset :disabled="busy" class="providers">
          <label class="line">{{ t.image }}
            <select id="image-service" v-model="rules.policy.image" @change="changed('image')">
              <option v-for="(text, code) in t.images" :key="code" :value="code">{{ text }}</option>
            </select>
          </label>
          <p v-if="rules.policy.image === 'baidu'">{{ t.baidu }}</p>
          <template v-if="custom">
            <input id="ocr-address" type="url" v-model="rules.policy.endpoint" :aria-label="t.endpoint"
              :placeholder="rules.policy.image === 'vision' ? t.vision : t.placeholder" spellcheck="false" autocomplete="off" @input="changed('image')" />
            <p v-if="/^http:/i.test(rules.policy.endpoint.trim())" class="caution">{{ t.insecure }}</p>
            <input v-if="rules.policy.image === 'vision'" type="text" v-model="rules.policy.model" :placeholder="t.model"
              :aria-label="t.model" autocomplete="off" @input="rules.policy.global = 'manual'" />
          </template>
          <div v-if="rules.policy.image !== 'local'" class="keys">
            <input type="password" autocomplete="new-password" v-model="keys.image.key" :disabled="keys.image.remove"
              :aria-label="t.api" :placeholder="custom ? t.optional : t.api" />
            <input v-if="rules.policy.image === 'baidu'" type="password" autocomplete="new-password"
              v-model="keys.image.secret" :disabled="keys.image.remove" :aria-label="t.secret" :placeholder="t.secret" />
            <label><input type="checkbox" v-model="keys.image.remove" />{{ t.remove }}</label>
          </div>
          <label class="line pdf-select">{{ t.pdf }}
            <select id="pdf-service" v-model="rules.policy.pdf" @change="changed('pdf')">
              <option v-for="(text, code) in t.pdfs" :key="code" :value="code"
                :disabled="code === 'pages' && rules.policy.image === 'local'">{{ text }}</option>
            </select>
          </label>
          <p v-if="rules.policy.pdf === 'pages'">{{ t.page }}</p>
          <template v-if="whole">
            <p class="caution">{{ t.entire }}{{ rules.policy.pdf === 'mineru' ? t.mineru : t.uni }}</p>
            <div class="keys">
              <input type="password" autocomplete="new-password" v-model="keys.pdf.key" :disabled="keys.pdf.remove"
                :aria-label="t.pdf" :placeholder="rules.policy.pdf === 'mineru' ? t.token : t.api" />
              <label><input type="checkbox" v-model="keys.pdf.remove" />{{ t.remove }}</label>
            </div>
          </template>
          <p v-if="whole || rules.policy.image !== 'local'">{{ t.keep }}</p>
        </fieldset>
        <div class="modes" role="group" :aria-label="t.global">
          <label v-for="(text, mode) in t.modes" :key="mode">
            <input type="radio" v-model="rules.policy.global" :value="mode" name="privacy" :disabled="!enabled || busy" />{{ text }}
          </label>
        </div>
        <p>{{ enabled ? t.info[rules.policy.global] + t.apply : t.empty }}</p>
        <section v-if="folders.length">
          <strong>{{ t.folders }}</strong>
          <p>{{ t.strict }}</p>
          <label v-for="{ folder, rule } in folders" :key="folder.id" class="line rule">
            <span :title="folder.path">{{ folder.label }}</span>
            <select v-model="rule.mode">
              <option :value="null">{{ t.inherit }}</option>
              <option v-for="(text, mode) in t.modes" :key="mode" :value="mode">{{ text }}</option>
            </select>
          </label>
        </section>
        <details :open="!!rules.policy.trusted.length">
          <summary>{{ t.trusted }} · {{ rules.policy.trusted.length }}</summary>
          <p class="caution">{{ t.trustHint }}</p>
          <textarea :aria-label="t.trusted" v-model="trusted" rows="2" spellcheck="false" />
        </details>
      </div>
      <p v-if="message" role="alert" class="caution">{{ message }}</p>
      <div class="actions">
        <button @click="sheet?.close()">{{ history ? t.close : f.cancel }}</button>
        <button v-if="!history" class="primary" :disabled="busy" @click="save">{{ f.save }}</button>
      </div>
    </dialog>
    <dialog ref="consent" class="consent" aria-labelledby="consent-heading" @cancel.prevent="answer(false)">
      <template v-if="first" :key="first.requestId">
        <h2 id="consent-heading">{{ t.confirm }} · {{ t.purpose[first.purpose] }}</h2>
        <bdi class="target">{{ first.endpoint }}</bdi>
        <p v-if="first.purpose === 'pdf'" class="caution">{{ t.entire }}{{ first.endpoint.startsWith('https://mineru.net/') ? t.mineru : t.uni }}</p>
        <p v-if="first.purpose === 'embedding'" class="caution">{{ t.embedding }}</p>
        <div class="scroll">
          <article v-for="(file, i) in first.files" :key="i">
            <div class="line"><bdi>{{ file.name }}</bdi><span v-if="file.pages.length">{{ first.purpose === 'pdf' ? t.whole(file.pages[0]) : t.pages(file.pages) }}</span></div>
            <p v-if="file.text">{{ file.text }}</p>
          </article>
        </div>
        <p>{{ t.once }}</p>
        <div class="actions">
          <button autofocus @click="answer(false)">{{ t.deny }}</button>
          <button class="primary" @click="answer(true)">{{ t.allow }}</button>
        </div>
      </template>
    </dialog>
  </Teleport>
</template>

<style scoped>
.local.automatic, .caution { color: var(--warning); }
.local.automatic i { background: currentColor; }
dialog { color: var(--ink); width: min(480px, 92vw); max-height: 92vh; }
dialog[open] { display: flex; flex-direction: column; }
.scroll { min-height: 0; overflow-y: auto; padding: 2px 4px; margin: 0 -4px; }
.heading { margin-bottom: 15px; }
.heading button, .scroll button { color: var(--green); }
.line, .actions, .modes { display: flex; align-items: center; gap: 14px; }
.line { justify-content: space-between; }
p, time { color: var(--muted); font-size: 12px; }
input:is([type=url],[type=password],[type=text]), textarea, select { padding: 7px 9px; border: 1px solid var(--edge); border-radius: 7px; background: var(--paper); }
input:is([type=url],[type=password],[type=text]), textarea { display: block; width: 100%; margin-top: 7px; }
input:is([type=url],[type=password],[type=text]):focus-visible, textarea:focus-visible, .scroll:focus-visible { outline: 2px solid var(--green); }
.providers { border: 0; padding: 0; min-width: 0; }
.providers p { margin-top: 6px; line-height: 1.55; }
.providers select { max-width: 70%; text-overflow: ellipsis; }
.pdf-select { margin-top: 14px; }
.keys { display: flex; flex-wrap: wrap; gap: 7px; padding-top: 7px; }
.keys input[type=password] { min-width: 0; flex: 1 1 120px; margin: 0; }
.keys label { display: flex; gap: 6px; align-items: center; font-size: 12px; color: var(--muted); }
.keys label:has(:checked) { color: var(--warning); }
.modes { margin-top: 14px; padding: 3px; border-radius: 9px; gap: 3px; background: var(--mist); }
.modes label { position: relative; padding: 6px; border-radius: 7px; flex: 1; text-align: center; }
.modes label:has(:checked) { box-shadow: 0 1px 4px #102f3224; background: var(--paper); font-weight: 600; color: var(--green); }
.modes label:has(:disabled) { cursor: default; color: var(--muted); }
.modes label:has(:focus-visible) { outline: 2px solid var(--green); }
.modes input { position: absolute; opacity: 0; }
section, details { margin-top: 15px; border-top: 1px solid var(--line); padding-top: 14px; }
summary { cursor: pointer; }
.rule { margin-top: 9px; }
.rule span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
select { padding: 4px 8px; }
article { padding: 10px 0; border-bottom: 1px solid var(--line); overflow-wrap: anywhere; }
article p { white-space: pre-wrap; }
article span { flex-shrink: 0; }
.target { display: block; background: var(--mist); padding: 10px; border-radius: 7px; overflow-wrap: anywhere; margin-block: 10px; }
.actions { justify-content: flex-end; gap: 20px; margin-top: 17px; }
@media (max-height: 500px) { dialog { padding-block: 14px; } }
</style>
