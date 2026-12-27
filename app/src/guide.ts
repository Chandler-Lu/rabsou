// SPDX-License-Identifier: AGPL-3.0-only
import { computed, nextTick, reactive, ref, watch, type Ref } from 'vue'
import { backend, type GuideState, type Status } from './backend'
import { guideText as t } from './messages'

type Step = GuideState['step']
type Action = 'created' | 'results' | 'moved' | 'opened' | 'finish' | 'restart'

export function transition(step: Step | 0, action: Action): Step | 0 {
  if (action === 'restart') return 1
  if (!step || action === 'finish') return 0
  if (step === 1 && action === 'created') return 2
  if (step === 2 && action === 'results') return 3
  if (step === 3 && action === 'moved') return 4
  if (step === 4 && action === 'opened') return 0
  return step
}

export function suggestions(names: string[]) {
  const counts = new Map<string, number>()
  for (const name of names) {
    const words = new Set<string>()
    for (const word of name.replace(/\.[^.]+$/, '').match(/[\p{L}]+/gu) ?? []) {
      if (/^\p{Script=Han}{3,}$/u.test(word)) {
        const chars = Array.from(word)
        for (let i = 1; i < chars.length; i++) words.add(chars[i-1] + chars[i])
      } else if (word.length >= 2) words.add(word)
    }
    for (const word of words) counts.set(word, 1 + (counts.get(word) ?? 0))
  }
  return Array.from(counts).sort((a,b) => b[1] - a[1]).slice(0,2).map(([word]) => word)
}

export function useGuide(initial: GuideState | undefined, status: Ref<Status | undefined>,
  input: Ref<HTMLInputElement | undefined>, notice: Ref<string>, clear: () => void) {
  const step = ref<Step | 0>(0)
  const collapsed = ref(false)
  const busy = ref(false)
  const error = ref('')
  const paths = ref<string[]>([])
  const name = ref('')
  const words = ref<string[]>([])
  const sample = computed(() => status.value?.roots.some(root => root.sample))
  let saving = Promise.resolve()
  let initialized = false

  function persist(value: GuideState) {
    saving = saving.then(async () => {
      try { await backend.saveSettings({ guide: value }) }
      catch { notice.value = t.saveFailed }
    })
  }

  function focusTarget(previous: number) {
    void nextTick(() => {
      const target = previous === 4 ? 'open' : previous === 3 ? 'next' : 'search'
      const control = document.querySelector<HTMLButtonElement>('[data-guide="' + target + '"]:not(:disabled)')
      const element = control ?? input.value
      element?.focus()
    })
  }

  function send(action: Action) {
    const previous = step.value
    const next = transition(previous, action)
    if (previous === next && action !== 'restart') return
    step.value = next
    collapsed.value = false
    paths.value = []
    error.value = ''
    if (next) persist({ step: next, finished: false })
    else if (previous) {
      persist({ step: previous, finished: true })
      focusTarget(previous)
    }
  }

  watch(status, value => {
    if (!value) return
    if (!initialized) {
      initialized = true
      if (initial?.finished || (!initial && value.projects.length)) return
      step.value = value.projectId == null ? 1 : initial?.step ?? 1
      if (!initial) persist({ step: 1, finished: false })
    } else if (step.value > 1 && value.projectId == null) send('restart')
  })

  watch([step, status], async ([current, value], _, onCleanup) => {
    words.value = []
    if (current < 2 || !value) return
    if (sample.value) { words.value = ['高温 电解液']; return }
    if (!value.indexed) return
    let cancelled = false
    onCleanup(() => { cancelled = true })
    try {
      const files = await backend.catalog(value.generation, false, 0)
      if (!cancelled) words.value = suggestions(files.map(file => file.name))
    } catch { /* 快照切换后会按新一代文件清单重试。 */ }
  })

  async function choose() {
    busy.value = true
    error.value = ''
    try {
      const selected = await backend.choose(t.own)
      if (!selected.length || !step.value) return
      paths.value = selected
      const base = selected[0].split(/[\\/]/).filter(Boolean).at(-1) || t.files
      name.value = base
      let i = 1
      while (status.value?.projects.some(p => p.name === name.value)) name.value = base + ' ' + ++i
    } catch { error.value = t.chooseFailed }
    finally { busy.value = false }
  }

  async function create(useSample: boolean) {
    if (busy.value) return
    busy.value = true
    error.value = ''
    try {
      if (useSample) await backend.guideSamples(t.samples)
      else await backend.changeProject({ action: 'save', id: null, name: name.value.trim(), paths: paths.value })
      if (!step.value) return
      clear()
      if (step.value !== 1) send('restart')
      send('created')
    } catch { error.value = t.createFailed }
    finally { busy.value = false }
  }

  return reactive({ step, collapsed, busy, error, paths, name, words, choose, create, send, focusTarget })
}
