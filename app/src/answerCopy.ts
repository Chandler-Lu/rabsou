// SPDX-License-Identifier: AGPL-3.0-only
import type { Answer, CheckedSentence } from './backend'
import { answerText as t } from './messages'
import { sourceLabel } from './preview'

export type CopyFormat = 'markdown' | 'plain'
type CopyInput = Pick<Answer, 'question' | 'text' | 'sources' | 'sentences'>

function literal(value: string) {
  return value.replace(/[\x21-\x2f\x3a-\x40\x5b-\x60\x7b-\x7e]/g, '\\$&')
}

// 句末的编号、空格和换行保留在原位，警示写在标点前。
function marked(line: string, label: string) {
  if (!label) return line
  const suffix = /[。！？!?.]+(?:[ \t]*\[[AB]?\d+\])*\s*$/u.exec(line)?.index ?? line.trimEnd().length
  return line.slice(0, suffix) + label + line.slice(suffix)
}

export function comparisonHeading(sentences: CheckedSentence[], index: number) {
  const group = sentences[index]?.group, last = sentences[index - 1]?.group
  if (!group || group === last) return ''
  if (group === 'same' || group === 'different') return t[group]
  return (last === 'only_a' ? '' : t.unique + ' · ') + (group === 'only_a' ? 'A' : 'B')
}

export function formatAnswer(answer: CopyInput, format: CopyFormat) {
  const markdown = format === 'markdown'
  const escape = markdown ? literal : (s: string) => s
  const title = (s: string) => markdown ? '**' + s + '**' : s
  const ids = new Set<string>()
  const body = answer.sentences.map((s, i) => {
    for (const id of s.ids) ids.add(id)
    const line = answer.text.slice(s.start, s.end)
    const warning = s.verdict === 'partial' ? t.partialMark : s.verdict === 'unsupported' ? t.missingMark : ''
    const heading = comparisonHeading(answer.sentences, i)
    const text = (heading ? '\n' + heading + '\n' : '') + marked(line, warning)
    return markdown ? text.replaceAll('&', '&amp;').replaceAll('<', '&lt;')
      .replace(/\[[AB]?\d+\]/g, literal) : text
  }).join('')
  const lines = [title(t.question) + ' ' + escape(answer.question), /^没有找到依据[。.]?$/.test(body.trim()) ? t.noEvidence : body]
  const sources = new Map(answer.sources.map(s => [s.id, s]))
  const entries = []
  for (const id of ids) {
    const source = sources.get(id)
    if (!source) continue
    const name = source.name.split(/[/\\]/).at(-1) ?? ''
    const quote = source.quotes.map(q => t.quoted(escape(q.replace(/[\r\n]+/g, ' ')))).join(' ')
    entries.push((markdown ? '- ' : '') + escape('[' + id + '] ' + name + ' · ' + sourceLabel(source.location)) + quote)
  }
  if (entries.length) lines.push(title(t.sources) + (markdown ? '\n\n' : '\n') + entries.join('\n'))
  return lines.join('\n\n')
}
