// SPDX-License-Identifier: AGPL-3.0-only
import type { Location, Preview } from './backend'
import { previewText as t } from './messages'

export function locationLabel(loc?: Location) {
  return loc?.kind === 'line' ? t.line(loc.label) : loc?.label || t.title
}

// 只给原文片段附加样式，标签和脚本始终按普通字符串渲染。
const token = /\/\/[^\n]*|#[^\n]*|--[ \t][^\n]*|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|\b(?:as|async|await|break|case|class|const|continue|def|else|enum|export|false|fn|for|from|function|if|impl|import|in|let|match|mod|mut|new|null|pub|return|self|static|struct|this|true|try|type|use|var|void|while|yield|select|where|insert|into|update|and|or)\b|\b\d+(?:\.\d+)?\b/gi
type Piece = { text: string, style: string }
type Range = [number, number]
export type Row = { loc: Location, pieces: Piece[], heading: boolean }

function plain(pieces: Piece[], text: string, code: boolean) {
  let at = 0
  if (code) {
    for (const m of text.matchAll(token)) {
      if (at < m.index) pieces.push({ text: text.slice(at, m.index), style: '' })
      const value = m[0]
      const style = /^[/#-]/.test(value) ? 'comment' : /^['"]/.test(value) ? 'string' : /^\d/.test(value) ? 'number' : 'keyword'
      pieces.push({ text: value, style })
      at = m.index + value.length
    }
  }
  if (at < text.length) pieces.push({ text: text.slice(at), style: '' })
}

export function previewRows(page: Preview, index: number, ext: string): Row[] {
  // 合并非活动标记，当前命中单独切出，即使两个查询词重叠也能分别定位。
  const focus = page.marks[page.ordinals.indexOf(index)]
  const union: Range[] = []
  for (const [start, end] of page.marks) {
    const last = union.at(-1)
    if (last && last[1] >= start) last[1] = Math.max(end, last[1])
    else union.push([start, end])
  }
  let cursor = 0
  return page.locs.map((loc, i) => {
    const pieces: Piece[] = []
    const code = loc.kind === 'line' && !['txt', 'csv', 'log'].includes(ext)
    let at = loc.start
    while (cursor < union.length && union[cursor][0] < loc.end) {
      const [a, b] = union[cursor]
      const start = Math.max(a, loc.start)
      const end = Math.min(b, loc.end)
      plain(pieces, page.text.slice(at, start), code)
      const mark = (left: number, right: number, style: string) => {
        if (left < right) pieces.push({ text: page.text.slice(left, right), style })
      }
      if (focus && focus[0] < end && focus[1] > start) {
        mark(start, focus[0], 'hit')
        mark(Math.max(start, focus[0]), Math.min(end, focus[1]), 'focus')
        mark(focus[1], end, 'hit')
      } else mark(start, end, 'hit')
      at = end
      if (b > loc.end) break
      cursor++
    }
    plain(pieces, page.text.slice(at, loc.end), code)
    const prev = page.locs[i - 1]
    const heading = loc.page != null && (loc.page !== prev?.page || loc.kind !== prev?.kind)
    return { loc, pieces, heading }
  })
}

export function fullPath(dir: string, name: string) {
  if (!dir) return ''
  const separator = dir.includes('/') ? '/' : '\\'
  return (dir.endsWith(separator) ? dir : dir + separator) + name
}
