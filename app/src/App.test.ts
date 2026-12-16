// SPDX-License-Identifier: AGPL-3.0-only
import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { expect, test } from 'vitest'
import config from '../src-tauri/tauri.conf.json'
import App from './App.vue'
import { appName, product } from './messages'

test('搜索框左侧只显示图标，图标替代文本与中文窗口标题一致', async () => {
  expect(config.app.windows).toHaveLength(1)
  expect(appName).toBe('兔搜')
  const html = await renderToString(createSSRApp(App))
  const header = html.slice(html.indexOf('<header>'), html.indexOf('<div class="searchbox">'))
  expect(header).toMatch(/^<header><img [^>]+>$/)
  expect(header).toContain('alt="' + appName + '"')
})

test('固定安装包名、主程序名和数据目录标识', () => {
  expect(product).toBe('RabSou')
  expect(config.mainBinaryName).toBe('rabsou')
  expect(config.identifier).toBe('io.github.chandler-lu.rabsou')
})

test('按 UTF-16 范围高亮摘要，正文中的标签只显示为文字', async () => {
  const { default: SnippetText } = await import('./SnippetText.vue')
  const html = await renderToString(createSSRApp(SnippetText, {
    item: { fileId: 1, text: '😀资料<script>', marks: [[2, 4]] },
  }))
  expect(html).toContain('<mark>资料</mark>')
  expect(html).toContain('&lt;script&gt;')
  expect(html).not.toContain('<script>')
})
