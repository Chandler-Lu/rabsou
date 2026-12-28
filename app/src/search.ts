// SPDX-License-Identifier: AGPL-3.0-only
import { computed, onScopeDispose, reactive, ref, shallowReactive, shallowRef, triggerRef, watch } from 'vue'
import { backend, searchPreferences, type SearchSpec, type Facets, type Hit, type Snippet, type SortOrder, type Status } from './backend'
import { applyPlan, localDay } from './answers'
import { compileFilters, emptyFilters, filterLabels } from './filters'
import { feedback } from './locales/feedback'
import { locale, naturalText, searchText as t } from './messages'

export function useSearch() {
  const adhoc = ref<number>()
  const guiding = ref(false)
  const within = shallowRef<SearchSpec[]>([])
  const layerCounts = shallowRef<number[]>([])
  const status = shallowRef<Status>()
  const query = ref('')
  const composing = ref(false)
  const filters = shallowRef(emptyFilters())
  const labels = computed(() => filterLabels(filters.value, status.value?.roots ?? []))
  watch(status, (value, previous) => {
    const roots = previous?.projectId !== value?.projectId
      ? [] : filters.value.roots.filter(id => value?.roots.some(root => root.id === id))
    const folders = previous?.projectId === value?.projectId
      ? filters.value.folders.filter(f => value?.roots.some(root => root.id === f.rootId)) : []
    if (roots.length !== filters.value.roots.length || folders.length !== filters.value.folders.length)
      filters.value = { ...filters.value, roots, folders }
  }, { flush: 'sync' })
  const options = reactive({ regex: false, word: false, caseSensitive: false, nameOnly: false })
  const interpreting = ref(false)
  const reason = ref<string>()
  const fallback = computed(() => {
    if (reason.value === undefined) return ''
    const message = feedback(reason.value) || naturalText.failed
    return message + (locale.value === 'zh-CN' ? '，' : ' ') + naturalText.fallback
  })
  function dismissFallback() { reason.value = undefined }
  const previous = shallowRef<{ question: string, filters: typeof filters.value, options: typeof options }>()
  const expansion = ref<'checking' | 'updated' | 'unchanged'>()
  const expansionNote = computed(() => expansion.value ? naturalText[expansion.value] : '')
  let probe: string | undefined
  let turn = 0
  function resetInterpretation() {
    turn++
    probe = undefined
    expansion.value = undefined
    interpreting.value = false
    previous.value = undefined
    dismissFallback()
  }
  watch([query, options, filters, composing], resetInterpretation, { flush: 'sync' })
  // 单独比较项目编号。同一项目发布新索引时只重跑本地检索，保留在途的模型回复和撤销记录。
  watch(() => status.value?.projectId, resetInterpretation, { flush: 'sync' })

  async function interpret() {
    // 重新点击时仍从用户的问题开始，避免把本机提取的别名当成新问题发送。
    const saved = previous.value ?? { question: query.value, filters: filters.value, options: { ...options } }
    const question = saved.question.trim()
    if (interpreting.value || composing.value || !question || !status.value) return
    const current = ++turn
    const today = localDay()
    interpreting.value = true
    dismissFallback()
    try {
      const plan = await backend.interpret(question, today, true)
      if (turn !== current) return
      const next = applyPlan(filters.value, plan)
      // 输入缩写后已经在查同一组条件，直接复用这次结果，避免重复查库。
      const reuse = plan.probe && plan.text === query.value.trim() && !options.regex && !options.word
        && !options.caseSensitive && (!plan.nameOnly || options.nameOnly)
        && !plan.exts.length && !plan.mtimeFrom && !plan.mtimeTo
        && (pending.value || elapsed.value != null)
      interpreting.value = false
      Object.assign(options, { regex: false, word: false, caseSensitive: false, nameOnly: saved.options.nameOnly || plan.nameOnly })
      if (!reuse) {
        filters.value = next
        query.value = plan.text
      }
      previous.value = saved
      // 只接续本次主动转换触发的检索，编辑、撤销或切换项目都会取消。
      if ((reuse || pending.value) && plan.probe && plan.text.split(' ', 1)[0] === plan.probe) {
        probe = plan.probe
        interpreting.value = true
        expansion.value = 'checking'
        if (!pending.value) await expandCurrent(sequence)
      }
    } catch (e) {
      if (turn !== current) return
      interpreting.value = false
      options.regex = false
      reason.value = typeof e === 'string' ? e : ''
      schedule()
    }
  }
  async function expandCurrent(queryId: number) {
    const term = probe
    if (!term) return
    probe = undefined
    const current = turn
    const saved = previous.value
    const text = query.value.trim()
    // 零命中也要在本机核对拼音首字母，原词正文片段的外发由后端单独判断。
    const aliases = await backend.expandTerm(queryId).catch(() => [])
    if (current !== turn || sequence !== queryId) return
    interpreting.value = false
    if (!aliases.length) {
      expansion.value = 'unchanged'
      return
    }
    query.value = [term, ...aliases].join(' OR ') + text.slice(term.length)
    previous.value = saved
    expansion.value = 'updated'
  }

  function undoInterpret() {
    const saved = previous.value
    if (!saved) return
    // 复用首轮命中时原词和筛选尚未变化，撤销也必须让在途的核对作废。
    const checking = expansion.value === 'checking'
    resetInterpretation()
    Object.assign(options, saved.options)
    filters.value = saved.filters
    query.value = saved.question
    if (checking) schedule()
  }

  const hits = shallowRef<Hit[]>([])
  const order = shallowRef<SortOrder>({ sort: 'score', desc: true })
  const sorting = ref(false)
  const bestScore = ref(0)
  const elapsed = ref<number>()
  const problem = ref('')
  const approxBest = ref(0)
  const approximating = ref(false)
  const exactCount = ref(0)
  const facets = shallowRef<Facets>()
  const limited = ref(false)
  const pending = ref(false)
  const candidates = ref<number>()
  const verified = ref(0)
  const ranked = ref(0)
  const matched = ref(0)
  const knownTotal = ref<number>()
  const position = ref(0)
  let chosen = false
  const selected = computed({
    get: () => position.value,
    set: (i: number) => { position.value = i; chosen = true },
  })
  // 窗口重新加载时仍能区分后台尚未结束的旧请求。
  let sequence = Date.now() * 1000
  const issued = ref<number>()
  // 已发出的请求和画面所属请求独立。只有首批可见数据到达才交接。
  const shown = ref<number>()
  const stale = ref(false)
  const dimmed = ref(false)
  let dimTimer: ReturnType<typeof setTimeout>
  let origin: { project: Status['projectId'], generation: number, session?: number } | undefined

  function clearDisplay() {
    clearTimeout(dimTimer)
    stale.value = dimmed.value = false
    shown.value = undefined
    snippets.clear()
    hits.value = []
    position.value = 0
    facets.value = undefined
    approxBest.value = bestScore.value = exactCount.value = 0
    origin = undefined
  }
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
    if (stale.value || loading || issued.value == null) return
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

  // 首屏排定时按编号取出稳定的行，已收到的其他命中暂时排在后面。
  function applyOrder(ids: number[], scores?: number[], buffered?: Hit[]) {
    const current = chosen || !scores ? hits.value[selected.value]?.fileId : undefined
    const byId = new Map<number, Hit>()
    for (const hit of buffered ?? hits.value) byId.set(hit.fileId, hit)
    const rows = ids.map((id, i) => {
      const hit = byId.get(id)
      if (!hit) throw new Error(t.stale)
      if (buffered) byId.delete(id)
      return scores ? { ...hit, score: scores[i] } : hit
    })
    if (buffered) for (const hit of byId.values()) rows.push(hit)
    hits.value = rows
    if (scores) bestScore.value = scores.reduce((best, score) => Math.max(best, score), 0)
    position.value = current == null ? 0 : Math.max(0, ids.indexOf(current))
  }

  async function reorder(next: SortOrder) {
    if (stale.value || !status.value || pending.value || approximating.value || sorting.value || composing.value || !hits.value.length) return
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

  const currentSpec = shallowRef<SearchSpec>()
  let historyTimer: ReturnType<typeof setTimeout>
  let interacted = false
  let recorded = false

  function remember() {
    if (stale.value) return
    interacted = true
    if (guiding.value || adhoc.value || !searchPreferences.history || recorded || !currentSpec.value || !status.value || pending.value) return
    recorded = true
    clearTimeout(historyTimer)
    void backend.historyRecord(currentSpec.value, exactCount.value, status.value.generation).catch(() => {})
  }

  function cancel(preserve = false) {
    clearTimeout(historyTimer)
    currentSpec.value = undefined
    recorded = interacted = false
    // 索引刷新时禁止自动重发片段，也不能让按钮一直停在等待状态。
    if (expansion.value === 'checking') {
      probe = undefined
      interpreting.value = false
      expansion.value = 'unchanged'
    }
    clearTimeout(timer)
    sequence++
    if (issued.value != null) void backend.cancel(issued.value).catch(() => {})
    issued.value = undefined
    visible = []
    loading = false
    if (!preserve) clearDisplay()
    else if (!stale.value) {
      stale.value = true
      dimTimer = setTimeout(() => { dimmed.value = true }, 200)
    }
    candidates.value = undefined
    approximating.value = false
    limited.value = false
    verified.value = ranked.value = matched.value = 0
    knownTotal.value = undefined
    sorting.value = false
    pending.value = false
  }

  function schedule() {
    const text = options.regex ? query.value : query.value.trim()
    const snapshot = status.value
    const available = !!snapshot && !!(snapshot.indexed || snapshot.failed.length)
    cancel(!!text && available && !!hits.value.length && !!origin && origin.project === snapshot.projectId
      && origin.generation === snapshot.generation && origin.session === adhoc.value)
    chosen = false
    elapsed.value = undefined
    problem.value = ''
    if (composing.value || !text || !available) return
    const filter = compileFilters(filters.value)
    if (typeof filter === 'string') {
      clearDisplay()
      problem.value = filter
      return
    }
    const queryId = sequence
    pending.value = true
    timer = setTimeout(async () => {
      try {
        issued.value = queryId
        const spec: SearchSpec = { ...options, filter, text, hideSimilar: filters.value.hideSimilar, within: within.value, approximate: searchPreferences.approximate, synonyms: searchPreferences.synonyms }
        let buffered: Hit[] | undefined
        let nextFacets: Facets | undefined
        function present() {
          if (shown.value === queryId) return
          clearDisplay()
          origin = { project: snapshot!.projectId, generation: snapshot!.generation, session: adhoc.value }
          facets.value = nextFacets
          shown.value = queryId
        }
        await backend.search({ ...spec, ...order.value, queryId, adhoc: adhoc.value }, message => {
          if (sequence !== queryId) return
          if (approximating.value) {
            if (message.event === 'approx') {
              hits.value.push(...message.data.hits)
              triggerRef(hits)
            } else if (message.event === 'approxDone') {
              const exact = hits.value.slice(0, exactCount.value)
              applyOrder([...exact.map(hit => hit.fileId), ...message.data.order], [...exact.map(hit => hit.score), ...message.data.scores])
              bestScore.value = exact.reduce((best, hit) => Math.max(best, hit.score), 0)
              approxBest.value = message.data.scores.reduce((best, score) => Math.max(best, score), 0)
              if (facets.value) facets.value = { ...facets.value, approx: message.data.total }
              approximating.value = false
            } else if (message.event === 'failed') {
              hits.value = hits.value.slice(0, exactCount.value)
              approximating.value = false
              problem.value = message.data.message
            }
            return
          }
          if (!pending.value) return
          if (message.event === 'started') {
            limited.value = !!message.data.limited
            candidates.value = message.data.candidates
            if (message.data.ranking) buffered = []
          } else if (message.event === 'ranked') {
            const { order, scores, total } = message.data
            present()
            applyOrder(order, scores, buffered ?? hits.value)
            buffered = undefined
            verified.value = message.data.verified
            ranked.value = order.length
            matched.value = hits.value.length
            knownTotal.value = total ?? undefined
            currentSpec.value = spec
          } else if (message.event === 'counting') {
            verified.value = message.data.verified
            matched.value = message.data.matched
          } else if (message.event === 'batch') {
            if (!ranked.value) verified.value = message.data.verified
            if (buffered) buffered.push(...message.data.hits)
            else if (message.data.hits.length) {
              present()
              hits.value.push(...message.data.hits)
              triggerRef(hits)
            }
          } else if (message.event === 'facets') {
            nextFacets = message.data
            if (shown.value === queryId) facets.value = nextFacets
          } else if (message.event === 'failed') {
            cancel()
            problem.value = message.data.message
          } else if (message.event === 'done') {
            present()
            if (buffered) hits.value = buffered
            applyOrder(message.data.order, message.data.scores)
            ranked.value = 0
            knownTotal.value = undefined
            elapsed.value = message.data.elapsedMs
            pending.value = false
            exactCount.value = message.data.total
            approximating.value = [spec, ...spec.within].some(layer => !layer.regex && layer.approximate)
            currentSpec.value = spec
            if (interacted) remember()
            else if (!guiding.value && !adhoc.value && searchPreferences.history) historyTimer = setTimeout(remember, 3000)
            if (probe) void expandCurrent(queryId)
          }
        })
      } catch (error) {
        if (sequence !== queryId) return
        cancel()
        problem.value = typeof error === 'string' ? error : t.searchFailed
      }
    }, 150)
  }

  function restore(spec: SearchSpec, counts: number[] = []) {
    const valid = new Set(status.value?.roots.map(r => r.id))
    let missing = 0
    function clean(layer: SearchSpec): SearchSpec {
      const f = layer.filter
      const rootIds = f.rootIds.filter(id => valid.has(id))
      const folders = (f.folders ?? []).filter(item => valid.has(item.rootId))
      missing += f.rootIds.length - rootIds.length + (f.folders?.length ?? 0) - folders.length
      return { ...layer, filter: { ...f, rootIds, folders }, within: [] }
    }
    within.value = spec.within.map(clean)
    layerCounts.value = counts
    const { regex, word, nameOnly, caseSensitive, filter } = clean(spec)
    const day = (n?: number) => n == null ? '' : localDay(new Date(n))
    filters.value = { ...emptyFilters(), hideSimilar: !!spec.hideSimilar, roots: filter.rootIds, folders: filter.folders,
      types: filter.exts.filter(Boolean).join(', '), noExtension: filter.exts.includes(''),
      since: day(filter.mtimeFrom), until: day(filter.mtimeTo), unit: 'B',
      min: String(filter.sizeMin ?? ''), max: String(filter.sizeMax ?? '') }
    Object.assign(options, { regex, word, nameOnly, caseSensitive })
    Object.assign(searchPreferences, { approximate: spec.approximate, synonyms: spec.synonyms })
    query.value = spec.text
    return missing
  }

  function narrow() {
    const current = currentSpec.value
    if (!current || !hits.value.length || within.value.length >= 4) return
    remember()
    layerCounts.value = [...layerCounts.value, hits.value.length]
    within.value = [...within.value, { ...current, within: [] }]
    query.value = ''
    filters.value = { ...emptyFilters(), hideSimilar: filters.value.hideSimilar }
    Object.assign(options, { regex: false, word: false, nameOnly: false, caseSensitive: false })
  }

  function back(index = within.value.length - 1) {
    const layer = within.value[index]
    if (layer) restore({ ...layer, within: within.value.slice(0, index) }, layerCounts.value.slice(0,index))
  }

  watch([query, options, status, composing, filters, within, adhoc, () => searchPreferences.approximate, () => searchPreferences.synonyms, () => searchPreferences.nearDefault], schedule, { flush: 'sync' })
  onScopeDispose(() => { turn++; cancel() })
  return {
    shown, stale, dimmed, adhoc, guiding, within, layerCounts, restore, narrow, back, schedule,
    interpret, undoInterpret, previous, fallback, dismissFallback, interpreting, expansionNote,
    status, query, composing, options, filters, labels, hits, elapsed, problem, pending, selected,
    approxBest, approximating, exactCount, facets, limited, remember, currentSpec, issued, order, sorting, reorder, bestScore, crossLine, ranked, matched, knownTotal, verified, candidates, snippets, loadVisible,
  }
}
