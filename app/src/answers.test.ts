// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { citations } from './answers'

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
