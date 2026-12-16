// SPDX-License-Identifier: AGPL-3.0-only
import { computed, onScopeDispose, ref, watch, type Ref } from 'vue'
import type { Hit } from './backend'

// 固定行高使摘要返回前后可见范围不变。上下各多挂载两行，但只给可见行请求摘要。
export function useResultWindow(hits: Ref<Hit[]>, selected: Ref<number>, load: (ids: number[]) => void) {
  const viewport = ref<HTMLElement>()
  const height = ref(0)
  const top = ref(0)
  const rowHeight = 94

  function measure() {
    height.value = viewport.value?.clientHeight ?? 0
    top.value = viewport.value?.scrollTop ?? 0
  }

  watch(viewport, (element, _, cleanup) => {
    measure()
    if (!element) return
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    cleanup(() => observer.disconnect())
  }, { flush: 'post' })

  const first = computed(() => Math.max(0, Math.floor(top.value / rowHeight)))
  const end = computed(() => Math.ceil((top.value + height.value) / rowHeight))
  const windowRows = computed(() => {
    const start = Math.max(0, first.value - 2)
    const items = hits.value.slice(start, end.value + 2)
    return {
      start, items, before: start * rowHeight,
      after: Math.max(0, hits.value.length - start - items.length) * rowHeight,
    }
  })
  // 最终排序可能同时移动选中项和滚动位置，只请求这一帧真正显示的行。
  let frame = 0
  watch(() => hits.value.slice(first.value, end.value).map(row => row.fileId), (ids, previous) => {
    if (ids.length === previous.length && ids.every((id, i) => id === previous[i])) return
    cancelAnimationFrame(frame)
    frame = requestAnimationFrame(() => load(ids))
  }, { flush: 'post' })
  onScopeDispose(() => { if (frame) cancelAnimationFrame(frame) })

  function reveal() {
    const el = viewport.value
    if (!el) return
    const y = selected.value * rowHeight
    if (y < el.scrollTop) el.scrollTop = y
    else if (y + rowHeight > el.scrollTop + el.clientHeight) el.scrollTop = y + rowHeight - el.clientHeight
    measure()
  }
  watch(selected, reveal, { flush: 'post' })
  return { viewport, windowRows, measure, reveal, rowHeight }
}
