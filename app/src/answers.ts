// SPDX-License-Identifier: AGPL-3.0-only
import { backend, type NaturalPlan, type Answer } from './backend'
import type { Filters } from './filters'

// 模型转换失败时仅对核心的这一种错误回退，拒绝外发等错误仍交给用户处理。
export async function questionPlan(text: string, today: string) {
  try {
    return { plan: await backend.interpret(text, today), fallback: false }
  } catch (error) {
    if (error !== '模型返回的检索条件无效') throw error
    return { plan: { text, nameOnly: false, exts: [], mtimeFrom: null, mtimeTo: null }, fallback: true }
  }
}

export function localDay(now = new Date()) {
  const pad = (n: number) => String(n).padStart(2, '0')
  return [now.getFullYear(), pad(now.getMonth() + 1), pad(now.getDate())].join('-')
}

export function applyPlan(filters: Filters, plan: NaturalPlan) {
  const next = { ...filters }
  if (plan.exts.length) { next.types = plan.exts.join(' '); next.noExtension = false }
  if (plan.mtimeFrom || plan.mtimeTo) { next.since = plan.mtimeFrom ?? ''; next.until = plan.mtimeTo ?? '' }
  return next
}

export type Sentence = { parts: (string | number)[], missing: boolean }

// 编号只指向本轮已核对的资料。句点后的紧邻编号也归入前一句。
export function citations(text: string, count: number): Sentence[] {
  const result: Sentence[] = []
  const lines: string[] = []
  let from = 0
  for (const end of text.matchAll(/(?:[。！？!?]+|\.(?=\s|$)|\n+)(?:[ \t]*\[\d+\])*/gu)) {
    const next = end.index + end[0].length
    lines.push(text.slice(from, next))
    from = next
  }
  if (from < text.length) lines.push(text.slice(from))
  for (const line of lines) {
    if (!line.trim()) {
      result.at(-1)?.parts.push(line)
      continue
    }
    let valid = false, invalid = false, at = 0
    const parts: Sentence['parts'] = []
    for (const match of line.matchAll(/\[(\d+)\]/g)) {
      if (match.index > at) parts.push(line.slice(at, match.index))
      const n = Number(match[1])
      if (n > 0 && n <= count && String(n) === match[1]) {
        valid = true
        parts.push(n)
      } else {
        invalid = true
        parts.push(match[0])
      }
      at = match.index + match[0].length
    }
    if (at < line.length) parts.push(line.slice(at))
    const abstain = /^没有找到依据[。.]?$/.test(line.trim())
    result.push({ parts, missing: invalid || (!valid && !abstain) })
  }
  return result
}

// 后端负责判定编号与数值。仅将当前句已认可的编号转成出处按钮。
export function checkedRows(answer: Pick<Answer, 'text' | 'sources' | 'sentences'>) {
  const positions = new Map(answer.sources.map((source, i) => [source.id, i + 1]))
  return answer.sentences.map(sentence => {
    const line = answer.text.slice(sentence.start, sentence.end)
    const parts: Sentence['parts'] = []
    const allowed = new Set(sentence.ids)
    let at = 0
    for (const match of line.matchAll(/\[([AB]?\d+)\]/g)) {
      const position = positions.get(match[1])
      if (!position || !allowed.has(match[1])) continue
      if (match.index > at) parts.push(line.slice(at, match.index))
      parts.push(position)
      at = match.index + match[0].length
    }
    if (at < line.length) parts.push(line.slice(at))
    return { parts, reason: sentence.reason, missing: sentence.verdict === 'unsupported', partial: sentence.verdict === 'partial' }
  })
}

// 引文是后端核实过的原文。重叠区间合并后用文本节点显示。
export function quoteParts({ body, quotes }: Pick<Answer['sources'][number], 'body' | 'quotes'>) {
  const marks = new Uint8Array(body.length)
  for (const quote of quotes) {
    const at = body.indexOf(quote)
    if (quote && at >= 0) marks.fill(1, at, at + quote.length)
  }
  if (!marks.includes(1)) return [{ text: body, mark: true }]
  const parts = []
  let start = 0
  for (let i = 1; i <= marks.length; i++) {
    if (marks[start] === marks[i]) continue
    parts.push({ text: body.slice(start, i), mark: !!marks[start] })
    start = i
  }
  return parts
}

// 相邻出处共用一个行内标记。保留原句和已核对的编号，复制和导出继续使用原数据。
export function groupCitations(parts: Sentence['parts']) {
  const grouped: (string | { indexes: number[], punctuation: string })[] = []
  for (const [index, part] of parts.entries()) {
    const last = grouped.at(-1)
    const group = typeof last === 'object' && !last.punctuation ? last : undefined
    if (typeof part === 'number') {
      if (!group) grouped.push({ indexes: [part], punctuation: '' })
      else if (!group.indexes.includes(part)) group.indexes.push(part)
      continue
    }
    if (group && typeof parts[index + 1] === 'number' && /^[ \t]*$/.test(part)) continue
    // 句号随标记一起换行，防止标点独占下一行。
    if (group) group.punctuation = part.match(/^[，。！？；：、,.!?;:]+/u)?.[0] ?? ''
    const text = part.slice(group?.punctuation.length ?? 0)
    if (text) grouped.push(text)
  }
  return grouped
}
