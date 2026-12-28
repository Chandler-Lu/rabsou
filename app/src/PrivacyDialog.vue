<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { sourceLabel } from './preview'
import { feedback } from './locales/feedback'
import { detectProtocol, protocolEndpoint, type Protocol } from './protocol'
import { useKeyStatus } from './keyStatus'
import { useModelSelection } from './modelSelection'
import ModelName from './ModelName.vue'
import VectorSettings from './VectorSettings.vue'
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { auditLabel } from './audit'
import { backend, type ApiKind, type ImageSlot, type ImageSpec, type KeySlot, type Log, type Outbound, type Privacy, type Status, type VectorProgress } from './backend'
import { locale, folderText as f, modelText, answerText, privacyText as t } from './messages'

const props = defineProps<{ status?: Status | null, progress: Record<number, VectorProgress> }>()
const emit = defineEmits<{ warning: [message: string], editing: [] }>()
const sheet = ref<InstanceType<typeof Sheet>>()
const consent = ref<InstanceType<typeof Sheet>>()
const rules = ref<Privacy>()
const chatProtocol = ref<Protocol>('chat')
const visionProtocol = ref<Record<ImageSlot, Protocol>>({ image: 'chat', embedded: 'chat' })
const editVisionAddress = ref({ image: false, embedded: false })
function profile(p: Privacy['policy'], slot: ImageSlot) {
  return slot === 'image' ? p : p.embedded
}
const imageSlots = ['image', 'embedded'] as const
const remoteImages = computed(() => Object.entries(t.images).filter(([code]) => code !== 'local'))
const imageRows = computed(() => imageSlots.map(slot => ({
  slot, spec: profile(rules.value!.policy, slot), kind: slot === 'image' ? 'vision' : 'embedded',
} as const)))
const opened = ref(false)
const trusted = ref('')
const savedRules = ref('')
function signature(data: Privacy) {
  const { global, embedding, trusted } = data.policy
  return JSON.stringify([global, embedding.endpoint, embedding.model, trusted, data.roots.map(r => [r.identity, r.mode])])
}
const unsaved = computed(() => !rules.value || signature(rules.value) !== savedRules.value
  || trusted.value !== rules.value.policy.trusted.join('\n') || !!keys.value.embedding.key || keys.value.embedding.remove)
const mode = ref<keyof typeof t.summary | 'unknown' | 'local' | 'bypass'>('unknown')
const label = computed(() => {
  const key = mode.value
  return key === 'unknown' || key === 'local' || key === 'bypass' ? t[key] : t.summary[key]
})
const message = ref('')
const empty = () => ({ key: '', secret: '', remove: false })
const emptyKeys = () => ({ image: empty(), embedded: empty(), pdf: empty(), chat: empty(), embedding: empty() })
const keys = ref(emptyKeys())
const tab = ref<keyof typeof t.tabs>('ocr')
const { catalog, error: modelError, options, edits, selection, selected, embedding, embeddingChanged, choose, saveModels }
  = useModelSelection(opened, tab)
const localEmbedding = computed(() => embedding.value === undefined ? !!rules.value?.localEmbedding : !!embedding.value)
const savedEmbedding = ref<Privacy['policy']['embedding']>()
const tested = ref<ApiKind>()
const probing = ref(false)
const result = ref('')
const hasApi = (p: Privacy['policy']) => !!(p.chat.endpoint.trim() || p.embedding.endpoint.trim())
watch(tab, () => { result.value = ''; message.value = '' })
const custom = (spec: ImageSpec) => spec.image === 'http' || spec.image === 'vision'
const paired = (image?: ImageSpec['image']) => image === 'baidu' || image === 'tencent'
const preset = (image?: ImageSpec['image']): image is 'baidu' | 'tencent' | 'deepseek' | 'ocrspace' =>
  paired(image) || image === 'deepseek' || image === 'ocrspace'
const whole = computed(() => {
  const pdf = rules.value?.policy.pdf
  return pdf && pdf !== 'local' && pdf !== 'pages' ? pdf : null
})
const pdfNotes = computed(() => ({ deepseek: t.deepseekPdf, ocrspace: t.ocrspacePdf, mineru: t.mineru, uniparser: t.uni }))
function pdfNotice(endpoint: string) {
  if (/^https:\/\/[^/]+\.ocr\.space\//i.test(endpoint)) return pdfNotes.value.ocrspace
  if (endpoint.startsWith('https://api.deepseek.com/')) return pdfNotes.value.deepseek
  if (endpoint.startsWith('https://mineru.net/')) return pdfNotes.value.mineru
  if (endpoint.startsWith('https://uniparser.dp.tech/')) return pdfNotes.value.uniparser
  return ''
}
function imageAddress(spec: ImageSpec, slot: ImageSlot) {
  // 旧版允许自定义视觉请求路径，未编辑时保留原地址。
  return spec.image === 'vision' && editVisionAddress.value[slot]
    ? protocolEndpoint(spec.endpoint, visionProtocol.value[slot]) : spec.endpoint
}
const history = ref<Log[] | null>(null)
const draftPolicy = computed(() => {
  const p = rules.value!.policy
  return {
    ...p,
    // 使用本地模型时保留已存的向量接口，隐藏的编辑内容留在本次草稿中。
    embedding: localEmbedding.value && savedEmbedding.value ? savedEmbedding.value : p.embedding,
    chat: { ...p.chat, endpoint: protocolEndpoint(p.chat.endpoint, chatProtocol.value) },
    endpoint: imageAddress(p, 'image'),
    embedded: p.embedded ? { ...p.embedded, endpoint: imageAddress(p.embedded, 'embedded') } : null,
  }
})
const enabled = computed(() => rules.value && (hasApi(draftPolicy.value) || !!whole.value ||
  imageRows.value.some(({ spec }) => spec && (preset(spec.image) || (custom(spec) && !!spec.endpoint.trim())))))
const { states, stored } = useKeyStatus(slot => {
  // 状态跟随本次打开的设置和接口地址，不随标签或外发记录页面切换。
  if (!opened.value || !rules.value) return ''
  const policy = draftPolicy.value
  if (slot === 'chat' || slot === 'embedding') return policy[slot].endpoint.trim()
  if (slot === 'pdf') return whole.value ? policy.pdf + ' ' + (policy.pdfEndpoint?.trim() ?? '') : ''
  const spec = profile(policy, slot)
  if (!spec || spec.image === 'local') return ''
  if (preset(spec.image)) return spec.image + ' ' + spec.endpoint.trim()
  return spec.endpoint.trim() ? spec.image + ' ' + spec.endpoint.trim() : ''
}, () => draftPolicy.value)

function keyHint(slot: KeySlot) {
  const state = states[slot]
  if (keys.value[slot].remove) return t.keyRemoving
  if (state === 'saved') return t.keySaved
  if (state === 'checking') return t.keyLoading
  if (state === 'unknown') return t.keyUnavailable
  const required = slot === 'pdf' || ((slot === 'image' || slot === 'embedded') && preset(profile(draftPolicy.value, slot)?.image))
  return required ? t.keyMissing : t.keyAbsent
}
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
  mode.value = data.policy.image === 'local' && (data.policy.embedded?.image ?? 'local') === 'local'
    && data.policy.pdf === 'local' && !hasApi(data.policy) ? 'local' : data.bypass ? 'bypass' : data.policy.global
}

async function refresh() {
  if (!props.status) return
  const pending = ++version
  try {
    const data = await backend.privacy()
    if (version === pending) summary(data)
  } catch { mode.value = 'unknown' }
}
watch(() => !!props.status, refresh, { immediate: true })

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

async function show(initial: keyof typeof t.tabs = 'ocr') {
  if (busy.value) return
  emit('editing')
  version++
  busy.value = true
  try {
    const data = await backend.privacy()
    summary(data)
    tab.value = initial
    result.value = ''
    savedRules.value = signature(data)
    savedEmbedding.value = { ...data.policy.embedding }
    rules.value = data
    chatProtocol.value = detectProtocol(data.policy.chat.endpoint) ?? 'chat'
    for (const slot of imageSlots) {
      visionProtocol.value[slot] = detectProtocol(profile(data.policy, slot)?.endpoint ?? '') ?? 'chat'
      editVisionAddress.value[slot] = false
    }
    trusted.value = data.policy.trusted.join('\n')
    message.value = ''
    history.value = null
    opened.value = true
    await nextTick()
    sheet.value?.showModal()
    busy.value = false
    await nextTick()
    sheet.value?.querySelector<HTMLButtonElement>('.heading button')?.focus()
  } catch { emit('warning', t.error) }
  finally { busy.value = false }
}

function imageChoice(spec: ImageSpec | null) {
  if (spec?.image !== 'local') return spec?.image ?? 'follow'
  return selected.value && !selected.value.disabled ? 'local:' + selected.value.id : ''
}

function selectImage(slot: ImageSlot, event: Event) {
  const field = event.target as HTMLSelectElement
  const policy = rules.value!.policy
  const previous = profile(policy, slot)
  if (!field.selectedOptions.length || field.selectedOptions[0].disabled) {
    field.value = imageChoice(previous)
    return
  }
  // 本地识别共用模型。仅切换本地档位时保留其他服务的凭据和外发规则。
  const local = field.value.startsWith('local:')
  if (local) {
    choose('ocr', field.value.slice('local:'.length))
    if (previous?.image === 'local') return
  }
  const value = local ? 'local' : field.value as ImageSpec['image'] | 'follow'
  if (previous?.image === 'ocrspace') previous.endpoint = ''
  if (value === 'follow') policy.embedded = null
  else if (slot === 'image') policy.image = value
  else policy.embedded = { endpoint: '', model: '', ...policy.embedded, image: value }
  if (policy.image !== 'local' && policy.embedded?.image !== 'local') delete edits.value.ocr
  changed(slot)
}

function resetKey(slot: ImageSlot | 'pdf') {
  keys.value[slot] = empty()
  rules.value!.policy.global = enabled.value ? 'manual' : 'off'
}

function changed(slot: ImageSlot | 'pdf') {
  const policy = rules.value!.policy
  if (slot === 'pdf') {
    delete policy.pdfEndpoint
  } else {
    if (slot === 'image' && policy.image === 'local' && policy.pdf === 'pages') policy.pdf = 'local'
    const spec = profile(policy, slot)
    if (spec && !custom(spec)) spec.endpoint = ''
    if (spec?.image === 'vision') {
      editVisionAddress.value[slot] = true
      visionProtocol.value[slot] = detectProtocol(spec.endpoint) ?? visionProtocol.value[slot]
    } else {
      if (spec) spec.model = ''
      visionProtocol.value[slot] = 'chat'
    }
  }
  resetKey(slot)
}

function switchProtocol(kind: 'chat' | ImageSlot) {
  const policy = rules.value!.policy
  if (kind === 'chat') {
    policy.chat.endpoint = protocolEndpoint(policy.chat.endpoint, chatProtocol.value)
    changeApi('chat', true)
  } else {
    const spec = profile(policy, kind)!
    spec.endpoint = protocolEndpoint(spec.endpoint, visionProtocol.value[kind])
    changed(kind)
  }
}

function changeApi(kind: 'chat' | 'embedding', address: boolean) {
  if (address) {
    keys.value[kind] = empty()
    if (kind === 'chat') chatProtocol.value = detectProtocol(rules.value!.policy.chat.endpoint) ?? chatProtocol.value
  }
  rules.value!.policy.global = enabled.value ? 'manual' : 'off'
}

async function credentials(draft: Privacy) {
  const apis = localEmbedding.value ? ['chat'] as const : ['chat', 'embedding'] as const
  const ocr = [...imageSlots, 'pdf'] as const
  for (const kind of apis) {
    const spec = draft.policy[kind]
    if (!!spec.model.trim() !== !!spec.endpoint.trim()) throw t.tabs[kind] + ' · ' + t.pair
  }
  // 先检查所有凭据，防止第二组漏填时第一组已经写入凭据库。
  for (const kind of ocr) {
    const { key, secret, remove } = keys.value[kind]
    if (remove || (!key && !secret)) continue
    const image = kind === 'pdf' ? undefined : profile(draft.policy, kind)?.image
    if (!key.trim() || (paired(image) && !secret.trim())) throw t[kind] + ' · ' + t.incomplete
  }
  for (const kind of apis) {
    const spec = draft.policy[kind]
    const { key, remove } = keys.value[kind]
    if (!spec.endpoint.trim() || (!remove && !key)) continue
    await backend.setApiKey(kind, spec, remove ? null : key.trim())
    stored(kind, !remove)
    keys.value[kind] = empty()
  }
  for (const kind of ocr) {
    const spec = kind === 'pdf' ? null : profile(draft.policy, kind)
    if (kind === 'pdf' ? !whole.value : !spec || spec.image === 'local') continue
    const { key, secret, remove } = keys.value[kind]
    if (!remove && !key && !secret) continue
    await backend.credential(draft.policy, kind, remove ? null : { key: key.trim(), secret: secret.trim() })
    stored(kind, !remove)
    keys.value[kind] = empty()
  }
}

async function save(test?: ApiKind) {
  if (!rules.value || busy.value) return
  busy.value = true
  tested.value = test
  probing.value = !!test
  result.value = ''
  message.value = ''
  const draft = { ...rules.value, policy: draftPolicy.value }
  draft.policy.trusted = trusted.value.split('\n').map(line => line.trim()).filter(Boolean)
  try {
    await credentials(draft)
    let saved = await backend.savePrivacy({ ...draft, roots: folders.value.map(row => row.rule) })
    const refreshModel = test && embeddingChanged.value
    await saveModels()
    if (refreshModel) saved = await backend.privacy()
    savedEmbedding.value = { ...saved.policy.embedding }
    if (localEmbedding.value) keys.value.embedding = empty()
    summary(saved)
    savedRules.value = signature(saved)
    trusted.value = saved.policy.trusted.join('\n')
    rules.value = saved
    if (test) {
      const check = await backend.testApi(test)
      result.value = t.connected(check.elapsedMs, check.dimensions)
    } else sheet.value?.close()
  } catch (e) { message.value = typeof e === 'string' ? e : t.failed }
  finally { busy.value = false; probing.value = false }
}

function closeLogs() {
  history.value = null
  message.value = ''
  void nextTick(() => sheet.value?.querySelector<HTMLButtonElement>('.heading button')?.focus())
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
  await nextTick()
  if (sheet.value?.open) {
    sheet.value.querySelector<HTMLElement>(history.value ? '.scroll' : '.heading button')?.focus()
  }
}

// 问答确认的第一项是操作名，后续项才是带编号、文件名和位置的引用。
function transferLabel(purpose: Outbound['purpose'], name: string, index: number) {
  if (purpose !== 'chat' && purpose !== 'query') return name
  if (name === '预计请求次数') return answerText.requests
  if (name === '追问改写和本轮资料发送') return answerText.followConsent
  if (name === '将检索改写后的问题，发送最多 8 段原文及先前核实的引文') return answerText.scope
  if (!index) return feedback(name)
  const split = name.lastIndexOf(' · ')
  return split < 0 ? name : name.slice(0, split + 3) + sourceLabel(name.slice(split + 3))
}

defineExpose({ show, refresh })
</script>

<template>
  <button class="local" :class="{ automatic: mode === 'auto' }" :title="t.title" @click="show()"><i></i>{{ label }}</button>
  <Teleport to="body">
    <Sheet size="content" class="privacy sheet" ref="sheet" @close="opened = false; keys = emptyKeys()" label="privacy-heading">
    <template #title>{{ history ? t.logs : t.title }}</template>
    <template #tools>
      <button v-if="history" @click="closeLogs">{{ t.settings }}</button>
        <button v-else :disabled="busy" @click="logs">{{ t.logs }} ›</button>
    </template>
      <div v-if="history" class="scroll" role="region" aria-labelledby="privacy-heading" tabindex="0">
        <p v-if="!history.length">{{ t.noRecords }}</p>
        <article v-for="log in history" :key="log.id">
          <div class="line"><strong>{{ auditLabel(log) }} · {{ t.modes[log.mode] }}<template v-if="log.files[0]?.turn"> · {{ answerText.turn }} {{ log.files[0].turn }}</template></strong>
            <time>{{ new Date(log.at).toLocaleString(locale) }}</time></div>
          <div class="line"><bdi>{{ log.endpoint }}</bdi><span :class="{ caution: !log.ok }">{{ log.ok ? t.success : t.failure }}</span></div>
          <p v-for="(file, i) in log.files" :key="i"><template v-if="file.kind">{{ answerText[file.kind] }} · </template>{{ file.path === '最近对话' ? answerText.history : file.path === '追问改写' ? answerText.rewrite : file.path === '回答' ? answerText.response : file.path.startsWith('#') ? file.path : feedback(file.path) }} · {{ t.counts(file.pages, file.chars) }}</p>
        </article>
        <button v-if="more" :disabled="busy" @click="logs">{{ t.more }}</button>
      </div>
      <div v-else-if="rules && opened" class="scroll" @input="result = ''; message = ''">
        <div class="segmented api-tabs" role="group" :aria-label="t.title">
          <label v-for="(text, code) in t.tabs" :key="code">
            <input v-model="tab" type="radio" name="api-tab" :value="code" :disabled="busy" />{{ text }}
          </label>
        </div>
        <fieldset v-if="tab === 'embedding'" class="local-choice stack" :disabled="busy">
          <p v-if="modelError" class="caution">{{ feedback(modelError) }}</p>
          <p v-else-if="!catalog">{{ modelText.loading }}</p>
          <template v-else>
            <label class="line">{{ modelText.localLabel }}
              <select id="local-embedding" :value="selection ?? ''" @change="choose('embedding', ($event.target as HTMLSelectElement).value || null)">
                <option value="">{{ modelText.none }}</option>
                <option v-for="m in options" :key="m.id" :value="m.id" :disabled="m.disabled">{{ m.label }}</option>
              </select>
            </label>
            <div v-if="selected && selected.source !== 'builtin'" class="line">
              <small>{{ modelText.sources[selected.source] }} · {{ modelText.unverified }}</small>
              <button v-if="selected.state === 'changed' && edits[tab] === undefined" class="link confirm-model"
                @click="choose(tab, selected.id)">{{ modelText.use }}</button>
            </div>
          </template>
        </fieldset>
        <fieldset v-if="tab === 'ocr'" :disabled="busy" class="providers stack">
          <p v-if="modelError" class="caution">{{ feedback(modelError) }}</p>
          <section v-for="{ slot, spec, kind } in imageRows" :key="slot" class="stack" :class="{ divider: slot === 'embedded' }">
            <label class="line">{{ t[slot] }}
              <select :id="slot + '-service'" :value="imageChoice(spec)" @change="selectImage(slot, $event)">
                <option v-for="m in options" :key="m.id" :value="'local:' + m.id" :disabled="m.disabled">{{ m.label }}</option>
                <option v-if="spec?.image === 'local' && (!selected || selected.disabled)" value="" disabled hidden>
                  {{ selected ? t.images.local + ' · ' + modelText.states[selected.state] : modelError ? t.images.local : modelText.loading }}
                </option>
                <option v-if="slot === 'embedded'" value="follow">{{ t.followImage }}</option>
                <option v-for="[code, text] in remoteImages" :key="code" :value="code">{{ text }}</option>
              </select>
            </label>
            <div v-if="spec?.image === 'local' && selected && selected.source !== 'builtin'
              && (slot === 'image' || rules.policy.image !== 'local')" class="line">
              <small>{{ modelText.unverified }}</small>
              <button v-if="selected.state === 'changed' && edits.ocr === undefined" class="link confirm-model"
                @click="choose('ocr', selected.id)">{{ modelText.use }}</button>
            </div>
            <p v-if="slot === 'embedded'">{{ t.embeddedHint }}</p>
            <p v-if="spec && preset(spec.image)">{{ t[spec.image] }}</p>
            <label v-if="spec?.image === 'ocrspace'" class="line">{{ t.proAddress }}
              <input :id="slot + '-space-address'" type="url" v-model="spec.endpoint" :placeholder="t.spaceFree"
                :aria-label="t[slot] + ' · ' + t.proAddress" spellcheck="false" autocomplete="off" @input="resetKey(slot)" />
            </label>
            <template v-if="spec && custom(spec)">
              <label v-if="spec.image === 'vision'" class="line">{{ t.protocol }}
                <select :id="kind + '-protocol'" v-model="visionProtocol[slot]" @change="switchProtocol(slot)">
                  <option v-for="(name, code) in t.protocols" :key="code" :value="code">{{ name }}</option>
                </select>
              </label>
              <label class="line">{{ t.apiAddress }}
                <input :id="slot === 'image' ? 'ocr-address' : 'embedded-address'" type="url" v-model="spec.endpoint"
                  :aria-label="t[slot] + ' · ' + t.endpoint" :placeholder="spec.image === 'vision' ? t.vision : t.placeholder"
                  spellcheck="false" autocomplete="off" @input="changed(slot)" />
              </label>
              <p v-if="/^http:/i.test(spec.endpoint.trim())" class="caution">{{ t.insecure }}</p>
            </template>
            <div v-if="spec && spec.image !== 'local'" class="keys stack">
              <label class="line">{{ spec.image === 'tencent' ? 'SecretId' : t.api }}
                <input :id="slot + '-key'" type="password" autocomplete="new-password" v-model="keys[slot].key" :disabled="keys[slot].remove"
                  :placeholder="keyHint(slot)" />
              </label>
              <label v-if="paired(spec.image)" class="line">{{ spec.image === 'tencent' ? 'SecretKey' : t.secret }}
                <input :id="slot + '-secret'" type="password" autocomplete="new-password" v-model="keys[slot].secret" :disabled="keys[slot].remove"
                  :placeholder="keyHint(slot)" />
              </label>
              <ModelName v-if="spec.image === 'vision'" :kind="kind" :endpoint="imageAddress(spec, slot)"
                v-model="spec.model" :mode="rules.policy.global" :token="keys[slot].key" :removing="keys[slot].remove"
                @update:model-value="rules.policy.global = 'manual'" />
              <div class="key-note">
                <p>{{ t.keep }}</p>
                <label class="remove"><input type="checkbox" v-model="keys[slot].remove" />{{ t.remove }}</label>
              </div>
              <template v-if="spec.image === 'vision'">
                <div class="line">
                  <button class="probe link" :aria-label="t[slot] + ' · ' + t.probe" @click="save(kind)">
                    {{ probing && tested === kind ? t.probing : t.probe }}
                  </button>
                  <small v-if="result && tested === kind" class="connected" role="status">{{ result }}</small>
                </div>
                <p>{{ t.visionProbe }}</p>
              </template>
            </div>
          </section>
          <label class="line divider pdf-select">{{ t.pdf }}
            <select id="pdf-service" v-model="rules.policy.pdf" @change="changed('pdf')">
              <option v-for="(text, code) in t.pdfs" :key="code" :value="code"
                :disabled="code === 'pages' && rules.policy.image === 'local'">{{ text }}</option>
            </select>
          </label>
          <p v-if="rules.policy.pdf === 'pages'">{{ t.page }}</p>
          <template v-if="whole">
            <p class="caution">{{ t.entire }} {{ pdfNotes[whole] }}</p>
            <label v-if="whole === 'ocrspace'" class="line">{{ t.proAddress }}
              <input id="pdf-space-address" type="url" v-model="rules.policy.pdfEndpoint" :placeholder="t.spaceFree"
                :aria-label="t.pdf + ' · ' + t.proAddress" spellcheck="false" autocomplete="off" @input="resetKey('pdf')" />
            </label>
            <div class="keys stack">
              <label class="line">{{ rules.policy.pdf === 'mineru' ? t.token : t.api }}
                <input id="pdf-key" type="password" autocomplete="new-password" v-model="keys.pdf.key" :disabled="keys.pdf.remove"
                  :placeholder="keyHint('pdf')" />
              </label>
              <div class="key-note">
                <p>{{ t.keep }}</p>
                <label class="remove"><input type="checkbox" v-model="keys.pdf.remove" />{{ t.remove }}</label>
              </div>
            </div>
          </template>
        </fieldset>
        <p v-else-if="tab === 'embedding' && localEmbedding">{{ modelText.selectionHint }}</p>
        <fieldset v-else :key="tab" :disabled="busy" class="api-fields stack">
          <p>{{ tab === 'chat' ? t.chatHint : t.embeddingHint }}</p>
          <label v-if="tab === 'chat'" class="line">{{ t.protocol }}
            <select id="chat-protocol" v-model="chatProtocol" @change="switchProtocol('chat')">
              <option v-for="(name, code) in t.protocols" :key="code" :value="code">{{ name }}</option>
            </select>
          </label>
          <label class="line">{{ t.apiAddress }}
            <input id="api-endpoint" type="url" v-model="rules.policy[tab].endpoint" placeholder="https://api.example.org/v1"
              autocomplete="off" spellcheck="false" @input="changeApi(tab, true)" />
          </label>
          <p v-if="/^http:/i.test(rules.policy[tab].endpoint.trim())" class="caution">{{ t.insecure }}</p>
          <label class="line">{{ t.api }}
            <input id="api-key" type="password" v-model="keys[tab].key" :disabled="keys[tab].remove"
              autocomplete="new-password" :placeholder="keyHint(tab)" />
          </label>
          <ModelName :kind="tab" :endpoint="draftPolicy[tab].endpoint" :mode="rules.policy.global" v-model="rules.policy[tab].model"
            :token="keys[tab].key" :removing="keys[tab].remove" @update:model-value="changeApi(tab, false)" />
          <div class="key-note">
            <p>{{ t.keep }}</p>
            <label class="remove"><input type="checkbox" v-model="keys[tab].remove" />{{ t.remove }}</label>
          </div>
        </fieldset>
        <div v-if="tab === 'chat' || (tab === 'embedding' && !localEmbedding)" class="stack">
          <div class="line">
            <button class="probe link" :disabled="busy" @click="save(tab)">{{ probing ? t.probing : t.probe }}</button>
            <small v-if="result" class="connected" role="status">{{ result }}</small>
          </div>
          <p>{{ t.probeNote }}</p>
        </div>
        <div class="stack divider">
          <div class="modes segmented" role="group" :aria-label="t.global">
            <label v-for="(text, mode) in t.modes" :key="mode">
              <input type="radio" v-model="rules.policy.global" :value="mode" name="privacy" :disabled="!enabled || busy" />{{ text }}
            </label>
          </div>
          <p>{{ enabled ? t.info[rules.policy.global] + (tab === 'ocr' ? ' ' + t.apply : '') : t.empty }}</p>
        </div>
        <section v-if="folders.length" class="stack divider">
          <strong>{{ t.folders }}</strong>
          <p>{{ t.strict }}</p>
          <label v-for="{ folder, rule } in folders" :key="folder.id" class="line rule">
            <span :title="folder.path">{{ folder.label }}</span>
            <select v-model="rule.mode" :disabled="busy">
              <option :value="null">{{ t.inherit }}</option>
              <option v-for="(text, mode) in t.modes" :key="mode" :value="mode">{{ text }}</option>
            </select>
          </label>
        </section>
        <VectorSettings v-if="tab === 'embedding' && !embeddingChanged" :local="rules.localEmbedding" :folders="folders" :progress="progress"
          :policy="rules.policy" :model="rules.embeddingId" :disabled="busy || unsaved" @warning="message = $event"
          @changed="(id, grant) => { const rule = rules?.roots.find(r => r.id === id); if (rule) rule.vectors = grant }" />
        <details class="divider" :open="!!rules.policy.trusted.length">
          <summary>{{ t.trusted }} · {{ rules.policy.trusted.length }}</summary>
          <p class="caution">{{ t.trustHint }}</p>
          <textarea :aria-label="t.trusted" v-model="trusted" :disabled="busy" rows="2" spellcheck="false" />
        </details>
      </div>
      <p v-if="message" role="alert" class="caution">{{ feedback(message) }}</p>
      <div class="actions">
        <button @click="sheet?.close()">{{ history ? t.close : f.cancel }}</button>
        <button v-if="!history" class="primary" :disabled="busy" @click="save()">{{ f.save }}</button>
      </div>
    </Sheet>
    <Sheet size="confirm" ref="consent" class="consent" label="consent-heading" @cancel.prevent="answer(false)">
    <template #title>{{ t.confirm }} · {{ first?.probe ? t.probeTitle : first ? t.purpose[first.purpose] : '' }}</template>
      <template v-if="first" :key="first.requestId">
        <div class="scroll" role="region" aria-labelledby="consent-heading" tabindex="0">
          <bdi class="target">{{ first.endpoint }}</bdi>
          <p v-if="first.verify" class="caution">{{ answerText.confirmReview }}</p>
          <p v-if="first.purpose === 'pdf'" class="caution">{{ t.entire }} {{ pdfNotice(first.endpoint) }}</p>
          <p v-if="!first.probe && first.purpose === 'embedding'" class="caution">{{ t.embedding }}</p>
          <article v-for="(file, i) in first.files" :key="i">
            <div class="line"><bdi>{{ i < (first.batchFiles ?? 0) ? file.name : transferLabel(first.purpose, file.name, i) }}</bdi><span v-if="file.pages.length">{{ first.purpose === 'pdf' ? t.whole(file.pages[0]) : t.pages(file.pages) }}</span></div>
            <p v-if="file.text">{{ i < (first.batchFiles ?? 0) ? file.text.replace(/^约 ([0-9]+) 字$/, answerText.approxChars.replace('{n}', '$1')) : file.text }}</p>
          </article>
          <p>{{ t.once }}</p>
        </div>
        <div class="actions">
          <button autofocus @click="answer(false)">{{ t.deny }}</button>
          <button class="primary" @click="answer(true)">{{ t.allow }}</button>
        </div>
      </template>
    </Sheet>
  </Teleport>
</template>

<style scoped>
.local.automatic, .caution { color: var(--warning); }
.local.automatic i { background: currentColor; }
.scroll button { color: var(--green); }
.providers { --field-width: min(70%, calc(100% - 110px)); }
.providers select:has(option:checked:disabled), .providers option:disabled, .local-choice option:disabled { color: var(--muted); }
.providers .line, .api-fields .line { white-space: nowrap; }
:is(.providers, .api-fields, .local-choice) label.line > :is(input, select) { width: var(--field-width); text-overflow: ellipsis; }
.key-note { display: flex; flex-wrap: wrap; gap: var(--row-gap); align-items: flex-start; }
.key-note p { flex: 1 1 220px; }
.remove { flex: none; }
.probe { background: var(--mist); padding-inline: 14px; font-weight: 550; }
.connected { color: var(--green); }
.remove { display: flex; gap: 6px; align-items: center; font-size: var(--text-sm); color: var(--muted); }
.remove:has(:checked) { color: var(--warning); }
.rule span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.rule select { flex: none; }
details textarea { margin-top: 8px; }
article { padding-bottom: 12px; border-bottom: 1px solid var(--line); overflow-wrap: anywhere; }
article p { white-space: pre-wrap; }
article span { flex-shrink: 0; }
.target { display: block; background: var(--mist); padding: 10px; border-radius: var(--radius-md); overflow-wrap: anywhere; }
</style>
