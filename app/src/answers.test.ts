// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { citations, checkedRows, groupCitations, quoteParts } from './answers'

test('只认可当前轮次的独立编号，孤立结论、越界编号与混用无效编号均标记', () => {
  const rows = citations('甲[1]。乙[2][3]。丙。丁[0]。戊[1][9]。没有找到依据。', 3)
  expect(rows.map(row => row.missing)).toEqual([false, false, true, true, true, false])
  expect(rows[1].parts).toEqual(['乙', 2, 3, '。'])
  expect(rows[4].parts).toEqual(['戊', 1, '[9]', '。'])
  expect(citations('结论。[1][2] 下一句。结论。[12] 最后一句[1]。', 2).map(row => row.missing))
    .toEqual([false, true, true, false])
  expect(citations('无证据[1]', 0)[0].missing).toBe(true)
})

test('保留小数、换行和原始标签，接受标点后的编号', () => {
  const raw = '<b>值为 3.14。</b>[1]\n第二项。[2]'
  const rows = citations(raw, 2)
  expect(rows.flatMap(row => row.parts).map(p => typeof p === 'string' ? p : '[' + p + ']').join('')).toBe(raw)
  expect(citations('温度为 3.14。[1]下一句。', 1).map(s => s.missing)).toEqual([false, true])
})

test('按后端的 UTF-16 区间显示数值核对结果和非连续编号', () => {
  const text = '😀95%[9]。[1]'
  const rows = checkedRows({
    text, sources: [{ id: '9', fileId: 2, name: '甲', body: '90%', before: '', after: '', location: '第 2 页', repeat: false, quotes: [] }],
    sentences: [
      { start: 0, end: 9, ids: ['9'], verdict: 'unsupported', reason: '数值 95% 未在出处中找到' },
      { start: 9, end: text.length, ids: [], verdict: 'unsupported', reason: null },
    ],
  })
  expect(rows[0].parts).toEqual(['😀95%', 1, '。'])
  expect(rows[0].reason).toContain('95%')
  expect(rows[0].missing).toBe(true)
  expect(rows[1].parts).toEqual(['[1]'])
})

test('原文高亮合并重叠引文，保留上下文中的标签和表情', () => {
  const body = '<b>合成😀片段</b>'
  expect(quoteParts({ body, quotes: ['合成😀', '😀片段'] })).toEqual([
    { text: '<b>', mark: false }, { text: '合成😀片段', mark: true }, { text: '</b>', mark: false },
  ])
  expect(quoteParts({ body, quotes: [] })).toEqual([{ text: body, mark: true }])
})

test('仅合并相邻的有效引文，保留原顺序、换行、未核实的编号和句末标点', () => {
  const parts = ['信息', 1, ' ', 3, 4, 1, '\t', 6, '。', 7, '\n', 8, '[99]', 9]
  const group = (indexes: number[], punctuation = '') => ({ indexes, punctuation })
  expect(groupCitations(parts)).toEqual(['信息', group([1, 3, 4, 6], '。'), group([7]), '\n', group([8]), '[99]', group([9])])
  expect(parts).toHaveLength(14)
})
