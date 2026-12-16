// SPDX-License-Identifier: AGPL-3.0-only
import { onScopeDispose, reactive, ref, shallowRef, watch } from 'vue'
import { backend, type Hit, type Status } from './backend'

export function useSearch() {
  const status = shallowRef<Status>()
  const query = ref('')
  const composing = ref(false)
  const options = reactive({ regex: false, word: false, caseSensitive: false, nameOnly: false })
  const hits = shallowRef<Hit[]>([])
  const elapsed = ref<number>()
  const problem = ref('')
  const pending = ref(false)
  const selected = ref(0)
  let sequence = 0
  let timer: ReturnType<typeof setTimeout>

  function cancel() {
    clearTimeout(timer)
    sequence++
    pending.value = false
  }

  function schedule() {
    cancel()
    if (composing.value) return
    const text = options.regex ? query.value : query.value.trim()
    selected.value = 0
    hits.value = []
    elapsed.value = undefined
    problem.value = ''
    if (!text || !status.value || (!status.value.indexed && !status.value.failed.length)) return
    const queryId = sequence
    pending.value = true
    timer = setTimeout(async () => {
      try {
        await backend.search({ ...options, text, queryId }, message => {
          if (sequence !== queryId) return
          if (message.event === 'batch') hits.value = [...hits.value, ...message.data.hits]
          else {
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
  return { status, query, composing, options, hits, elapsed, problem, pending, selected }
}
