// SPDX-License-Identifier: AGPL-3.0-only
import { computed, ref, shallowRef, watch, type Ref } from 'vue'
import { backend, type ModelKind, type Models } from './backend'
import { modelText as t } from './messages'

export function useModelSelection(opened: Ref<boolean>, tab: Ref<ModelKind | 'chat'>) {
  const catalog = shallowRef<Models>()
  const error = ref('')
  // undefined 保留原选择，null 切回接口向量模型。
  const edits = ref<Partial<Record<ModelKind, string | null>>>({})
  const options = computed(() => (catalog.value?.models ?? []).filter(m => m.kind === tab.value).map(m => {
    const label = [m.name]
    if (m.kind === 'ocr') {
      label.push(m.source === 'builtin' ? (m.id === 'medium' ? t.high : t.light) : t.sources[m.source])
    }
    if (m.state !== 'ready') label.push(t.states[m.state])
    return { ...m, label: label.join(' · '), disabled: m.state !== 'ready' && m.state !== 'changed' }
  }))
  const embedding = computed(() => edits.value.embedding === undefined ? catalog.value?.embedding : edits.value.embedding)
  const selection = computed(() => tab.value === 'ocr' ? edits.value.ocr ?? catalog.value?.ocr : embedding.value)
  const selected = computed(() => options.value.find(m => m.id === selection.value))
  const embeddingChanged = computed(() => edits.value.embedding !== undefined)

  watch([opened, tab], async ([open, kind], _, cleanup) => {
    if (!open) {
      catalog.value = undefined
      edits.value = {}
      error.value = ''
      return
    }
    if (kind === 'chat' || catalog.value) return
    let stale = false
    cleanup(() => { stale = true })
    error.value = ''
    try {
      const data = await backend.models()
      if (!stale) catalog.value = data
    } catch (e) {
      if (!stale) error.value = typeof e === 'string' ? e : t.error
    }
  })

  function choose(kind: ModelKind, id: string | null) {
    const model = options.value.find(m => m.id === id && m.kind === kind)
    if (id === null ? kind !== 'embedding' : !model || model.disabled) return
    if (id === catalog.value?.[kind] && model?.state !== 'changed') delete edits.value[kind]
    else edits.value[kind] = id
  }

  async function saveModels() {
    for (const kind of ['ocr', 'embedding'] as const) {
      const id = edits.value[kind]
      if (id === undefined) continue
      catalog.value = await backend.setModel(kind, id)
      delete edits.value[kind]
    }
  }

  return { catalog, error, options, edits, selection, selected, embedding, embeddingChanged, choose, saveModels }
}
