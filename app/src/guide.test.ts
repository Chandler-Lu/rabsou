// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { transition, suggestions } from './guide'

test('只有相应操作成功后才进入下一步，每步都能结束和重开', () => {
  expect(transition(1, 'created')).toBe(2)
  expect(transition(2, 'results')).toBe(3)
  expect(transition(3, 'moved')).toBe(4)
  expect(transition(4, 'opened')).toBe(0)
  expect(transition(2, 'opened')).toBe(2)
  expect(transition(0, 'results')).toBe(0)
  for (const step of [1, 2, 3, 4] as const) {
    expect(transition(step, 'finish')).toBe(0)
    expect(transition(step, 'restart')).toBe(1)
  }
})

test('按包含词的文件数量给出两个建议，忽略扩展名和编号', () => {
  expect(suggestions(['项目预算01.docx','项目进度02.docx','合同预算.pdf'])).toEqual(['项目','预算'])
  expect(suggestions([])).toEqual([])
})
