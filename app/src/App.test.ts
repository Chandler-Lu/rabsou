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

test('首页当前项目是下拉菜单入口，长项目名按纯文本显示', async () => {
  const { default: ProjectMenu } = await import('./ProjectMenu.vue')
  const active = { id: 1, name: '项目<示例>', roots: [] }
  const html = await renderToString(createSSRApp(ProjectMenu, { active, projects: [active] }))
  expect(html).toContain('aria-haspopup="menu"')
  expect(html).toContain('aria-expanded="false"')
  expect(html).toContain('项目&lt;示例&gt;')
})

test('设置底部显示随应用打包的插图、版本、作者和开源仓库，关闭检查时禁用按钮', async () => {
  const { default: AboutSection } = await import('./AboutSection.vue')
  const { version } = await import('../package.json')
  const render = (disabled: boolean) => renderToString(createSSRApp(AboutSection, { disabled }))
  const html = await render(false)
  expect(html).toContain('settings-companions.webp')
  expect(html).toContain('v' + version)
  expect(html).toContain('href="https://www.yeslu.cn/"')
  expect(html).toContain('Chandler-Lu</a>')
  expect(html).toContain('开源项目')
  expect(html).toContain('href="https://github.com/Chandler-Lu/rabsou"')
  expect(html).toContain('检查更新')
  expect(html).not.toContain('自动检查更新')
  expect(html).not.toMatch(/<button[^>]*disabled/)
  expect(await render(true)).toMatch(/<button[^>]*disabled/)
})

test('五组设置均保留原有开关和备份入口，自动检查默认开启', async () => {
  const { default: SettingsDialog } = await import('./SettingsDialog.vue')
  const html = await renderToString(createSSRApp(SettingsDialog, { projects: [], activeId: null }))
  for (const label of ['通用','外观','检索与问答','模型与接口','工具与关于','记录搜索历史','回答后复核出处','使用系统代理','设置备份']) expect(html).toContain(label)
  expect(html.match(/data-group=/g)).toHaveLength(5)
  expect(html).toMatch(/自动检查更新\s*<input(?=[^>]*type="checkbox")[^>]*\bchecked\b/)
  expect(html).not.toMatch(/24\s*小时/)
})
