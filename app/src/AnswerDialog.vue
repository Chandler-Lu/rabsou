<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import { computed, nextTick, onUnmounted, ref, shallowRef, watch } from 'vue'
import { backend, type Answer, type NaturalPlan, type Status } from './backend'
import { applyPlan, checkedRows, quoteParts, citations, localDay, questionPlan } from './answers'
import { compileFilters, type Filters } from './filters'
import { sourceLabel } from './preview'
import { answerText as t, previewText } from './messages'

const props = defineProps<{ status: Status, queryId?: number, pending: boolean, matched: boolean }>()
const emit = defineEmits<{ settings: [] }>()
const dialog = ref<HTMLDialogElement>()
const panel = ref<HTMLElement>()
const question = ref('')
const keywords = ref('')
const phase = ref('')
const message = ref('')
const warning = ref('')
const streamed = ref('')
const answer = shallowRef<Answer>()
const reused = ref(false)
const fromResults = ref(false)
const selected = ref(0)
const reference = computed(() => answer.value?.sources[selected.value - 1])
const preview = computed(() => citations(streamed.value, 0))
const rows = computed(() => {
  if (!answer.value) return []
  const { text } = answer.value
  if (/^没有找到依据[。.]?$/.test(text.trim())) return [{ parts: [t.noEvidence], missing: false, reason: null, partial: false }]
  return checkedRows(answer.value)
})
let next = Date.now() * 1000
let current = 0
let generation = 0
let initial: Filters
let waiting = false
// 仅在当前检索和配置未变化时保留一份带出处的完整回答，不写入磁盘。
let last: { question: string, day: string, queryId: number, plan: NaturalPlan, answer: Answer } | undefined
function forget() { last = undefined }
watch(() => [props.queryId, props.status.generation, props.status.projectId], forget)

async function jump(number: number) {
  selected.value = number
  message.value = ''
  await nextTick()
  panel.value?.scrollTo(0, 0)
  panel.value?.focus()
}

function stop() {
  waiting = false
  if (current) void backend.stopAnswer(current).catch(() => {})
  current = 0
  phase.value = ''
  streamed.value = ''
}

function close() {
  stop()
  dialog.value?.close()
  answer.value = undefined
  question.value = ''
  keywords.value = ''
}
onUnmounted(stop)
watch(() => props.status.projectId, close)

async function run(fresh = false) {
  if (current) return
  selected.value = 0
  reused.value = fromResults.value = false
  message.value = warning.value = streamed.value = keywords.value = ''
  answer.value = undefined
  if (props.pending) {
    phase.value = t.searching
    waiting = true
    return
  }
  const text = question.value
  const queryId = props.queryId
  const today = localDay()
  fromResults.value = queryId != null && props.matched
  const previous = last && last.question === text && last.queryId === queryId && last.day === today ? last : undefined
  if (previous && !fresh) {
    phase.value = ''
    reused.value = true
    keywords.value = previous.plan.text
    answer.value = previous.answer
    return
  }
  const id = current = ++next
  try {
    let plan: NaturalPlan
    if (fromResults.value) {
      plan = { text, nameOnly: false, exts: [], mtimeFrom: null, mtimeTo: null }
    } else if (previous) {
      plan = previous.plan
    } else {
      phase.value = t.rewriting
      const result = await questionPlan(text, today)
      if (id !== current) return
      if (result.fallback) warning.value = t.fallback
      plan = result.plan
    }
    if (id !== current) return
    keywords.value = plan.text
    phase.value = t.searching
    const filter = compileFilters(applyPlan(initial, plan))
    if (typeof filter === 'string') throw filter
    generation = props.status.generation
    const value = await backend.ask({ id, generation, queryId: fromResults.value ? queryId : undefined,
      question: text, text: plan.text, nameOnly: plan.nameOnly, filter }, event => {
      if (id !== current) return
      if (event.event === 'delta') streamed.value += event.data
      else phase.value = event.event === 'verifying' ? t.verifying : event.event === 'embedding' ? t.embedding : t.answering
    })
    if (id !== current) return
    answer.value = value
    if (queryId != null && props.queryId === queryId && generation === props.status.generation
      && !warning.value && !value.warning && rows.value.some(s => s.parts.some(p => typeof p === 'number'))
      && value.verified !== 'failed' && !rows.value.some(s => s.missing || s.partial)) {
      last = { question: text, day: today, queryId, plan, answer: value }
    } else forget()
  } catch (e) {
    if (id === current) message.value = typeof e === 'string' ? e : t.failed
  } finally {
    if (id === current) { current = 0; phase.value = ''; streamed.value = '' }
  }
}

watch(() => props.pending, pending => {
  if (!pending && waiting) { waiting = false; void run() }
})

function show(value: string, filters: Filters) {
  if (!value.trim() || dialog.value?.open) return
  question.value = value.trim()
  initial = { ...filters, roots: [...filters.roots] }
  dialog.value?.showModal()
  void run()
}
async function openFile() {
  try { if (await backend.open(reference.value!.fileId, generation)) message.value = previewText.copyOpened }
  catch (e) { message.value = typeof e === 'string' ? e : t.failed }
}
defineExpose({ show, forget })
</script>

<template>
  <dialog ref="dialog" class="sheet answers" aria-labelledby="answer-title" @cancel.prevent="reference ? jump(0) : close()">
    <div class="heading">
      <h2 id="answer-title">{{ reference ? t.source(selected) : t.run }}</h2>
      <button @click="close">{{ phase ? t.cancel : t.close }}</button>
    </div>
    <div ref="panel" class="scroll" tabindex="-1">
      <template v-if="reference">
        <div class="stack">
          <strong>{{ reference.name }}</strong>
          <small>{{ sourceLabel(reference.location) }}</small>
        </div>
        <div class="excerpt">{{ reference.before }}<template v-for="(part, i) in quoteParts(reference)" :key="i"><mark v-if="part.mark">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template>{{ reference.after }}</div>
      </template>
      <template v-else>
        <div class="stack">
          <strong class="question">{{ question }}</strong>
          <small v-if="fromResults">{{ t.results }}</small>
          <small v-else-if="keywords">{{ answer?.semantic ? t.combined : t.keywords }} · {{ keywords }}</small>
          <small v-if="reused" class="reused">{{ t.reused }}</small>
        </div>
        <p v-if="phase" role="status">{{ phase }}</p>
        <div v-if="streamed" class="reply"><span v-for="(line, i) in preview" :key="i">{{ line.parts.join('') }}</span></div>
        <template v-if="answer">
          <div class="reply">
            <span v-for="(sentence, i) in rows" :key="i">
              <template v-for="(part, j) in sentence.parts" :key="j">
                <button v-if="typeof part === 'number'" class="citation" :aria-label="t.source(part)" @click="jump(part)">[{{ answer.sources[part - 1]?.id }}]</button>
                <template v-else>{{ part }}</template>
              </template>
              <small v-if="sentence.missing" class="caution missing">{{ sentence.reason ? feedback(sentence.reason) : t.unsupported }}</small>
              <small v-else-if="sentence.partial" class="partial">{{ t.partial }}</small>
            </span>
          </div>
          <p v-if="answer.verified === 'failed'" class="caution verification">{{ t.checkFailed }}</p>
          <p v-if="answer.blocked" class="caution blocked">{{ t.blocked(answer.blocked) }}</p>
          <p v-if="answer.blockedFiles" class="caution blocked">{{ t.blockedFiles(answer.blockedFiles) }}</p>
          <p v-if="warning || answer.warning" class="caution">{{ warning }}{{ feedback(answer.warning ?? '') }}</p>
          <div v-if="answer.sources.length" class="stack divider">
            <strong>{{ t.sources }}</strong>
            <button v-for="(source, i) in answer.sources" :key="i" class="line source" @click="jump(i + 1)">
              <bdi>[{{ source.id }}] {{ source.name }}</bdi><small>{{ sourceLabel(source.location) }} ›</small>
            </button>
            <p>{{ t.disclaimer }}</p>
          </div>
        </template>
      </template>
    </div>
    <p v-if="message" role="alert">{{ feedback(message) }}</p>
    <div v-if="reference" class="actions">
      <button class="back" @click="jump(0)">{{ t.back }}</button>
      <button class="primary" @click="openFile">{{ t.open }}</button>
    </div>
    <div v-else-if="message" class="actions">
      <button @click="emit('settings')">{{ t.settings }}</button>
      <button class="primary" @click="run(true)">{{ t.retry }}</button>
    </div>
    <div v-else-if="answer?.sources.length" class="actions">
      <button class="regenerate" @click="run(true)">{{ t.regenerate }}</button>
    </div>
  </dialog>
</template>

<style scoped>
.answers { width: min(650px, calc(100vw - 32px)); overflow-wrap: anywhere; }
.question { font-size: 16px; }
.reply, .excerpt { white-space: pre-wrap; line-height: 1.9; }
.excerpt { color: var(--muted); }
.excerpt mark { background: var(--soft); color: var(--ink); }
.answers .citation { min-height: 0; padding-inline: 3px; font-weight: 650; color: var(--green); font-size: 13px; }
.partial { color: #634000; background: #ffe49a; }
.missing { background: var(--warning-bg); }
.partial, .missing { margin-inline: 5px; border-radius: 4px; padding: 2px 5px; }
.source { padding: 6px 10px; background: var(--mist); text-align: left; font-size: 13px; }
.source bdi { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.source small { flex: none; }
</style>
