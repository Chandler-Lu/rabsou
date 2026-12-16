// SPDX-License-Identifier: AGPL-3.0-only
import { useVirtualizer } from '@tanstack/vue-virtual'
import { computed, onScopeDispose, ref, watch, type Ref } from 'vue'
import type { Hit } from './backend'

export function useResultWindow(hits: Ref<Hit[]>, selected: Ref<number>, load: (ids: number[]) => void) {
  const viewport = ref<HTMLElement>()
  const rowHeight = 94
  const count = ref(hits.value.length)
  let resizeFrame = 0
  // 首批和最终排序立即生效。其余相邻批次合并到一帧，减少长列表的重复测量。
  watch(hits, (rows, previous) => {
    if (!count.value || rows !== previous) {
      if (resizeFrame) cancelAnimationFrame(resizeFrame)
      resizeFrame = 0
      count.value = rows.length
    } else if (!resizeFrame) {
      resizeFrame = requestAnimationFrame(() => {
        count.value = hits.value.length
        resizeFrame = 0
      })
    }
  }, { flush: 'sync' })

  const list = useVirtualizer<HTMLElement, HTMLButtonElement>(computed(() => ({
    count: count.value,
    enabled: !!viewport.value,
    getScrollElement: () => viewport.value ?? null,
    estimateSize: () => rowHeight,
    overscan: 5,
  })))
  const windowRows = computed(() => {
    const rows = list.value.getVirtualItems()
    const start = rows[0]?.index ?? 0
    return {
      start, items: hits.value.slice(start, start + rows.length),
      before: rows[0]?.start ?? 0,
      after: list.value.getTotalSize() - (rows.at(-1)?.end ?? 0),
    }
  })

  // 预先挂载的行只显示元数据。最终排序可能同时改变选中项和滚动位置。
  let frame = 0
  watch(() => {
    const range = list.value.calculateRange()
    return range ? hits.value.slice(range.startIndex, range.endIndex + 1).map(row => row.fileId) : []
  }, (ids, previous) => {
    if (ids.length === previous.length && ids.every((id, i) => id === previous[i])) return
    if (frame) cancelAnimationFrame(frame)
    frame = requestAnimationFrame(() => load(ids))
  }, { flush: 'post' })
  onScopeDispose(() => {
    if (frame) cancelAnimationFrame(frame)
    if (resizeFrame) cancelAnimationFrame(resizeFrame)
  })

  function reveal() {
    if (viewport.value && count.value) list.value.scrollToIndex(selected.value, { align: 'auto' })
  }
  watch(viewport, (element, _, cleanup) => {
    if (!element) return
    let height = element.clientHeight
    const observer = new ResizeObserver(() => {
      const top = selected.value * rowHeight - element.scrollTop
      // 窗口变矮时保留原本可见的选中项，不干扰已滚到其他位置的用户。
      if (element.clientHeight < height && top >= 0 && top < height && top + rowHeight > element.clientHeight) reveal()
      height = element.clientHeight
    })
    observer.observe(element)
    cleanup(() => observer.disconnect())
  }, { flush: 'post' })
  watch(selected, reveal, { flush: 'post' })
  return { viewport, windowRows, reveal, rowHeight }
}
