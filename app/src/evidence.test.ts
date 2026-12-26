// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import type { Evidence } from './backend'
import { evidenceOutput, excerpts } from './evidence'

const entry: Evidence = {
  id: 4, fileId: 3, name: '草稿.md', relPath: '目录/草稿.md', quote: '<正文>\n# 第二行',
  origin: 'answer', location: '第 2 页', created: 1, stale: true, question: '问题', note: '记录',
}

test('导出默认隐藏路径，标出已变化的摘录并保留多行引用', () => {
  const result = evidenceOutput([entry], false, false)
  expect(result.body).toContain('原文已变化')
  expect(result.body).toContain('草稿')
  expect(result.body).not.toContain('目录')
  expect(result.body).toContain('\n> \\# 第二行')
  const word = evidenceOutput([entry], true, true)
  if (word.format !== 'docx') throw Error()
  expect(word.body.map(p => p.style)).toEqual(['Title', 'Source', 'Quote', 'Source', 'Normal'])
  expect(word.body[3].text).toContain('目录/草稿.md')
  expect(word.body[3].text).toContain('原文已变化')
})

test('引文按 UTF-8 字节精确定位，缺少引文时保留整段', () => {
  const ref = { fileId: 7, id: '5', repeat: false, offset: 3, quotes: ['摘录'], before: '', after: '', body: '😀摘录', name: '', location: '' }
  expect(excerpts([ref, { ...ref, quotes: [] }])).toEqual([{ fileId: 7, start: 7, quote: '摘录' }, { fileId: 7, start: 3, quote: '😀摘录' }])
})
