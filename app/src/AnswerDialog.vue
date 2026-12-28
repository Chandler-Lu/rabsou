<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import AddEvidence from './AddEvidence.vue'
import AnswerActions from './AnswerActions.vue'
import AnswerCitation from './AnswerCitation.vue'
import { comparisonHeading } from './answerCopy'
import { feedback, isDocumentOutputError } from './locales/feedback'
import { computed, nextTick, onUnmounted, ref, shallowRef, watch } from 'vue'
import { backend, type Answer, type NaturalPlan, type Reference, type Outline, type Status } from './backend'
import { applyPlan, checkedRows, groupCitations, quoteParts, citations, localDay, questionPlan } from './answers'
import { emptyFilters, compileFilters, type Filters } from './filters'
import { sourceLabel } from './preview'
import { answerText as t, previewText } from './messages'

const props = defineProps<{ status: Status, queryId?: number, pending: boolean, matched: boolean }>()
const emit = defineEmits<{ settings: [] }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const panel = ref<HTMLElement>()
const input = ref<HTMLInputElement>()
const draft = ref('')
const phase = ref('')
const message = ref('')
const warning = ref('')
const hovered = shallowRef<Reference>()
const focused = shallowRef<Reference>()
const streamed = ref('')
const turns = shallowRef<Answer[]>([])
const reference = shallowRef<Reference>()
const sourceTurn = computed(() => turns.value.find(turn => reference.value && turn.sources.includes(reference.value)))
const current = ref(0)
const pendingText = ref('')
const replacing = ref(false)
const visible = computed(() => replacing.value && current.value ? turns.value.slice(0, -1) : turns.value)
const documents = ref<(Outline & { fileId: number, start: number, stop: number })[]>([])
const comparing = computed(() => documents.value.length === 2)
const documentAction = computed(() => comparing.value ? t.compare : t.summarize)
const documentNames = computed(() => documents.value.map((d, i) => (comparing.value ? (i ? 'B · ' : 'A · ') : '') + d.name).join(' · '))
const summaryFailed = ref(false)
const choosing = ref(false)
const documentMode = ref(false)
const totals = computed(() => documents.value.map(doc => doc.sections.slice(doc.start, doc.stop + 1).reduce((n, section) => n + section.chars, 0)))
function cited(answer: Answer) {
  const ids = new Set(answer.sentences.flatMap(s => s.ids))
  return answer.sources.filter(s => ids.has(s.id))
}

async function showFiles(files: number[]) {
  if (props.queryId == null || dialog.value?.open) return
  initial = emptyFilters()
  queryId = props.queryId
  generation = props.status.generation
  documentMode.value = true
  dialog.value?.showModal()
  const id = current.value = ++next
  phase.value = t.searching
  try {
    const outlines = await Promise.all(files.map(file => backend.outline(queryId!, file)))
    if (id !== current.value) return
    documents.value = outlines.map((doc, i) => ({ ...doc, fileId: files[i], start: 0, stop: doc.chars > 200000 ? 0 : doc.sections.length - 1 }))
    phase.value = ''
    current.value = 0
    choosing.value = outlines.some(d => d.chars > 200000)
    if (!choosing.value) await summarize()
  } catch (e) {
    if (id === current.value) {
      phase.value = ''
      current.value = 0
      message.value = typeof e === 'string' ? e : t.failed
    }
  }
}
async function summarize() {
  if (!documents.value.length || current.value || queryId == null) return
  const id = current.value = ++next
  replacing.value = !!turns.value.length
  summaryFailed.value = false
  choosing.value = false
  message.value = ''
  phase.value = t.progress
  pendingText.value = documentAction.value
  try {
    const files = documents.value.map(doc => ({ fileId: doc.fileId, first: doc.sections[doc.start].first, end: doc.sections[doc.stop].end }))
    const answer = await backend.summarize({ id, generation, queryId, question: pendingText.value, files }, event => {
      if (current.value === id) phase.value = event.verifying ? t.verifying : t.progress + ' ' + Math.min(event.done + 1, event.total) + ' / ' + event.total
    })
    if (id !== current.value) { void backend.closeConversation(answer.conversation).catch(() => {}); return }
    conversation = answer.conversation
    turns.value = [answer]
    plan = { text: answer.question, nameOnly: false, exts: [], mtimeFrom: null, mtimeTo: null }
  } catch (e) {
    if (id === current.value) {
      summaryFailed.value = true
      message.value = typeof e === 'string' ? e : t.failed
    }
  } finally {
    if (id === current.value) { phase.value = ''; current.value = 0; replacing.value = false }
  }
}
const preview = computed(() => {
  // 生成中的编号尚未核对，暂时只显示连续引用的首个编号和数量。
  const text = streamed.value.replace(/\[[AB]?\d+\](?:[ \t]*\[[AB]?\d+\])+/g, group =>
    group.slice(0, group.indexOf(']')) + ' +' + (group.split('[').length - 2) + ']')
  return citations(text, 0)
})
function rows(answer: Answer) {
  if (/^没有找到依据[。.]?$/.test(answer.text.trim())) return [{ parts: [t.noEvidence], missing: false, reason: null, partial: false, tail: undefined }]
  return checkedRows(answer).map(row => {
    const last = row.parts.at(-1)
    const tail = typeof last === 'string' ? last.match(/\s+$/u)?.[0] : undefined
    if (tail) row.parts[row.parts.length - 1] = String(last).trimEnd()
    return { ...row, parts: groupCitations(row.parts), tail }
  })
}
let next = Date.now() * 1000
let generation = 0
let initial: Filters
let waiting = false
let queryId: number | undefined
let plan: NaturalPlan | undefined
let conversation: number | undefined
let lastScroll = 0

async function jump(source?: Reference) {
  if (source) lastScroll = panel.value?.scrollTop ?? 0
  hovered.value = focused.value = undefined
  reference.value = source
  message.value = ''
  await nextTick()
  panel.value?.scrollTo(0, source ? 0 : lastScroll)
  panel.value?.focus()
}

function cancel(event: Event, fromButton: boolean) {
  event.preventDefault()
  if (reference.value && !fromButton) void jump()
  else forget()
}

function forget() {
  hovered.value = focused.value = undefined
  waiting = false
  documentMode.value = choosing.value = summaryFailed.value = false
  documents.value = []
  if (current.value) void backend.stopAnswer(current.value).catch(() => {})
  if (conversation) void backend.closeConversation(conversation).catch(() => {})
  conversation = queryId = plan = undefined
  current.value = 0
  phase.value = message.value = warning.value = streamed.value = draft.value = pendingText.value = ''
  reference.value = undefined
  turns.value = []
  dialog.value?.close()
}
onUnmounted(forget)
watch(() => [props.status.projectId, props.status.generation], forget)
watch(() => props.queryId, value => {
  if (queryId != null && value !== queryId) forget()
})

async function scrollEnd() {
  await nextTick()
  panel.value?.scrollTo(0, panel.value.scrollHeight)
}

async function run(text: string, regenerate = false) {
  if (documentMode.value && (!turns.value.length || (regenerate && turns.value.length === 1))) return summarize()
  text = text.trim()
  if (!text || current.value || (!regenerate && turns.value.length >= 10)) return
  pendingText.value = text
  summaryFailed.value = false
  replacing.value = regenerate
  message.value = streamed.value = ''
  if (!turns.value.length && props.pending) {
    phase.value = t.searching
    waiting = true
    return
  }
  const id = current.value = ++next
  const first = !turns.value.length
  if (first) {
    generation = props.status.generation
    queryId = props.matched ? props.queryId : undefined
  }
  try {
    if (!plan) {
      if (queryId != null) plan = { text, nameOnly: false, exts: [], mtimeFrom: null, mtimeTo: null }
      else {
        phase.value = t.rewriting
        const result = await questionPlan(text, localDay())
        if (id !== current.value) return
        if (result.fallback) warning.value = t.fallback
        plan = result.plan
      }
    }
    phase.value = t.searching
    void scrollEnd()
    const filter = compileFilters(applyPlan(initial, plan))
    if (typeof filter === 'string') throw filter
    const value = await backend.ask({ id, generation, queryId, conversation, regenerate,
      question: text, text: plan.text, nameOnly: plan.nameOnly, filter }, event => {
      if (id !== current.value) return
      if (event.event === 'delta') streamed.value += event.data
      else phase.value = event.event === 'rewriting' ? t.context : event.event === 'verifying' ? t.verifying : event.event === 'embedding' ? t.embedding : t.answering
    })
    if (id !== current.value) {
      if (value.conversation) void backend.closeConversation(value.conversation).catch(() => {})
      return
    }
    conversation = value.conversation
    turns.value = [...(regenerate ? turns.value.slice(0, -1) : turns.value), { ...value, question: text }]
    if (!regenerate) draft.value = ''
  } catch (e) {
    if (id === current.value) message.value = typeof e === 'string' ? e : t.failed
  } finally {
    if (id === current.value) {
      current.value = 0
      phase.value = streamed.value = ''
      await scrollEnd()
      input.value?.focus()
    }
  }
}
watch(() => props.pending, pending => {
  if (!pending && waiting) { waiting = false; void run(pendingText.value) }
})

function show(value: string, filters: Filters) {
  if (!value.trim() || dialog.value?.open) return
  initial = { ...filters, roots: [...filters.roots] }
  dialog.value?.showModal()
  void run(value)
}
async function openFile() {
  try { if (await backend.open(reference.value!.fileId, generation)) message.value = previewText.copyOpened }
  catch (e) { message.value = typeof e === 'string' ? e : t.failed }
}
defineExpose({ show, showFiles, forget })
</script>

<template>
  <Sheet size="content" ref="dialog" class="answers" label="answer-title" @cancel="cancel">
    <template #title>{{ reference ? t.source(reference.id) : t.run }}</template>
    <div ref="panel" class="scroll" tabindex="-1">
      <template v-if="reference">
        <div class="stack">
          <strong>{{ reference.name }}</strong>
          <small>{{ sourceLabel(reference.location) }}</small>
        </div>
        <div class="excerpt">{{ reference.before }}<template v-for="(part, i) in quoteParts(reference)" :key="i"><mark v-if="part.mark">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template>{{ reference.after }}</div>
      </template>
      <template v-else>
        <div v-if="choosing" class="stack">
          <strong>{{ t.range }}</strong>
          <small>{{ t.rangeHint }}</small>
          <div v-for="(doc, index) in documents" :key="doc.fileId" class="stack">
            <bdi>{{ doc.name }}</bdi>
            <div v-if="doc.chars > 200000" class="line range">
              <select v-model="doc.start" :aria-label="t.range"><option v-for="(section, i) in doc.sections" :key="i" :value="i">{{ sourceLabel(section.label) }}</option></select>
              –
              <select v-model="doc.stop" :aria-label="t.range"><option v-for="(section, i) in doc.sections" :key="i" :value="i" :disabled="i < doc.start">{{ sourceLabel(section.label) }}</option></select>
            </div>
            <small>{{ totals[index] }} {{ t.chars }}</small>
          </div>
          <button class="primary summarize" :disabled="totals.some(n => !n || n > 200000)" @click="summarize">{{ comparing ? t.compare : t.startSummary }}</button>
        </div>
        <article v-for="(answer, index) in visible" :key="index" class="turn">
          <div class="stack">
            <strong class="question">{{ answer.question }}</strong>
            <small v-if="!index && documentMode">{{ documentNames }}</small>
            <small v-else-if="!index && queryId != null">{{ t.results }}</small>
            <small v-else>{{ answer.semantic ? t.combined : t.keywords }} · {{ answer.standalone ?? plan?.text }}</small>
          </div>
          <p v-if="!index && warning" class="caution">{{ warning }}</p>
          <div class="reply">
            <span v-for="(sentence, i) in rows(answer)" :key="i">
              <strong v-if="comparisonHeading(answer.sentences, i)" class="group">{{ comparisonHeading(answer.sentences, i) }}</strong>
              <template v-for="(part, j) in sentence.parts" :key="j">
                <span v-if="typeof part === 'object'" class="cite-end"><AnswerCitation
                  :sources="part.indexes.map(n => answer.sources[n - 1])"
                  @hover="hovered = $event" @focus="focused = $event" @jump="jump" />{{ part.punctuation }}</span>
                <template v-else>{{ part }}</template>
              </template>
              <small v-if="sentence.missing" class="caution missing">{{ sentence.reason ? feedback(sentence.reason) : t.unsupported }}</small>
              <small v-else-if="sentence.partial" class="partial">{{ t.partial }}</small>
              <AddEvidence v-if="answer.sentences[i]?.group && answer.sentences[i].ids.length" :generation="generation"
                origin="compare" :question="answer.question" :sources="answer.sources.filter(s => answer.sentences[i].ids.includes(s.id))" />
              {{ sentence.tail }}
            </span>
          </div>
          <p v-if="answer.verified === 'failed'" class="caution verification">{{ t.checkFailed }}</p>
          <p v-if="answer.blocked" class="caution blocked">{{ t.blocked(answer.blocked) }}</p>
          <p v-if="answer.blockedFiles" class="caution blocked">{{ t.blockedFiles(answer.blockedFiles) }}</p>
          <p v-if="answer.warning" class="caution">{{ feedback(answer.warning ?? '') }}</p>
          <div v-if="cited(answer).length" class="stack divider">
            <strong>{{ t.sources }}</strong>
            <button v-for="source in cited(answer)" :key="source.id" class="line source" :class="{ linked: (hovered ?? focused) === source }" @click="jump(source)">
              <bdi>[{{ source.id }}] {{ source.name }}</bdi><small>{{ sourceLabel(source.location) }} ›</small>
            </button>
            <p>{{ t.disclaimer }}</p>
          </div>
          <AnswerActions :answer="answer" :can-regenerate="index === turns.length - 1 && !current"
            @regenerate="run(answer.question, true)" />
        </article>
        <div v-if="summaryFailed && !visible.length" class="stack">
          <strong class="question">{{ documentAction }}</strong>
          <small>{{ documentNames }}</small>
        </div>
        <div v-if="phase" class="turn">
          <strong class="question">{{ pendingText }}</strong>
          <p role="status">{{ phase }}</p>
          <div v-if="streamed" class="reply streaming"><span v-for="(line, i) in preview" :key="i">{{ line.parts.join('') }}</span></div>
        </div>
      </template>
    </div>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div v-if="reference" class="actions">
      <button class="back" @click="jump()">{{ t.back }}</button>
      <AddEvidence v-if="status.projectId != null" :generation="generation" :sources="[reference]" origin="answer" :question="sourceTurn?.question" />
      <button class="primary" @click="openFile">{{ t.open }}</button>
    </div>
    <div v-else-if="message" class="actions">
      <button v-if="!isDocumentOutputError(message)" @click="emit('settings')">{{ t.settings }}</button>
      <button v-if="summaryFailed" class="primary" @click="summarize">{{ t.regenerate }}</button>
      <button v-else-if="!documentMode || documents.length" class="primary" @click="run(pendingText, replacing)">{{ t.retry }}</button>
    </div>
    <template v-if="!reference && turns.length">
      <p v-if="turns.length >= 10" class="turn-limit">{{ t.limit }}</p>
      <form v-else class="follow" @submit.prevent="run(draft)">
        <input ref="input" v-model="draft" :disabled="!!current" :placeholder="t.follow" :aria-label="t.follow" maxlength="2000" />
        <button type="submit" class="primary" :disabled="!!current || !draft.trim()">{{ t.send }}</button>
      </form>
    </template>
  </Sheet>
</template>

<style scoped>
.answers { width: min(650px, calc(100vw - 32px)); overflow-wrap: anywhere; }
.range select { width: 43%; }
.group { display: block; margin-top: 10px; color: var(--green); }
.question { font-size: var(--text-xl); }
.reply, .excerpt { white-space: pre-wrap; line-height: 1.9; }
.excerpt { color: var(--muted); }
.excerpt mark { background: var(--soft); color: var(--ink); }
.cite-end { white-space: nowrap; }
.turn > .reply { margin-top: var(--space-2); }
.partial { color: #634000; background: #ffe49a; }
.missing { background: var(--warning-bg); }
.answers .source.linked { background: var(--active); outline: 2px solid var(--green); }
.partial, .missing { display: inline; margin-inline: var(--space-1); border-radius: var(--radius-sm); padding: 1px var(--space-1); font-size: var(--text-xs); }
.source { padding: 6px 10px; background: var(--mist); text-align: left; font-size: var(--text-base); }
.source bdi { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.source small { flex: none; }
.turn + .turn { border-top: 1px solid var(--line); padding-top: 16px; margin-top: 16px; }
.follow, .turn-limit { flex: none; border-top: 1px solid var(--line); padding: var(--space) var(--inset); }
.follow { display: flex; align-items: center; gap: var(--row-gap); }
.follow input { flex: 1; min-width: 0; }
.follow input:focus { border-color: var(--green); box-shadow: var(--shadow-halo); }
.follow button { flex: none; height: var(--control); padding: 0 20px; }
</style>
