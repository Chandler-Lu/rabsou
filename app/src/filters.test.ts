// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { clearGroup, compileFilters, emptyFilters, filterLabels, folderLabels, formatFamily, formats, type Filters } from './filters'
import { filterText as t } from './messages'

function compile(overrides: Partial<Filters>) {
  return compileFilters({ ...emptyFilters(), ...overrides })
}

test('空值不限制范围，零字节和无扩展名保留在请求里', () => {
  expect(JSON.parse(JSON.stringify(compile({})))).toEqual({ folders: [], rootIds: [], exts: [] })
  expect(compile({ noExtension: true, max: '0' })).toMatchObject({ exts: [''], sizeMax: 0 })
})

test('多个扩展名忽略点号和重复，支持中英文分隔符，拒绝路径和通配符', () => {
  expect(compile({ types: ' .PDF, Md，docx、pdf; txt  .Md ', noExtension: true }))
    .toMatchObject({ exts: ['pdf', 'md', 'docx', 'txt', ''] })
  for (const types of ['.', '*.pdf', 'a/b', 'md ..pdf']) expect(compile({ types })).toBe(t.invalidExt)
})

test('按本地日历包含起止日期，跨夏令时也以次日零点为界', () => {
  const start = new Date(2026, 2, 8).getTime()
  const end = new Date(2026, 2, 9).getTime() - 1
  expect(compile({ since: '2026-03-08', until: '2026-03-08' })).toMatchObject({ mtimeFrom: start, mtimeTo: end })
  expect(compile({ until: '2026-03-08' })).toMatchObject({ mtimeFrom: undefined, mtimeTo: end })
  expect(compile({ since: '2026-06-02', until: '2026-06-01' })).toBe(t.dateOrder)
  expect(compile({ since: '2026-02-29' })).toBe(t.invalidDate)
})

test('大小用二进制单位，保留范围内的整数字节', () => {
  expect(compile({ min: '0', max: '1.8', unit: 'B' })).toMatchObject({ sizeMin: 0, sizeMax: 1 })
  expect(compile({ min: '.1', max: '.2', unit: 'KB' })).toMatchObject({ sizeMin: 103, sizeMax: 204 })
  expect(compile({ min: ' 1.5 ', unit: 'GB' })).toMatchObject({ sizeMin: 1610612736 })
  for (const min of ['-', '-2', '0x10', '1a', '9007199254740992']) expect(compile({ min })).toBe(t.invalidSize)
  expect(compile({ min: '2', max: '0' })).toBe(t.sizeOrder)
})

test('同名文件夹按编号区分，逐项清除只移除本组', () => {
  const roots = [1, 2].map(id => ({ id, label: '文档', excludes: [], path: '', shared: false, offline: false }))
  expect(folderLabels(roots).map(f => f.label)).toEqual(['文档（1）', '文档（2）'])
  const all = { ...emptyFilters(), roots: [2], types: 'pdf', noExtension: true, until: '2026-01-01', max: '0' }
  const labels = filterLabels(all, roots)
  expect(labels.map(label => label.text)).toEqual(['文档（2）', 'PDF、无扩展名', '2026-01-01及以前', '≤ 0 MB'])
  for (const item of labels) {
    expect(filterLabels(clearGroup(all, item.group), roots)).toEqual(labels.filter(label => label !== item))
  }
})

test('Office 变体逐项筛选，图标沿用同类文档', () => {
  const groups = {
    docx: ['docm', 'dotx', 'dotm'], xlsx: ['xlsm', 'xltx', 'xltm', 'xlsb'],
    pptx: ['pptm', 'potx', 'potm', 'ppsx', 'ppsm'], wps: ['wpt'], et: ['ett'], dps: ['dpt'],
  }
  for (const [family, exts] of Object.entries(groups)) {
    for (const ext of exts) {
      expect(formats).toContain(ext)
      expect(formatFamily(ext)).toBe(family)
      expect(compile({ types: ext.toUpperCase() })).toMatchObject({ exts: [ext] })
    }
  }
})

test('开放文档与模板保留各自的筛选值和图标文字', () => {
  for (const ext of ['odt', 'ott', 'ods', 'ots', 'odp', 'otp']) {
    expect(formats).toContain(ext)
    expect(formatFamily(ext)).toBe(ext)
    expect(compile({ types: ext.toUpperCase() })).toMatchObject({ exts: [ext] })
  }
})

test('iWork 三类文件均可按原扩展名筛选', () => {
  for (const ext of ['pages', 'numbers', 'key']) expect(formats).toContain(ext)
})

test('笔记、电子书和帮助文件保留原扩展名', () => {
  for (const ext of ['ipynb', 'xmind', 'azw3', 'azw', 'mobi', 'chm']) {
    expect(formats).toContain(ext)
    expect(compile({ types: ext.toUpperCase() })).toMatchObject({ exts: [ext] })
  }
})
