// SPDX-License-Identifier: AGPL-3.0-only
import type { Evidence, EvidenceOutput, Reference, Selection } from './backend'
import { evidenceText as t, locale } from './messages'
import { sourceLabel } from './preview'

export function excerpts(sources: Reference[]): Selection[] {
  return sources.flatMap(source => (source.quotes.length ? source.quotes : [source.body]).map(quote => {
    const at = source.body.indexOf(quote)
    if (at < 0 || source.offset == null) throw t.stale
    const start = source.offset + new TextEncoder().encode(source.body.slice(0, at)).length
    return { fileId: source.fileId, start, quote }
  }))
}

// 从选区端点计算规范文本偏移，排除页眉、行号和表格地址。
export function selectedRange(reader: HTMLElement, range: Range, fileId: number): Selection | undefined {
  const offset = (node: Node, at: number) => {
    const element = (node.nodeType === Node.ELEMENT_NODE ? node as Element : node.parentElement)?.closest<HTMLElement>('.reading-text')
    if (!element || !reader.contains(element)) return
    const prefix = document.createRange()
    prefix.selectNodeContents(element)
    prefix.setEnd(node, at)
    return Number(element.dataset.start) + prefix.toString().length
  }
  const start = offset(range.startContainer, range.startOffset)
  const end = offset(range.endContainer, range.endOffset)
  if (start != null && end != null && end > start) return { fileId, start, end }
}

export function timestamp(time: number) {
  return new Date(time).toLocaleString(locale.value, { hour12: false })
}

export function grouped(items: Evidence[]) {
  const result = new Map<number, Evidence[]>()
  for (const row of items) {
    if (!result.has(row.fileId)) result.set(row.fileId, [])
    result.get(row.fileId)!.push(row)
  }
  return [...result.values()]
}

function escape(value: string) {
  return value.replace(/[\x21-\x2f\x3a-\x40\x5b-\x60\x7b-\x7e]/g, '\\$&')
}

export function evidenceOutput(entries: Evidence[], paths: boolean, docx: boolean): EvidenceOutput {
  const body = [
    { style: 'Title', text: t.title },
    { style: 'Source', text: t.exported + ' ' + timestamp(Date.now()) + ' · ' + entries.length + ' ' + t.count },
  ]
  for (const row of grouped(entries).flat()) {
    const name = paths && row.relPath ? row.relPath : row.name
    const source = [name, sourceLabel(row.location), t.created + ' ' + timestamp(row.created)]
    if (row.stale) source.push(t.stale)
    body.push({ style: 'Quote', text: row.quote }, { style: 'Source', text: source.join(' · ') })
    if (row.note) body.push({ style: 'Normal', text: t.note + ' · ' + row.note })
  }
  if (docx) return { format: 'docx', body }
  const lines = body.map(p => {
    const text = escape(p.text.replace(/\r\n?/g, '\n'))
    if (p.style === 'Title') return '# ' + text
    if (p.style === 'Quote') return '> ' + text.replaceAll('\n', '\n> ')
    return text
  })
  return { format: 'md', body: lines.join('\n\n') + '\n' }
}
