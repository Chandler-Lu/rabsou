// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync, readdirSync } from 'node:fs'
import { test, expect } from 'vitest'
import { catalogs } from './messages'

test('组件字号、圆角、阴影、层级和动画时长使用统一变量', () => {
  const failures: string[] = []
  for (const path of readdirSync('src', { recursive: true, encoding: 'utf8' })) {
    if (path === 'tokens.css' || !/\.(css|vue)$/.test(path)) continue
    const css = readFileSync('src/' + path, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    for (const [rule, key, value] of css.matchAll(/\b(font(?:-size)?|border(?:-\w+)*-radius|box-shadow|z-index|(?:animation|transition)(?:-duration)?)\s*:\s*([^;}\n"]+)/gi)) {
      const literal = value.replace(/var\(--[\w-]+\)/g, '')
      if (/^(animation|transition)/.test(key) ? /[\d.]+m?s\b/.test(literal)
        : key === 'font' ? /\d+(?:r?em|px|pt|%)/.test(literal) : /[1-9]|#/.test(literal)) failures.push(path + ' ' + rule)
    }
  }
  expect(failures).toEqual([])
})

test('文件总数和进度在四种语言下都带千分位', () => {
  for (const { searchText, folderText, guideText } of Object.values(catalogs)) {
    expect(searchText.found(12001)).toContain('12,001')
    expect(folderText.indexed(12001)).toContain('12,001')
    expect(guideText.progress(1000, 12001)).toContain('1,000')
  }
})
