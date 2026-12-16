// SPDX-License-Identifier: AGPL-3.0-only
import { computed, onScopeDispose, reactive, ref, shallowReactive, shallowRef, triggerRef, watch } from 'vue'
import { backend, type Hit, type Snippet, type SortOrder, type Status } from './backend'
import { compileFilters, emptyFilters, filterLabels } from './filters'
import { naturalText, searchText as t } from './messages'

export function useSearch() {
  const status = shallowRef<Status>()
  const query = ref('')
  const composing = ref(false)
  const filters = shallowRef(emptyFilters())
  const labels = computed(() => filterLabels(filters.value, status.value?.roots ?? []))
  watch(status, (value, previous) => {
    const roots = previous?.projectId !== value?.projectId
      ? [] : filters.value.roots.filter(id => value?.roots.some(root => root.id === id))
    if (roots.length !== filters.value.roots.length) filters.value = { ...filters.value, roots }
  }, { flush: 'sync' })
  const options = reactive({ regex: false, word: false, caseSensitive: false, nameOnly: false })
  const interpreting = ref(false)
  const fallback = ref('')
  const previous = shallowRef<{ question: string, filters: typeof filters.value, options: typeof options }>()
  let turn = 0
  watch([query, options, filters, composing, () => status.value?.projectId], () => {
    turn++
    interpreting.value = false
    previous.value = undefined
    fallback.value = ''
  }, { flush: 'sync' })

  async function interpret() {
    const question = query.value.trim()
    if (interpreting.value || composing.value || !question || !status.value) return
    const saved = { question: query.value, filters: filters.value, options: { ...options } }
    const current = ++turn
    const now = new Date()
    const pad = (n: number) => String(n).padStart(2, '0')
    const today = [now.getFullYear(), pad(now.getMonth() + 1), pad(now.getDate())].join('-')
    interpreting.value = true
    fallback.value = ''
    try {
      const plan = await backend.interpret(question, today)
      if (turn !== current) return
      const next = { ...filters.value }
      if (plan.exts.length) { next.types = plan.exts.join(' '); next.noExtension = false }
      if (plan.mtimeFrom || plan.mtimeTo) { next.since = plan.mtimeFrom ?? ''; next.until = plan.mtimeTo ?? '' }
      interpreting.value = false
      Object.assign(options, { regex: false, word: false, caseSensitive: false, nameOnly: plan.nameOnly })
      filters.value = next
      query.value = plan.text
      previous.value = saved
    } catch (e) {
      if (turn !== current) return
      interpreting.value = false
      options.regex = false
      fallback.value = (typeof e === 'string' ? e : naturalText.failed) + '，' + naturalText.fallback
      schedule()
    }
  }
  function undoInterpret() {
    const saved = previous.value
    if (!saved) return
    previous.value = undefined
    Object.assign(options, saved.options)
    filters.value = saved.filters
    query.value = saved.question
  }

  const hits = shallowRef<Hit[]>([])
  const order = shallowRef<SortOrder>({ sort: 'default', desc: true })
  const sorting = ref(false)
  const bestScore = ref(0)
  const elapsed = ref<number>()
  const problem = ref('')
  const pending = ref(false)
  const candidates = ref<number>()
  const verified = ref(0)
  const position = ref(0)
  let chosen = false
  const selected = computed({
    get: () => position.value,
    set: (i: number) => { position.value = i; chosen = true },
  })
  // 窗口重新加载时仍能区分后台尚未结束的旧请求。
  let sequence = Date.now() * 1000
  const issued = ref<number>()
  const snippets = shallowReactive(new Map<number, Snippet>())
  let visible: number[] = []
  let loading = false
  let timer: ReturnType<typeof setTimeout>

  // 仅给两个普通词用 .* 连接的表达式提供建议，避免改写转义、分组或已有的模式开关。
  const crossLine = computed(() => {
    if (!options.regex || options.nameOnly || composing.value || elapsed.value == null || hits.value.length) return
    const pair = /^([\p{L}\p{M}\p{N}_-]+)\.\*([\p{L}\p{M}\p{N}_-]+)$/u.exec(query.value)
    if (!pair) return
    const [, left, right] = pair
    const ordered = '(?s)' + query.value
    return { ordered, either: left === right ? '' : ordered + '|' + right + '.*' + left }
  })

  // 只保留一组在途请求。快速滚动时直接跳到最后一屏。
  async function loadVisible(ids: number[]) {
    visible = ids
    if (loading || issued.value == null) return
    const missing = ids.filter(id => !snippets.has(id))
    if (!missing.length) return
    const queryId = issued.value
    loading = true
    try {
      const batch = await backend.snippets(queryId, missing)
      if (sequence !== queryId) return
      for (const item of batch) snippets.set(item.fileId, item)
      if (snippets.size > 160) {
        const keep = new Set(visible)
        for (const id of snippets.keys()) if (!keep.has(id)) snippets.delete(id)
      }
    } catch {
      // 索引切换或旧查询被取消时，保留已收到的文件行。
    } finally {
      if (sequence === queryId) {
        loading = false
        if (visible !== ids) void loadVisible(visible)
      }
    }
  }

  // 批次只追加。完成时按编号一次重排，分数与最终编号一一对应。
  function applyOrder(ids: number[], scores?: number[]) {
    const current = chosen || !scores ? hits.value[selected.value]?.fileId : undefined
    const byId = new Map(hits.value.map(hit => [hit.fileId, hit]))
    const rows = ids.map((id, i) => {
      const hit = byId.get(id)
      if (!hit) throw new Error(t.stale)
      return scores ? { ...hit, score: scores[i] } : hit
    })
    hits.value = rows
    if (scores) bestScore.value = scores.reduce((best, score) => Math.max(best, score), 0)
    position.value = current == null ? 0 : Math.max(0, ids.indexOf(current))
  }

  async function reorder(next: SortOrder) {
    if (!status.value || pending.value || sorting.value || composing.value || !hits.value.length) return
    const queryId = sequence
    sorting.value = true
    problem.value = ''
    try {
      const ids = await backend.reorder(queryId, status.value.generation, next)
      if (sequence !== queryId) return
      applyOrder(ids)
      order.value = next
    } catch {
      if (sequence === queryId) problem.value = t.sortFailed
    } finally {
      if (sequence === queryId) sorting.value = false
    }
  }

  function cancel() {
    clearTimeout(timer)
    sequence++
    if (issued.value != null) void backend.cancel(issued.value).catch(() => {})
    issued.value = undefined
    visible = []
    loading = false
    snippets.clear()
    candidates.value = undefined
    verified.value = 0
    sorting.value = false
    pending.value = false
  }

  function schedule() {
    cancel()
    if (composing.value) return
    const text = options.regex ? query.value : query.value.trim()
    chosen = false
    position.value = 0
    bestScore.value = 0
    hits.value = []
    elapsed.value = undefined
    problem.value = ''
    if (!text || !status.value || (!status.value.indexed && !status.value.failed.length)) return
    const filter = compileFilters(filters.value)
    if (typeof filter === 'string') {
      problem.value = filter
      return
    }
    const queryId = sequence
    pending.value = true
    timer = setTimeout(async () => {
      try {
        issued.value = queryId
        await backend.search({ ...options, ...filter, ...order.value, text, queryId }, message => {
          if (sequence !== queryId || !pending.value) return
          if (message.event === 'started') {
            candidates.value = message.data.candidates
          } else if (message.event === 'batch') {
            verified.value = message.data.verified
            if (message.data.hits.length) {
              hits.value.push(...message.data.hits)
              triggerRef(hits)
            }
          } else if (message.event === 'failed') {
            cancel()
            hits.value = []
            problem.value = message.data.message
          } else {
            applyOrder(message.data.order, message.data.scores)
            elapsed.value = message.data.elapsedMs
            pending.value = false
          }
        })
      } catch (error) {
        if (sequence !== queryId) return
        cancel()
        hits.value = []
        problem.value = typeof error === 'string' ? error : t.searchFailed
      }
    }, 150)
  }

  watch([query, options, status, composing, filters], schedule, { flush: 'sync' })
  onScopeDispose(() => { turn++; cancel() })
  return {
    interpret, undoInterpret, previous, fallback, interpreting,
    status, query, composing, options, filters, labels, hits, elapsed, problem, pending, selected,
    issued, order, sorting, reorder, bestScore, crossLine, verified, candidates, snippets, loadVisible,
  }
}
