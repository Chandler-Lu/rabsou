<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, shallowRef, watch } from 'vue'
import { backend, type Answer, type NaturalPlan, type Status } from './backend'
import { applyPlan, citations, localDay } from './answers'
import { compileFilters, type Filters } from './filters'
import { answerText as t } from './messages'

const props = defineProps<{ status: Status }>()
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
const selected = ref(0)
const reference = computed(() => answer.value?.sources[selected.value - 1])
const rows = computed(() => answer.value ? citations(answer.value.text, answer.value.sources.length) : [])
let next = Date.now() * 1000
let current = 0
let generation = 0
let initial: Filters

async function jump(number: number) {
  selected.value = number
  message.value = ''
  await nextTick()
  panel.value?.scrollTo(0, 0)
  panel.value?.focus()
}

function stop() {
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

async function run() {
  if (current) return
  const id = current = ++next
  selected.value = 0
  message.value = warning.value = streamed.value = keywords.value = ''
  answer.value = undefined
  phase.value = t.rewriting
  const text = question.value
  try {
    let plan: NaturalPlan
    try { plan = await backend.interpret(text, localDay()) }
    catch (error) {
      if (error !== t.invalid) throw error
      if (id !== current) return
      warning.value = t.fallback
      plan = { text, nameOnly: false, exts: [], mtimeFrom: null, mtimeTo: null }
    }
    if (id !== current) return
    keywords.value = plan.text
    phase.value = t.searching
    const filter = compileFilters(applyPlan(initial, plan))
    if (typeof filter === 'string') throw filter
    generation = props.status.generation
    const value = await backend.ask({ id, generation, question: text, text: plan.text, nameOnly: plan.nameOnly, filter }, event => {
      if (id !== current) return
      if (event.event === 'delta') streamed.value += event.data
      else phase.value = event.event === 'embedding' ? t.embedding : t.answering
    })
    if (id === current) answer.value = value
  } catch (e) {
    if (id === current) message.value = typeof e === 'string' ? e : t.failed
  } finally {
    if (id === current) { current = 0; phase.value = ''; streamed.value = '' }
  }
}

function show(value: string, filters: Filters) {
  if (!value.trim() || dialog.value?.open) return
  question.value = value.trim()
  initial = { ...filters, roots: [...filters.roots] }
  dialog.value?.showModal()
  void run()
}
async function openFile() {
  try { await backend.open(reference.value!.fileId, generation) }
  catch (e) { message.value = typeof e === 'string' ? e : t.failed }
}
defineExpose({ show })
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
          <small>{{ reference.location }}</small>
        </div>
        <div class="excerpt">{{ reference.before }}<mark>{{ reference.body }}</mark>{{ reference.after }}</div>
      </template>
      <template v-else>
        <div class="stack">
          <strong class="question">{{ question }}</strong>
          <small v-if="keywords">{{ answer?.semantic ? t.combined : t.keywords }} · {{ keywords }}</small>
        </div>
        <p v-if="phase" role="status">{{ phase }}</p>
        <div v-if="streamed" class="reply">{{ streamed }}</div>
        <template v-if="answer">
          <div class="reply">
            <span v-for="(sentence, i) in rows" :key="i">
              <template v-for="(part, j) in sentence.parts" :key="j">
                <button v-if="typeof part === 'number'" class="citation" :aria-label="t.source(part)" @click="jump(part)">[{{ part }}]</button>
                <template v-else>{{ part }}</template>
              </template>
              <small v-if="sentence.missing" class="caution missing">{{ t.unsupported }}</small>
            </span>
          </div>
          <p v-if="answer.blocked" class="caution blocked">{{ t.blocked(answer.blocked) }}</p>
          <p v-if="warning || answer.warning" class="caution">{{ warning }}{{ answer.warning }}</p>
          <div v-if="answer.sources.length" class="stack divider">
            <strong>{{ t.sources }}</strong>
            <button v-for="(source, i) in answer.sources" :key="i" class="line source" @click="jump(i + 1)">
              <bdi>[{{ i + 1 }}] {{ source.name }}</bdi><small>{{ source.location }} ›</small>
            </button>
            <p>{{ t.disclaimer }}</p>
          </div>
        </template>
      </template>
    </div>
    <p v-if="message" role="alert">{{ message }}</p>
    <div v-if="reference" class="actions">
      <button class="back" @click="jump(0)">{{ t.back }}</button>
      <button class="primary" @click="openFile">{{ t.open }}</button>
    </div>
    <div v-else-if="message" class="actions">
      <button @click="emit('settings')">{{ t.settings }}</button>
      <button class="primary" @click="run">{{ t.retry }}</button>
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
.missing { margin-inline: 5px; border-radius: 4px; background: var(--warning-bg); padding: 2px 5px; }
.source { padding: 6px 10px; background: var(--mist); text-align: left; font-size: 13px; }
.source bdi { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.source small { flex: none; }
</style>
