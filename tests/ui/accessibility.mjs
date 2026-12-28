// SPDX-License-Identifier: AGPL-3.0-only
// 在正式前端的本地测试页上操作，所有数据和后端消息均为合成样本。
import { strict as assert } from 'node:assert'
import { resolve } from 'node:path'
import { prepareGuide } from './guide.mjs'

async function fixtures(page) {
  await page.evaluate(() => {
    const core = window.__TAURI__.core
    const invoke = core.invoke
    window.excerpts = []
    let records = [1, 2].map(id => ({ id, fileId: 2, name: '样本.docx', quote: '摘录' + id, location: '第 1 段', created: 1000 }))
    core.invoke = async (cmd, args) => {
      if (cmd === 'evidence_add') return window.excerpts.push(args.selections[0])
      if (cmd === 'list_egress_log') {
        const [sample] = await invoke(cmd, args)
        return Array.from({ length: 20 }, (_, id) => ({ ...sample, id }))
      }
      if (cmd === 'evidence_list') return records
      if (cmd === 'evidence_update') { records = args.order.map(id => records.find(r => r.id === id)); return }
      if (cmd === 'vector_storage') return [{ model: 'sample', bytes: 1024 }]
      if (cmd === 'get_mcp_settings') return { projectIds: [1], command: 'rabsou-mcp' }
      if (cmd === 'http_get') return { enabled: false, port: 0 }
      if (cmd === 'synonyms_list') return [{ terms: ['示例', '样本'], note: '', enabled: true }]
      if (cmd === 'list_files') return [{ id: 1, root: 1, name: '样本.pdf', relative: '样本.pdf' }]
      if (cmd === 'history_list' || cmd === 'duplicate_groups') return []
      if (cmd === 'formats_get') return { rules: {}, builtins: { plain: ['txt', 'md'] }, unknown: [] }
      if (cmd === 'ask') return { text: '待复核。', verified: 'done', sources: [], semantic: false, blocked: 0,
        sentences: [{ start: 0, end: 4, ids: [], verdict: 'unsupported' }] }
      if (cmd === 'check_start') return { backup: true, broken: ['main'], changes: [0, 0, 0, 0], vacuumSpace: 0,
        findings: [{ item: 'database', status: 'repair', count: 1, seconds: 10, reread: true, bytes: 0 }] }
      return invoke(cmd, args)
    }
    window.announcements = []
    new MutationObserver(([entry]) => window.announcements.push(entry.target.textContent))
      .observe(document.querySelector('main > .sr-only'), { childList: true, subtree: true, characterData: true })
  })
}

export async function verifyAccessibility(page) {
  const failures = []
  const press = key => page.keyboard.press(key)
  const focus = selector => page.locator(selector).first().focus()
  const activate = async selector => { await focus(selector); await press('Enter') }
  const focused = selector => page.waitForFunction(s => document.activeElement.matches(s), selector)
  const inject = () => page.addScriptTag({ path: resolve('app/node_modules/axe-core/axe.min.js') })
  let count = 0
  async function scan(selector) {
    await page.locator(selector).first().waitFor({ state: 'visible' })
    // 在过渡结束的稳定画面检查实际对比度，动画中断单独回归。
    await page.evaluate(async () => {
      await new Promise(requestAnimationFrame)
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished))
    })
    const result = await page.evaluate(async selector => {
      const root = document.querySelector(selector)
      const focus = document.activeElement
      const issues = (await window.axe.run(root.matches('main') ? document : root)).violations
        .filter(v => ['critical', 'serious'].includes(v.impact))
        .map(v => [v.id, v.nodes.length, v.nodes.slice(0,3).map(n=>n.target), v.nodes[0].failureSummary])
      if (root.matches('dialog,.sheet-page') && (!root.contains(focus) || focus === root || focus.tabIndex < 0)) {
        issues.push(['focus', focus.tagName, focus.className])
      }
      return issues
    }, selector)
    count++
    console.log(selector, result.length ? JSON.stringify(result) : 'ok')
    if (result.length) failures.push(selector)
  }
  async function dialog(trigger, name, action) {
    const selector = '.sheet[open][aria-labelledby="' + name + '"]'
    if (trigger) await activate(trigger)
    await scan(selector)
    if (action) await action()
    await press('Escape')
    await page.locator(selector).waitFor({ state: 'hidden' })
    if (trigger && !await page.evaluate(s => document.activeElement.matches(s), trigger)) {
      failures.push('关闭后焦点 ' + trigger)
    }
  }

  await fixtures(page)
  await inject()
  await scan('main')
  await page.locator('.searchbox input').fill('预算')
  await page.waitForFunction(() => completed > 0 && document.querySelector('.reader mark.focus'))
  await scan('main')
  await press('F6')
  await focused('.facets *')
  await press('F6')
  await focused('.result.current')
  for (const key of ['PageDown', 'PageUp', 'End', 'Home', 'ArrowDown']) {
    await press(key)
    await focused('.result.current')
    const position = Number(await page.locator('.current').first().getAttribute('aria-posinset'))
    assert.equal(await page.locator('.current').first().getAttribute('aria-setsize'), '100000')
    if (key === 'PageDown') assert.ok(position > 1)
    else assert.equal(position, key === 'End' ? 100000 : key === 'ArrowDown' ? 2 : 1)
  }
  for (const key of ['Shift+F10', 'Meta+.', 'Tab']) {
    await press(key)
    if (key === 'Tab') { await focused('.result-more'); await press('Enter') }
    await focused('.file-menu')
    await press('Escape')
    await focused(key === 'Tab' ? '.result-more' : '.result.current')
  }
  await press('F6')
  await focused('.preview *')
  await press('F6')
  await focused('footer *')
  await press('Shift+F6')
  await focused('.preview *')
  await activate('.add-evidence')
  await focus('.reader')
  await press('Shift+ArrowRight')
  await press('Shift+ArrowRight')
  assert.equal(await page.evaluate(() => document.getSelection().toString()), '预算')
  await activate('.add-evidence')
  const [paragraph, selection] = await page.evaluate(() => window.excerpts)
  assert.equal(selection.end - selection.start, 2)
  assert.equal(paragraph.start + 4, selection.start)
  assert.ok(paragraph.end > selection.end)
  await press('F3')
  await page.waitForFunction(() => document.querySelector('.preview .sr-only').innerText.includes('第 2 处'))
  await page.waitForFunction(() => window.announcements.length >= 3)
  const reports = await page.evaluate(() => window.announcements)
  console.log('播报', reports)
  assert.equal(reports.length, 3)
  await press('?')
  await dialog(null, 'shortcut-title')
  await dialog('.filter-toggle', 'filter-title')
  await dialog('.star', 'library-title')
  await dialog('.ask', 'answer-title')
  await dialog('.summary .export', 'tool-title')
  await dialog('footer > button:first-child', 'catalog-label')
  await dialog('footer > button:nth-child(2)', 'dupe-title')
  await dialog('.show-evidence', 'evidence-title', async () => {
    await focus('.handle')
    await press('Alt+ArrowDown')
    await focused('.evidence article:nth-of-type(2) .handle')
    assert.match(await page.locator('.evidence [role=status]').innerText(), /第 2 条/)
    await dialog('.evidence .clear-all', 'clear-title')
  })
  await dialog('.show-settings', 'settings-heading', async () => {
    const group = async key => {
      await activate('[data-group=' + key + ']')
      await scan('.settings-layout')
    }
    await group('appearance')
    await group('tools')
    await dialog('.show-shortcuts', 'shortcut-page-title')
    assert(await page.locator('.show-shortcuts').evaluate(button =>
      button.matches(':focus-visible') && getComputedStyle(button).outlineStyle === 'solid'
    ), '键盘返回设置后应标明入口按钮的焦点')
    await group('search')
    await dialog('.open-synonyms', 'syn-title')
    await group('general')
    await dialog('.settings .transfer .export', 'backup-title')
    await group('models')
    await dialog('.open-models', 'models-heading')
    await group('search')
    await dialog('.open-formats', 'formats-title')
    await group('tools')
    await dialog('.open-health', 'health-heading', async () => {
      await page.locator('.health input').first().check()
      await dialog('.health .primary', 'rebuild-title')
    })
    await group('models')
    await dialog('.open-mcp', 'mcp-heading')
    await dialog('.open-api', 'privacy-heading', async () => {
      await page.locator('.api-tabs [value=embedding]').check({ force: true })
      await dialog('.clear-model', 'vector-heading')
      await activate('.privacy .heading button')
      await focused('.privacy .scroll')
      await scan('dialog[open][aria-labelledby="privacy-heading"]')
      await press('PageDown')
      await page.waitForFunction(() => document.querySelector('.privacy .scroll').scrollTop > 0)
      await press('Shift+Tab')
      await focused('.privacy .sheet-close')
      await press('Shift+Tab')
      await focused('.privacy .heading button')
      await press('Enter')
      await page.locator('.privacy .api-tabs').waitFor()
      await focused('.privacy .heading button')
    })
  })
  await page.evaluate(() => pushNotice({ requestId: 1, endpoint: 'https://mock.external.test', purpose: 'ocr',
    files: Array.from({ length: 30 }, () => ({ name: '样本', pages: [1], text: null })) }))
  await dialog(null, 'consent-heading', async () => {
    await focused('.consent .actions button:first-child')
    await press('Shift+Tab')
    await focused('.consent .scroll')
    await press('PageDown')
    await page.waitForFunction(() => document.querySelector('.consent .scroll').scrollTop > 0)
  })
  await activate('.folder')
  await activate('.project-menu .manage')
  await dialog(null, 'projects-title')
  await page.emulateMedia({ forcedColors: 'active', reducedMotion: 'reduce' })
  await page.setViewportSize({ width: 480, height: 320 })
  await focus('.searchbox input')
  await press('F6')
  await focused('.facets *')
  await press('F6')
  await focused('.result-more')
  await press('F6')
  await focused('.preview *')
  await dialog('.show-settings', 'settings-heading')
  await page.emulateMedia({ forcedColors: 'none', colorScheme: 'dark' })
  await page.setViewportSize({ width: 960, height: 640 })
  await scan('main')
  await prepareGuide(page)
  await page.reload()
  await inject()
  await scan('[role=dialog][aria-labelledby=guide-title]')
  assert.deepEqual(failures, [])
  console.log('axe-core 检查', count, '严重或重要问题 0')
}

// 在进入动画刚开始时关闭，覆盖独立对话框、确认框与设置中的二级页。
export async function verifyDismiss(page) {
  await page.emulateMedia({ forcedColors: 'none', reducedMotion: 'no-preference', colorScheme: 'light' })
  await page.setViewportSize({ width: 960, height: 640 })
  await page.reload()
  await page.waitForSelector('.show-settings')
  await fixtures(page)
  await page.evaluate(() => { rows.length = 28 })
  await page.fill('.searchbox input', '预算')
  await page.waitForSelector('.reader mark.focus')
  const checked = new Set()
  const activate = async selector => {
    const target = page.locator(selector).first()
    await target.focus()
    await page.keyboard.press('Enter')
  }
  async function dismiss(trigger, name) {
    if (trigger) await activate(trigger)
    const sheet = page.locator('.sheet[open][aria-labelledby="' + name + '"]')
    await sheet.waitFor({ state: 'visible', timeout: 3000 })
    await page.keyboard.press('Escape')
    await sheet.waitFor({ state: 'hidden', timeout: 1000 })
    checked.add(name)
  }
  await page.locator('.reader').focus()
  await page.keyboard.press('?')
  await dismiss(null, 'shortcut-title')
  for (const [trigger, name] of [
    ['.filter-toggle', 'filter-title'], ['.star', 'library-title'], ['.ask', 'answer-title'],
    ['.summary .export', 'tool-title'], ['footer > button:first-child', 'catalog-label'],
    ['footer > button:nth-child(2)', 'dupe-title'], ['.show-evidence', 'evidence-title'],
    ['.show-settings', 'settings-heading'],
  ]) await dismiss(trigger, name)
  await activate('.show-evidence')
  await dismiss('.evidence .clear-all', 'clear-title')
  await dismiss(null, 'evidence-title')
  await activate('.show-settings')
  for (const [group, trigger, name] of [
    ['general', '.transfer .export', 'backup-title'], ['search', '.open-synonyms', 'syn-title'],
    ['search', '.open-formats', 'formats-title'], ['models', '.open-models', 'models-heading'],
    ['models', '.open-mcp', 'mcp-heading'], ['tools', '.show-shortcuts', 'shortcut-page-title'],
    ['tools', '.open-health', 'health-heading'],
  ]) {
    await activate('[data-group=' + group + ']')
    await dismiss(trigger, name)
    assert.equal(await page.locator('.settings[open]').count(), 1)
  }
  await activate('.open-health')
  await page.locator('.health input').first().check()
  await dismiss('.health .primary', 'rebuild-title')
  await dismiss(null, 'health-heading')
  await activate('[data-group=models]')
  await dismiss('.open-api', 'privacy-heading')
  await activate('.open-api')
  await page.locator('.privacy[open] .api-tabs [value=embedding]').focus()
  await page.keyboard.press('Space')
  await dismiss('.clear-model', 'vector-heading')
  await dismiss(null, 'privacy-heading')
  await dismiss(null, 'settings-heading')
  await page.evaluate(() => pushNotice({ requestId: 2, endpoint: 'https://mock.external.test', purpose: 'ocr',
    files: [{ name: '样本', pages: [1], text: null }] }))
  await dismiss(null, 'consent-heading')
  await activate('.folder')
  await dismiss('.project-menu .manage', 'projects-title')
  // 快捷键同时保留独立窗口和设置页入口。
  assert.equal(checked.size, 22)
  assert.equal(await page.locator('.sheet[open]').count(), 0)
  console.log('打开后立即关闭', checked.size)
}
