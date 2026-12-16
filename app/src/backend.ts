// SPDX-License-Identifier: AGPL-3.0-only
export type Status = {
  folder: string
  generation: number
  indexed: number
  partial: number
  failed: [number, string][]
}

export type Hit = {
  fileId: number
  name: string
  dir: string
  size: number
  mtime: number
  count: number
  offline: boolean
  score: number
}

export type Request = {
  queryId: number
  text: string
  regex: boolean
  word: boolean
  caseSensitive: boolean
}

export type SearchEvent =
  | { event: 'batch', data: { hits: Hit[], verified: number } }
  | { event: 'done', data: { total: number, elapsedMs: number, order: number[], scores: number[] } }

interface Channel {
  onmessage: (event: SearchEvent) => void
}

declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>
        Channel: new () => Channel
      }
    }
  }
}

function core() {
  if (!window.__TAURI__) throw new Error('请在兔搜桌面应用中打开')
  return window.__TAURI__.core
}

export const backend = {
  ready: () => core().invoke<number>('input_ready'),
  choose: () => core().invoke<string | null>('choose_folder'),
  build: (path: string) => core().invoke<Status>('add_root', { path }),
  open: (fileId: number, generation: number) => core().invoke<void>('open_file', { fileId, generation }),
  search(req: Request, receive: Channel['onmessage']) {
    const onEvent = new (core().Channel)()
    onEvent.onmessage = receive
    return core().invoke<void>('search', { req, onEvent })
  },
}

export const failureText: Record<string, string> = {
  password: '需要密码', corrupt: '文件损坏', timeout: '解析超时', crashed: '解析进程异常',
  unsupported: '无法加载 PDF 解析库', empty: '没有可检索的文字', io: '无法读取',
}

export function sizeLabel(bytes: number) {
  return bytes < 1024 ? bytes + ' B'
    : bytes < 1024 * 1024 ? Math.ceil(bytes / 1024) + ' KB'
    : (bytes / 1024 / 1024).toFixed(1) + ' MB'
}

export function percent(score: number, best: number) {
  return best > 0 ? Math.round(score * 100 / best) : 0
}
