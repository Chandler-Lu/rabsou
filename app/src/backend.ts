// SPDX-License-Identifier: AGPL-3.0-only
import { searchText as t } from './messages'

export type Folder = { id: number, label: string, excludes: string[] }
type Update = { event: 'ready', data: Status } | { event: 'failed', data: string }

export type Status = {
  roots: Folder[]
  offline: number
  folder: string
  generation: number
  indexed: number
  partial: number
  failed: [number, string][]
}

export type Hit = {
  fileId: number
  name: string
  ext: string
  dir: string
  size: number
  mtime: number
  count: number
  nameHit: boolean
  offline: boolean
  score: number
}

export type SortKey = 'default' | 'score' | 'size' | 'mtime' | 'type'
export type SortOrder = { sort: SortKey, desc: boolean }

export type FileFilter = {
  rootIds: number[]
  exts: string[]
  mtimeFrom?: number
  mtimeTo?: number
  sizeMin?: number
  sizeMax?: number
}

export type Request = SortOrder & FileFilter & {
  queryId: number
  text: string
  regex: boolean
  word: boolean
  caseSensitive: boolean
  nameOnly: boolean
}

export type Snippet = { fileId: number, text: string, marks: [number, number][] }

export type SearchEvent =
  | { event: 'started', data: { candidates: number } }
  | { event: 'batch', data: { hits: Hit[], verified: number } }
  | { event: 'done', data: { total: number, elapsedMs: number, order: number[], scores: number[] } }
  | { event: 'failed', data: { code: string, message: string } }

interface Channel<T> {
  onmessage: (event: T) => void
}

declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>
        Channel: new <T>() => Channel<T>
      }
    }
  }
}

function core() {
  if (!window.__TAURI__) throw new Error(t.desktop)
  return window.__TAURI__.core
}

export const backend = {
  ready: () => core().invoke<number>('input_ready'),
  choose: () => core().invoke<string | null>('choose_folder'),
  build: (path: string) => core().invoke<number>('add_root', { path }),
  exclude: (id: number, excludes: string[]) => core().invoke<void>('update_root', { id, excludes }),
  remove: (id: number) => core().invoke<void>('remove_root', { id }),
  monitor(receive: Channel<Update>['onmessage']) {
    const onEvent = new (core().Channel)<Update>()
    onEvent.onmessage = receive
    return core().invoke<void>('index_status', { onEvent })
  },
  open: (fileId: number, generation: number) => core().invoke<void>('open_file', { fileId, generation }),
  cancel: async (queryId: number) => core().invoke<void>('cancel_search', { queryId }),
  snippets: async (queryId: number, fileIds: number[]) =>
    core().invoke<Snippet[]>('snippets', { queryId, fileIds }),
  reorder: (queryId: number, generation: number, order: SortOrder) =>
    core().invoke<number[]>('sort_results', { queryId, generation, order }),
  search(req: Request, receive: Channel<SearchEvent>['onmessage']) {
    const onEvent = new (core().Channel)<SearchEvent>()
    onEvent.onmessage = receive
    return core().invoke<void>('search', { req, onEvent })
  },
}

export function sizeLabel(bytes: number) {
  return bytes < 1024 ? bytes + ' B'
    : bytes < 1024 * 1024 ? Math.ceil(bytes / 1024) + ' KB'
    : (bytes / 1024 / 1024).toFixed(1) + ' MB'
}

export function percent(score: number, best: number) {
  return best > 0 ? Math.round(score * 100 / best) : 0
}
