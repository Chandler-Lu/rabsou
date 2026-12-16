// SPDX-License-Identifier: AGPL-3.0-only
import { computed, onScopeDispose, reactive, ref, shallowRef, watch } from 'vue'
import { backend, type Hit, type SortOrder, type Status } from './backend'

export function useSearch() {
  const status = shallowRef<Status>()
  const query = ref('')
  const composing = ref(false)
  const options = reactive({ regex: false, word: false, caseSensitive: false, nameOnly: false })
  const hits = shallowRef<Hit[]>([])
  const order = shallowRef<SortOrder>({ sort: 'default', desc: true })
  const sorting = ref(false)
  const bestScore = ref(0)
  const elapsed = ref<number>()
  const problem = ref('')
  const pending = ref(false)
  const selected = ref(0)
  let sequence = 0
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

  // 批次只追加。完成时按编号一次重排，分数与最终编号一一对应。
  function applyOrder(ids: number[], scores?: number[]) {
    const current = hits.value[selected.value]?.fileId
    const byId = new Map(hits.value.map(hit => [hit.fileId, hit]))
    const rows = ids.map((id, i) => {
      const hit = byId.get(id)
      if (!hit) throw new Error('结果已更新')
      return scores ? { ...hit, score: scores[i] } : hit
    })
    hits.value = rows
    if (scores) bestScore.value = scores.reduce((best, score) => Math.max(best, score), 0)
    selected.value = current == null ? 0 : Math.max(0, ids.indexOf(current))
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
      if (sequence === queryId) problem.value = '排序失败，请重试'
    } finally {
      if (sequence === queryId) sorting.value = false
    }
  }

  function cancel() {
    clearTimeout(timer)
    sequence++
    sorting.value = false
    pending.value = false
  }

  function schedule() {
    cancel()
    if (composing.value) return
    const text = options.regex ? query.value : query.value.trim()
    selected.value = 0
    bestScore.value = 0
    hits.value = []
    elapsed.value = undefined
    problem.value = ''
    if (!text || !status.value || (!status.value.indexed && !status.value.failed.length)) return
    const queryId = sequence
    pending.value = true
    timer = setTimeout(async () => {
      try {
        await backend.search({ ...options, ...order.value, text, queryId }, message => {
          if (sequence !== queryId) return
          if (message.event === 'batch') hits.value = [...hits.value, ...message.data.hits]
          else {
            applyOrder(message.data.order, message.data.scores)
            elapsed.value = message.data.elapsedMs
            pending.value = false
          }
        })
      } catch (error) {
        if (sequence !== queryId) return
        hits.value = []
        pending.value = false
        problem.value = typeof error === 'string' ? error : '搜索失败，请重试'
      }
    }, 150)
  }

  watch([query, options, status, composing], schedule, { flush: 'sync' })
  onScopeDispose(cancel)
  return { status, query, composing, options, hits, elapsed, problem, pending, selected, order, sorting, reorder, bestScore, crossLine }
}
