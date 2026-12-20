// SPDX-License-Identifier: AGPL-3.0-only
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch, type Ref } from 'vue'
import { backend, searchPreferences, type HistoryRecord, type ParseProgress, type Status, type Temporary } from './backend'
import { emptyFilters } from './filters'
import { toolsText as t, folderText } from './messages'
import type { useSearch } from './search'
import type SearchLibrary from './SearchLibrary.vue'
import type SearchDialog from './SearchDialog.vue'
import type ProjectDialog from './ProjectDialog.vue'

export function useWorkspace(search: ReturnType<typeof useSearch>, input: Ref<HTMLInputElement | undefined>,
  projects: Ref<InstanceType<typeof ProjectDialog> | undefined>, notice: Ref<string>) {
  const { query, options, status, within, layerCounts, filters, adhoc, restore, hits, pending, approximating } = search
  const library = ref<InstanceType<typeof SearchLibrary>>()
  const tools = ref<InstanceType<typeof SearchDialog>>()
  const wide = ref(typeof window !== 'undefined' && window.innerWidth > 1100)
  const manual = ref<boolean>()
  const expanded = computed(() => manual.value ?? (wide.value && searchPreferences.facets))
  const temporary = shallowRef<Temporary>()
  const parsing = shallowRef<ParseProgress>()
  const reading = ref(false)
  const dragging = ref(false)
  let defaults = { approximate: false, synonyms: false }
  let project: Status | undefined
  let switching: HistoryRecord | undefined
  let turn = 0
  const focus = () => input.value?.focus()
  function reset() {
    query.value = ''
    filters.value = emptyFilters()
    within.value = []
    layerCounts.value = []
  }
  function apply(row: HistoryRecord) {
    const count = restore(row.spec)
    if (count) notice.value = t.ignored.replace('{n}', String(count))
    focus()
  }
  function publish(next: Status) {
    project = next
    if (adhoc.value) return
    if (next.projectId !== status.value?.projectId && within.value.length) reset()
    status.value = next
    if (switching && switching.projectId === next.projectId) {
      apply(switching)
      switching = undefined
    }
  }
  async function replay(row: HistoryRecord) {
    if (row.projectId !== status.value?.projectId) {
      if (status.value?.projects.some(p => p.id === row.projectId)) {
        switching = row
        try { await backend.changeProject({ action: 'select', id: row.projectId }) }
        catch (e) { switching = undefined; notice.value = String(e) }
        return
      }
      notice.value = t.missing
    }
    apply(row)
  }
  async function enter(path?: string) {
    if (reading.value || temporary.value) return
    reading.value = true
    try {
      if (!path) {
        const paths = await backend.choose(t.temp)
        if (!paths.length) return
        if (paths.length !== 1) { notice.value = folderText.single; return }
        path = paths[0]
      }
      const id = ++turn
      parsing.value = undefined
      const temp = await backend.adhocOpen(path, p => { if (turn === id) parsing.value = p })
      reset()
      defaults = { approximate: searchPreferences.approximate, synonyms: searchPreferences.synonyms }
      temporary.value = temp
      adhoc.value = temp.session
      status.value = temp.status
      focus()
    } catch (e) { notice.value = String(e) }
    finally { reading.value = false }
  }
  async function exit(convert = false) {
    if (!temporary.value || reading.value) return
    reading.value = true
    const path = temporary.value.status.roots[0].path
    try {
      await backend.adhocClose(temporary.value.session)
      turn++
      reset()
      adhoc.value = temporary.value = parsing.value = undefined
      Object.assign(searchPreferences, defaults)
      status.value = project
      await nextTick()
      if (convert) projects.value?.show('new', path)
      else focus()
    } catch (e) { notice.value = String(e) }
    finally { reading.value = false }
  }
  function drop(event: Event) {
    const data = (event as CustomEvent).detail
    dragging.value = !!data?.enter && !document.querySelector('dialog[open]') && !temporary.value
    if (!data?.path) return
    if (!data.folder) tools.value?.check(data.path)
    else if (!document.querySelector('dialog[open]')) void enter(data.path)
  }
  function resize() { wide.value = window.innerWidth > 1100 }
  watch(() => searchPreferences.facets, () => { manual.value = undefined })
  onMounted(() => { window.addEventListener('resize', resize); window.addEventListener('rabsou-drop',drop) })
  onUnmounted(() => {
    window.removeEventListener('resize',resize)
    window.removeEventListener('rabsou-drop',drop)
    if (temporary.value) void backend.adhocClose(temporary.value.session)
  })
  async function changeOption(key: 'approximate' | 'synonyms') {
    if (options.regex) return
    searchPreferences[key] = !searchPreferences[key]
    if (adhoc.value) return
    try { await backend.saveSettings({ search: { ...searchPreferences } }) }
    catch (e) { notice.value = String(e) }
  }
  function layerLabel(index: number) {
    const n = layerCounts.value[index]
    return (n == null ? t.parent : t.inside.replace('{n}', String(n))).replace('{q}', () => within.value[index].text)
  }
  function refine() { if (!approximating.value) search.narrow(); focus() }
  function pop(index?: number) { search.back(index); focus() }
  function toggle() { manual.value = !expanded.value }
  function output() {
    if (!pending.value && !approximating.value && hits.value.length) tools.value?.show('export')
  }
  function shortcut(e: KeyboardEvent) {
    if (e.target === input.value && library.value?.key(e)) return true
    if (!e.metaKey && !e.ctrlKey) return false
    const key = e.key.toLowerCase()
    if (key === 's' && !e.shiftKey) library.value?.edit()
    else if (!e.shiftKey) return false
    else if (key === 'f') refine()
    else if (key === 'backspace') pop()
    else if (key === 'e') output()
    else if (key === 'd') toggle()
    else return false
    return true
  }
  return { library, tools, expanded, temporary, parsing, reading, dragging, enter, exit, replay, publish,
    changeOption, layerLabel, refine, pop, toggle, output, handleShortcut: shortcut }
}
