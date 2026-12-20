// SPDX-License-Identifier: AGPL-3.0-only
import type { FileFilter, Folder, FolderScope } from './backend'
import { filterText as t } from './messages'

export const units = { B: 1, KB: 1024, MB: 1024 ** 2, GB: 1024 ** 3 }
const variants = new Map([
  ['docm', 'docx'], ['dotx', 'docx'], ['dotm', 'docx'], ['wpt', 'wps'],
  ['xlsm', 'xlsx'], ['xltx', 'xlsx'], ['xltm', 'xlsx'], ['xlsb', 'xlsx'], ['ett', 'et'],
  ['pptm', 'pptx'], ['potx', 'pptx'], ['potm', 'pptx'], ['ppsx', 'pptx'], ['ppsm', 'pptx'], ['dpt', 'dps'],
])

const openDocuments = ['odt', 'ott', 'ods', 'ots', 'odp', 'otp']

export function isSpreadsheet(ext: string) {
  return formatFamily(ext) === 'xlsx' || ext === 'ods' || ext === 'ots'
}

// 仅供图标和预览复用，筛选始终传入原扩展名。
export function formatFamily(ext: string) {
  return variants.get(ext) ?? ext
}

export const formats = ['pdf', 'docx', 'xlsx', 'pptx', 'txt', 'md', 'doc', 'xls', 'ppt', 'wps', 'et', 'dps', 'ofd', 'html', 'rtf', 'eml', 'epub', ...variants.keys(), ...openDocuments, 'pages', 'numbers', 'key', 'heic', 'heif', 'hif', 'ipynb', 'xmind', 'mobi', 'azw', 'azw3', 'chm']
export type FilterGroup = 'roots' | 'types' | 'date' | 'size' | 'hideSimilar'

export function emptyFilters() {
  return {
    folders: [] as FolderScope[], roots: [] as number[], types: '', noExtension: false, hideSimilar: false, since: '', until: '',
    min: '', max: '', unit: 'MB' as keyof typeof units,
  }
}
export type Filters = ReturnType<typeof emptyFilters>

export function extensions(value: string) {
  const items = value.split(/[\s,，、;；]+/).filter(Boolean)
  return [...new Set(items.map(item => item.replace(/^\./, '').toLowerCase()))]
}

function day(value: string, last: boolean) {
  if (!value) return undefined
  const [year, month, date] = value.split('-').map(Number)
  const start = new Date(year, month - 1, date)
  if (year !== start.getFullYear() || month !== start.getMonth() + 1 || date !== start.getDate()) return NaN
  // 用本地日历的下一天处理夏令时，结束日期包含当天的最后一毫秒。
  return last ? new Date(year, month - 1, date + 1).getTime() - 1 : start.getTime()
}

function bytes(raw: string, scale: number, lower: boolean) {
  if (!raw.trim()) return undefined
  if (!/^(?:\d+(?:\.\d*)?|\.\d+)$/.test(raw.trim())) return NaN
  const value = Number(raw) * scale
  const result = lower ? Math.ceil(value) : Math.floor(value)
  return Number.isSafeInteger(result) ? result : NaN
}

export function compileFilters(draft: Filters): FileFilter | string {
  const exts = extensions(draft.types)
  if (exts.some(ext => !/^[a-z0-9_-]+$/.test(ext))) return t.invalidExt
  if (draft.noExtension) exts.push('')
  const mtimeFrom = day(draft.since, false)
  const mtimeTo = day(draft.until, true)
  if (Number.isNaN(mtimeFrom) || Number.isNaN(mtimeTo)) return t.invalidDate
  if (mtimeFrom != null && mtimeTo != null && mtimeFrom > mtimeTo) return t.dateOrder
  const sizeMin = bytes(draft.min, units[draft.unit], true)
  const sizeMax = bytes(draft.max, units[draft.unit], false)
  if (Number.isNaN(sizeMin) || Number.isNaN(sizeMax)) return t.invalidSize
  if (sizeMin != null && sizeMax != null && sizeMin > sizeMax) return t.sizeOrder
  return { folders: [...draft.folders], rootIds: [...draft.roots], exts, mtimeFrom, mtimeTo, sizeMin, sizeMax }
}

export function clearGroup(value: Filters, group: FilterGroup): Filters {
  switch (group) {
    case 'roots': return { ...value, roots: [], folders: [] }
    case 'types': return { ...value, types: '', noExtension: false }
    case 'hideSimilar': return { ...value, hideSimilar: false }
    case 'date': return { ...value, since: '', until: '' }
    case 'size': return { ...value, min: '', max: '' }
  }
}

export function folderLabels(roots: Folder[]) {
  const seen = new Set<string>()
  const duplicates = new Set<string>()
  for (const root of roots) {
    if (seen.has(root.label)) duplicates.add(root.label)
    seen.add(root.label)
  }
  return roots.map(root => ({
    id: root.id, label: duplicates.has(root.label) ? t.duplicate(root.label, root.id) : root.label,
  }))
}

export function filterLabels(f: Filters, roots: Folder[]) {
  const list: { group: FilterGroup, text: string }[] = []
  const names = folderLabels(roots).filter(root => f.roots.includes(root.id)).map(root => root.label)
  for (const scope of f.folders) names.push(scope.prefix)
  if (names.length) list.push({ group: 'roots', text: names.join(t.separator) })
  const types = extensions(f.types).map(ext => ext.toUpperCase())
  if (f.noExtension) types.push(t.noExtension)
  if (types.length) list.push({ group: 'types', text: types.join(t.separator) })
  if (f.since || f.until) list.push({
    group: 'date', text: f.since && f.until
      ? f.since === f.until ? f.since : f.since + ' – ' + f.until
      : f.since ? t.sinceLabel(f.since) : t.untilLabel(f.until),
  })
  if (f.min || f.max) list.push({
    group: 'size', text: (f.min && f.max ? f.min + ' – ' + f.max : f.min ? '≥ ' + f.min : '≤ ' + f.max) + ' ' + f.unit,
  })
  if (f.hideSimilar) list.push({ group: 'hideSimilar', text: t.hideSimilar })
  return list
}
