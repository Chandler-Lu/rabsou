// SPDX-License-Identifier: AGPL-3.0-only
import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { expect, test } from 'vitest'
import type { Preview } from './backend'
import PreviewPage from './PreviewPage.vue'
import { fullPath, locationLabel, previewRows } from './preview'

function page(text: string, marks: [number, number][]): Preview {
  return {
    text, marks, offset: 0, partial: false, more: false, ordinals: marks.map((_, i) => i),
    locs: [{ start: 0, end: text.length, label: '3', kind: 'line' }],
  }
}

test('坐标用 UTF-16，中文前后的表情保持完整，重叠和相邻命中可分别选中', () => {
  const p = page('😀兔搜资料🚀', [[2, 4], [3, 6], [6, 8]])
  for (const [i, target] of ['兔搜', '搜资料', '🚀'].entries()) {
    const [row] = previewRows(p, i, 'txt')
    expect(row.pieces.map(item => item.text).join('')).toBe(p.text)
    expect(row.pieces.filter(item => item.style === 'focus').map(item => item.text)).toEqual([target])
    expect(locationLabel(row.loc)).toBe('第 3 行')
  }
})

test('跨页、跨行的同一命中在两处都高亮，合起来仍是原文', () => {
  const p = page('甲😀预算\n执行乙', [[3, 8]])
  p.offset = 50
  p.ordinals = [8]
  p.locs = [
    { start: 0, end: 6, kind: 'page', page: 2, label: '第 3 页' },
    { start: 6, end: 9, kind: 'page', page: 3, label: '第 4 页' },
  ]
  const rows = previewRows(p, 8, 'pdf')
  expect(rows.every(row => row.heading)).toBe(true)
  const parts = rows.flatMap(row => row.pieces)
  expect(parts.filter(item => item.style === 'focus').map(item => item.text)).toEqual(['预算\n', '执行'])
  expect(parts.map(item => item.text).join('')).toBe(p.text)
})

test('表格地址、段落层级和代码着色按位置渲染，原文中的标签只作普通文字', async () => {
  const p = page('const a = 42 // <img>预算', [[21, 23]])
  const render = (ext: string) => renderToString(createSSRApp(PreviewPage, { page: p, current: 0, ext }))
  const code = await render('ts')
  expect(code).toContain('class="keyword">const')
  expect(code).toContain('class="number">42')
  expect(code).toContain('&lt;img&gt;')
  expect(code).not.toContain('<img>')
  expect(code).toContain('class="focus">预算</mark>')
  p.locs[0] = { ...p.locs[0], label: '采购!AB7', kind: 'cell' }
  for (const ext of ['xlsx', 'xlsm', 'xltx', 'xltm', 'xlsb', 'ods', 'ots']) {
    const table = await render(ext)
    expect(table).toContain('role="table"')
    expect(table).toContain('采购!AB7')
  }
  p.locs[0] = { ...p.locs[0], kind: 'paragraph', heading: 2 }
  expect(await render('docx')).toContain('aria-level="2"')
})

test('路径拼接保留根目录和文件名中的空格，缺少目录时不可复制', () => {
  expect(fullPath('/', '甲 乙.txt')).toBe('/甲 乙.txt')
  expect(fullPath('D:\\demo', '记录.txt')).toBe('D:\\demo\\记录.txt')
  expect(fullPath('', '记录.txt')).toBe('')
})

test('文档中的图片文字显示图片序号，离线时保留文字并禁用原图按钮', async () => {
  const p = page('采购明细', [[0, 2]])
  p.locs = [{ start: 0, end: 4, kind: 'embedded', label: '', page: 2 }]
  const html = await renderToString(createSSRApp(PreviewPage, { page: p, current: 0, ext: 'docx', offline: true }))
  expect(html).toContain('图片中的文字 3')
  expect(html).toContain('disabled')
  expect(html).toContain('class="focus">采购</mark>')
})
