// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { formatAnswer } from './answerCopy'
import type { Verdict } from './backend'

const snippets: [string, Verdict, string[]][] = [
  ['😀容量 < 80% & 正常[9](第 2 页)。', 'supported', ['9']],
  ['下一项[12]。', 'partial', ['12']],
  ['最后一项。[9]\n', 'unsupported', ['9']],
  ['待核实[999]', 'unsupported', []],
]
function fixture() {
  let text = ''
  const sentences = snippets.map(([value, verdict, ids]) => {
    const start = text.length
    text += value
    return { start, end: text.length, verdict, ids, reason: null }
  })
  const sources = ['12', '9', '15'].map(id => ({
    id, fileId: 1, name: id === '9' ? '目录/纪要_v2 [终稿].docx' : id === '12' ? '*A组*.pdf' : '未引用',
    body: '整段保密', before: '', after: '', quotes: id === '9' ? ['数值 *8* <图>'] : [], repeat: false, location: '正文',
  }))
  return { question: '怎么比较？', text, sentences, sources }
}

test('纯文本按首次引用顺序列出处，保留正文、警示和核实过的引文', () => {
  const result = formatAnswer(fixture(), 'plain')
  expect(result).toBe('问： 怎么比较？\n\n😀容量 < 80% & 正常[9](第 2 页)。下一项[12]（部分有依据）。最后一项（未找到依据）。[9]\n待核实[999]（未找到依据）\n\n出处\n[9] 纪要_v2 [终稿].docx · 正文：“数值 *8* <图>”\n[12] *A组*.pdf · 正文')
})

test('Markdown 保留模型分点，同时保护方括号、引文、文件名和 HTML', () => {
  const result = formatAnswer(fixture(), 'markdown')
  expect(result).toContain('**问：** 怎么比较？')
  expect(result).toContain('&lt; 80% &amp; 正常\\[9\\](第 2 页)')
  expect(result).toContain('- \\[9\\] 纪要\\_v2 \\[终稿\\]\\.docx')
  expect(result).toContain('- \\[12\\] \\*A组\\*\\.pdf')
  expect(result).toContain('数值 \\*8\\* \\<图\\>')
  expect(result).not.toMatch(/目录|整段保密|未引用/)
})

test('未引用时省去空出处列表', () => {
  const data = fixture()
  expect(formatAnswer({ ...data, sentences: [data.sentences.at(-1)!] }, 'plain')).not.toContain('出处')
})

test('对比复制保留组名、文件前缀和核对提示', () => {
  const source = fixture().sources[0]
  const result = formatAnswer({
    question: '对比', text: '结果[A3]', sources: [{ ...source, id: 'A3' }],
    sentences: [{ group: 'same', start: 0, end: 6, ids: ['A3'], verdict: 'unsupported', reason: null }]
  }, 'plain')
  expect(result).toContain('相同\n结果[A3]（未找到依据）')
  expect(result).toContain('出处\n[A3]')
})
