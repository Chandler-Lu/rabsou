// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { folderPaths } from './projects'

test('多行路径去重，保留路径内的空格与标点，接受带双引号的路径', () => {
  expect(folderPaths('  "/sample/A B"\r\n\n/sample/甲,乙;丙\r/sample/A B\n')).toEqual(['/sample/A B', '/sample/甲,乙;丙'])
  expect(folderPaths('  \n "" \n')).toEqual([])
})
