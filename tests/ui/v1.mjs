// SPDX-License-Identifier: AGPL-3.0-only
// 在生产构建上回放固定的合成事件。浏览器只能读取本地前端与本文件的样本。
import { strict as assert } from 'node:assert'
import { createRequire } from 'node:module'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, readdirSync, statSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const require = createRequire(new URL('../../app/package.json', import.meta.url))
const { chromium } = require('playwright-core')
process.chdir(fileURLToPath(new URL('../../', import.meta.url)))
const root = mkdtempSync(join(tmpdir(), 'rabsou-ui-'))
const out = resolve('target/v1/screens')
const fixture = join(root, 'fixture')
const errors = []
let browser
async function prepare(page) {
  page.setDefaultTimeout(6000)
  page.on('pageerror', e => errors.push(e.message))
  await page.route(/^https?:/, route => route.abort())
  await page.addInitScript(() => {
    window.peeks = []
    for (const name of ['animationstart', 'animationend']) {
      document.addEventListener(name, e => {
        if (e.animationName === 'peek') window.peeks.push(name)
      })
    }
    let api
    Object.defineProperty(window, '__TAURI__', {
      configurable: true, get: () => api, set: value => {
        api = value
        const original = api.core.invoke
        const spec = { text: '预算', within: [], filter: { folders: [], rootIds: [], exts: [] },
          word: false, nameOnly: false, caseSensitive: false, regex: false, approximate: false, synonyms: false }
        const records = ['预算', '采购 安装', '发票 OR 合同'].map((text, i) => ({
          id: i, projectId: 1, name: i ? null : '年度预算', spec: { ...spec, text }, lastTotal: 28 - i * 5,
        }))
        let evidence = [1, 2].map(id => ({ id, name: '执行报告.docx', fileId: 2, quote: id === 1 ? '预算覆盖设备采购、运输和安装费用。' : '财务组将在验收完成后统一办理付款。', location: '第 ' + id + ' 段', created: 1798200000000 }))
        window.actions = []
        window.delay = 0
        window.readDelay = 0
        window.switchProject = () => updateStatus({ ...statusFixture, projectId: 2, generation: 2, projects: [{ id: 2, name: '新项目', roots: [1] }] })
        api.core.invoke = async (key, args) => {
          if (key === 'get_settings') {
            if (sessionStorage.startup === 'early') window.dispatchEvent(new Event('rabsou-show'))
            return { ...await original(key, args), language: sessionStorage.lang || 'zh-CN',
              silentStart: !!sessionStorage.startup, search: { history: sessionStorage.historyOff !== 'yes', facets: true } }
          }
          if (key === 'history_list') return records
          if (key === 'evidence_list') return evidence
          if (key === 'evidence_add') { window.actions.push(key); evidence = [...evidence, { ...evidence[0], id: 3 }]; return }
          if (key === 'preview') {
            await pause(window.readDelay)
            const data = mockPreview(args.fileId)
            data.text += '\n文件编号 ' + args.fileId
            data.locs.at(-1).end = data.text.length
            return data
          }
          if (key === 'search') {
            const send = (event, data) => args.onEvent.onmessage({ event, data })
            const hits = args.req.text === '无匹配' ? [] : rows.slice(0, 28)
            send('started', { candidates: hits.length, ranking: true })
            send('facets', { types: [{ key: 'pdf', label: 'PDF', count: 6 }, { key: 'word', label: 'Word', count: 6 }],
              folders: roots.map((r,i) => ({ key: r.id + '/', label: r.label, count: 10-i*2 })), years: [{ key: '2026', label: '2026', count: hits.length }], approx: 0 })
            if (window.delay) await pause(window.delay)
            result = hits
            const order = hits.map(h => h.fileId)
            const scores = hits.map(h => 40 - h.fileId)
            if (hits.length) {
              send('batch', { hits, verified: hits.length })
              send('ranked', { order, scores, verified: hits.length, total: hits.length })
            }
            send('done', { total: hits.length, order, scores, elapsedMs: 84 })
            return
          }
          if (key === 'ask') {
            window.actions.push(key)
            if (window.multiSource) {
              const ids = ['1','3','4','5','7','14','21','23']
              const text = '项目执行情况' + ids.map(n => '[' + n + ']').join('') + '。'
              return { text, semantic: false, blocked: 0, verified: 'done', sources: ids.map(id => ({
                id, fileId: 1, name: '预算汇报.pptx', location: '第 ' + id + ' 张幻灯片', quotes: [], before: '', body: '内容' + id, after: '',
              })), sentences: [{ start: 0, end: text.length, ids, verdict: 'supported' }] }
            }
            const text = '预算覆盖采购、运输和安装费用。[1]付款时间需结合验收记录核对。[2]'
            const split = text.indexOf('付款')
            return { text, semantic: false, blocked: 0, verified: 'done', sources: ['执行报告.docx','采购安排.pdf'].map((name,i) => ({
              id: String(i+1), fileId: i+1, name, location: '第 1 段', quotes: [], before: '', body: text, after: '',
            })), sentences: [{ start: 0, end: split, ids: ['1'], verdict: 'supported' }, { start: split, end: text.length, ids: ['2'], verdict: 'partial' }] }
          }
          if (key === 'open_file' || key.startsWith('export_') || key === 'reveal_file') { window.actions.push(key); return false }
          return original(key, args)
        }
      },
    })
  })
  await page.goto(pathToFileURL(join(fixture, 'index.html')).href)
  await page.waitForSelector('.home .recent')
}

async function homeAnimation(page) {
  const startup = async (mode, reducedMotion = 'no-preference') => {
    await page.emulateMedia({ reducedMotion })
    await page.evaluate(value => { sessionStorage.startup = value }, mode)
    await page.reload()
    await page.waitForSelector('.home .recent')
  }
  const show = () => page.evaluate(() => window.dispatchEvent(new Event('rabsou-show')))
  const events = () => page.evaluate(() => window.peeks)
  const once = ['animationstart', 'animationend']
  const checkPlayed = async () => {
    await page.waitForFunction(() => window.peeks.includes('animationend'))
    assert.deepEqual(await events(), once)
  }
  // 即使 WebView 报告页面可见，静默启动也要等桌面端通知窗口已打开。
  await startup('silent')
  await page.waitForTimeout(650)
  assert.deepEqual(await events(), [], '静默启动时提前播放了探头动画')
  await show()
  await checkPlayed()
  await show()
  await page.fill('.searchbox input', '预算')
  await page.waitForSelector('.result')
  await page.fill('.searchbox input', '')
  await page.waitForSelector('.home .recent')
  await show()
  await page.waitForTimeout(550)
  assert.deepEqual(await events(), once, '再次唤醒或返回首页时重复播放')
  await startup('silent', 'reduce')
  await show()
  await page.waitForTimeout(550)
  assert.deepEqual(await events(), [])
  await startup('early')
  await checkPlayed()
  await startup('')
  await checkPlayed()
  console.log('兔子探头，静默等待 0，首次显示 1，再次唤醒和返回首页新增 0，减少动态效果 0，提前唤醒 1，普通启动 1')
}

async function interactions(page) {
  const input = page.locator('.searchbox input')
  const press = key => page.keyboard.press(key)
  await input.click()
  await page.waitForSelector('.library')
  await input.fill('预算')
  await page.waitForSelector('.library', { state: 'detached' })
  await page.waitForSelector('.reader mark.focus')
  const layout = await page.evaluate(() => {
    const h = s => document.querySelector(s).offsetHeight
    const list = document.querySelector('.result-list')
    return [h('header'), h('.summary'), h('footer'), h('.result'), list.clientHeight / h('.result')]
  })
  console.log('顶部、工具行、底栏、行高、可见行数', layout)
  assert.deepEqual(layout.slice(0, 4), [105, 36, 32, 76])
  assert.ok(layout[4] >= 6)
  await page.setViewportSize({ width: 1512, height: 842 })
  await page.waitForFunction(() => document.querySelector('.result').offsetHeight === 86)
  const dimensions = await page.evaluate(() => {
    const rect = s => document.querySelector(s).getBoundingClientRect()
    return {
      leftGap: rect('.narrow').left - rect('.summary-meta').right,
      rightGap: rect('.ordering').left - rect('.summary .export').right,
      list: rect('.result-list').width,
      share: rect('.result-list').width / (rect('.workspace').width - rect('.splitter').width),
      height: document.querySelector('.result-list .scroll').scrollHeight,
    }
  })
  assert.ok(dimensions.leftGap >= 0 && dimensions.leftGap <= 16 && dimensions.rightGap > 400)
  assert.ok(Math.abs(dimensions.share - .65) < .001)
  assert.equal(dimensions.height, 28 * 86)
  await page.setViewportSize({ width: 960, height: 640 })
  await page.waitForFunction(() => document.querySelector('.result-list .scroll').scrollHeight === 28 * 76)
  console.log('宽窗口工具栏、列表宽度和行高切换 ok', Math.round(dimensions.list), 86)
  await page.evaluate(() => {
    window.delay = 180
    window.readDelay = 60
    window.frames = []
    window.record = true
    function sample() {
      if (!window.record) return
      const reader = document.querySelector('.reader')
      const text = reader?.innerText ?? ''
      const header = document.querySelector('.preview-head strong')?.innerText ?? ''
      const id = text.match(/文件编号 (\d+)/)?.[1]
      window.frames.push([!!document.querySelector('.facets') && !!document.querySelector('.result'), !!text.trim(), !!id && header.includes(' ' + id + '.')])
      requestAnimationFrame(sample)
    }
    sample()
  })
  await input.fill('预算 报告')
  await page.waitForSelector('.results[aria-busy=true] .with-facets[inert]')
  await press('Enter')
  await press('Control+Shift+e')
  await page.evaluate(() => {
    for (const button of ['.ask', '.summary .export', '.preview .summarize', '.preview [data-guide=open]']) {
      if (document.querySelector(button) && !document.querySelector(button).matches(':disabled,[inert] *')) throw Error(button)
    }
    const row = document.querySelectorAll('.result')[1]
    const rect = row.getBoundingClientRect()
    if (document.elementFromPoint(rect.x + 5, rect.y + 5)?.closest('.result')) throw Error('旧结果仍可点击')
  })
  await page.waitForSelector('.results.dimmed')
  await page.waitForSelector('.results[aria-busy=false]')
  await page.waitForSelector('.preview[aria-busy=false]')
  assert.equal(await page.locator('dialog[open]').count(), 0)
  assert.deepEqual(await page.evaluate(() => window.actions), [])
  for (let i = 0; i < 5; i++) { await press('ArrowDown'); await page.waitForTimeout(35) }
  await page.waitForFunction(() => document.querySelector('.reader')?.innerText.includes('文件编号 6'))
  const frames = await page.evaluate(() => { window.record = false; return window.frames })
  const bad = [0,1,2].map(i => frames.filter(frame => !frame[i]).length)
  console.log('记录帧、缺栏、预览空白、文件错配', frames.length, ...bad)
  assert.ok(frames.length > 5)
  assert.deepEqual(bad, [0,0,0])
  const y = () => page.locator('.result-list').evaluate(el => el.getBoundingClientRect().y)
  const top = await y()
  await page.evaluate(() => { sendIndex('warning', '合成测试提示'); sendIndex('health', true) })
  await page.waitForSelector('.notices b')
  assert.equal(await y(), top)
  await page.evaluate(() => { sendIndex('warning', ''); sendIndex('health', false) })
  await page.click('.show-settings')
  await page.click('.background input')
  await page.click('[data-group=search]')
  assert.equal(await page.locator('[data-group=general] .dirty').count(), 1)
  await page.click('[data-group=general]')
  assert.ok(await page.locator('.background input').isChecked())
  await page.click('[data-group=models]')
  await page.click('.open-api')
  await page.waitForSelector('.privacy[open]')
  assert.equal(await page.locator('dialog[open][data-covered]').count(), 1)
  await press('Escape')
  await page.waitForTimeout(30)
  await press('Escape')
  await page.waitForSelector('dialog[open]', { state: 'hidden' })
  await page.evaluate(() => { window.delay = 0; window.readDelay = 0 })
  await page.click('.ask')
  await page.waitForSelector('.citation')
  await page.locator('.citation').first().focus()
  assert.equal(await page.locator('.source.linked').count(), 1)
  await page.locator('.citation').last().hover()
  assert.match(await page.locator('.source.linked').innerText(), /采购安排/)
  await press('Escape')
  await page.waitForSelector('dialog[open]', { state: 'hidden' })
  await page.evaluate(() => { window.multiSource = true })
  await page.click('.ask')
  await page.waitForSelector('.more-sources')
  assert.equal(await page.locator('.reply .citation').count(), 1)
  assert.equal(await page.locator('.more-sources').innerText(), '+7')
  await page.locator('.more-sources').focus()
  await press('Enter')
  const more = page.locator('.citation-list:popover-open button')
  await more.first().waitFor()
  assert.equal(await more.count(), 7)
  await press('Tab')
  assert.match(await page.locator('.source.linked').innerText(), /第 3 张/)
  await press('Escape')
  await page.waitForSelector('.citation-list:popover-open', { state: 'hidden' })
  assert.equal(await page.locator('.answers[open]').count(), 1)
  await page.click('.more-sources')
  await more.last().click()
  assert.equal(await page.locator('.answers .excerpt').innerText(), '内容23')
  await page.click('.answers .sheet-close')
  await page.waitForSelector('dialog[open]', { state: 'hidden' })
  console.log('连续出处折叠、键盘联动与末项定位 ok')
  await input.fill('切换前')
  await page.evaluate(() => window.switchProject())
  assert.equal(await page.locator('.result').count(), 0)
  await input.fill('')
  await page.evaluate(() => { sessionStorage.historyOff = 'yes' })
  await page.reload()
  await page.waitForSelector('.home .recent')
  assert.equal(await page.locator('.home .recent button').count(), 1)
}

async function languages(page) {
  await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' })
  const check = async name => {
    const overflow = await page.evaluate(() => {
      const scopes = ['main', 'header', 'nav', 'footer', '.summary', '.workspace', '.settings[open]', '.settings-layout > .scroll']
      return scopes.filter(s => [...document.querySelectorAll(s)].some(el => el.clientWidth && el.scrollWidth > el.clientWidth + 1))
    })
    assert.deepEqual(overflow, [], name + ' 横向溢出 ' + overflow)
  }
  for (const lang of ['en','ja','zh-TW','zh-CN']) {
    await page.evaluate(value => { sessionStorage.lang = value; sessionStorage.removeItem('historyOff') }, lang)
    await page.setViewportSize({ width: 960, height: 640 })
    await page.reload()
    await page.waitForSelector('.home .recent')
    await page.fill('.searchbox input', '预算')
    await page.waitForSelector('.reader mark.focus')
    await check(lang)
    if (process.env.RABSOU_DOC_IMAGES) {
      await page.screenshot({ path: join(process.env.RABSOU_DOC_IMAGES, lang + '.png') })
    }
    await page.setViewportSize({ width: 550, height: 435 })
    await check(lang + ' 550')
    const buttons = await page.locator('.preview-head button').evaluateAll(nodes => nodes.map(node => node.offsetTop))
    assert.equal(new Set(buttons).size, 1, lang + ' 窄窗口的预览按钮应在同一行')
    await page.click('.show-settings')
    for (const group of ['general','appearance','search','models','tools']) {
      await page.click('[data-group=' + group + ']')
      await check(lang + ' ' + group)
    }
    await page.keyboard.press('Escape')
  }
  console.log('四种语言的主窗口与五组设置 ok')
}

async function screenshots(page) {
  mkdirSync(out, { recursive: true })
  const baseline = process.env.RABSOU_SCREEN_BASELINE
  const differences = []
  let count = 0
  for (const theme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
    for (const [width, height] of [[550,435],[960,640],[1440,900]]) {
      await page.setViewportSize({ width, height })
      const snap = async name => {
        const file = theme + '-' + width + '-' + name + '.png'
        await page.mouse.move(0, 0)
        await page.evaluate(async () => { await document.fonts.ready; await nextFrame(); await nextFrame() })
        const data = await page.screenshot({ path: join(out, file), caret: 'initial' })
        if (baseline) {
          const path = join(baseline, file)
          if (!existsSync(path) || !data.equals(readFileSync(path))) differences.push(file)
        }
        const overflow = await page.evaluate(() => {
          const scopes = ['main', 'header', 'footer', '.summary', '.workspace', '.settings[open]', '.sheet[open] > .scroll', '.settings-layout > .scroll']
          return scopes.filter(s => [...document.querySelectorAll(s)].some(el => el.clientWidth && el.scrollWidth > el.clientWidth + 1))
        })
        assert.deepEqual(overflow, [], file + ' 横向溢出 ' + overflow)
        count++
      }
      await page.evaluate(() => { sessionStorage.removeItem('historyOff') })
      await page.reload()
      await page.waitForSelector('.home .recent')
      // 截图前固定输入光标，整轮保持相同的绘制区域。
      await page.addStyleTag({ content: '* { caret-color: transparent !important; }' })
      await snap('home')
      await page.fill('.searchbox input', '无匹配')
      await page.waitForSelector('.empty .secondary')
      await snap('empty')
      await page.fill('.searchbox input', '预算')
      await page.waitForSelector('.reader mark.focus')
      await snap('results')
      await page.click('.show-settings')
      for (const group of ['general','appearance','search','models','tools']) {
        await page.click('[data-group=' + group + ']')
        await snap(group)
      }
      await page.keyboard.press('Escape')
      await page.click('.ask')
      await page.waitForSelector('.citation')
      await snap('answers')
      await page.keyboard.press('Escape')
      await page.click('.show-evidence')
      await page.waitForSelector('.evidence .quote')
      await snap('evidence')
      await page.keyboard.press('Escape')
    }
  }
  console.log('界面截图', count, baseline ? '差异 ' + differences.length : '已生成')
  assert.equal(count, 60)
  assert.deepEqual(differences, [])
}

async function motion(page) {
  const session = await page.context().newCDPSession(page)
  await page.setViewportSize({ width: 960, height: 640 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.reload()
  await page.fill('.searchbox input', '预算')
  await page.waitForSelector('.reader mark.focus')
  await page.evaluate(() => {
    window.played = []
    document.addEventListener('animationstart', e => played.push(e.animationName))
    document.addEventListener('transitionrun', e => played.push(e.propertyName))
  })
  const steps = async (reduce, rounds) => {
    const stats = await page.evaluate(async ({ reduce, rounds }) => {
      const results = {}
      const click = selector => {
        const el = document.querySelector(selector)
        if (!el) throw Error(selector)
        el.click()
      }
      async function record(name, action, ms = 300) {
        const frames = results[name] ??= []
        let prev = await nextFrame()
        const start = performance.now()
        action()
        do {
          const now = await nextFrame()
          frames.push(now - prev)
          prev = now
          if (reduce && document.getAnimations().some(a => a.playState === 'running')) throw Error('仍有动画 ' + name)
        } while (!reduce && performance.now() - start < ms)
      }
      for (let i = 0; i < rounds; i++) {
        await record('settings', () => click('.show-settings'))
        click('[data-group=appearance]')
        await nextFrame()
        await record('theme', () => click('[name=color-mode][value=' + (i%2 ? 'light' : 'dark') + ']'))
        await record('close', () => click('.settings > .heading .sheet-close'), 165)
        await record('answer', () => click('.ask'))
        await record('dismiss', () => click('.answers .sheet-close'), 165)
        await record('sort', () => click('.ordering > button'))
        click('.column-toggle')
        await nextFrame()
        await record('columns', () => click('#column-options input'))
        click('.column-toggle')
      }
      return results
    }, { reduce, rounds })
    if (reduce) return
    for (const [name, values] of Object.entries(stats)) {
      const ordered = values.sort((a,b) => a-b)
      const p95 = ordered[Math.ceil(ordered.length * .95)-1]
      console.log('4×', name, 'p95', p95.toFixed(1), 'ms', 'max', ordered.at(-1).toFixed(1))
      assert.ok(p95 <= 34, name + ' 超过 34 毫秒')
    }
  }
  await steps(true, 1)
  assert.deepEqual(await page.evaluate(() => played), [])
  console.log('减少动态效果，播放动画 0')
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await session.send('Emulation.setCPUThrottlingRate', { rate: 4 })
  try { await steps(false, 5) }
  finally { await session.send('Emulation.setCPUThrottlingRate', { rate: 1 }); await session.detach() }
}

try {
  const size = statSync('app/dist/index.html').size + readdirSync('app/dist/assets').reduce((n, file) => n + statSync(join('app/dist/assets', file)).size, 0)
  console.log('前端字节', size)
  assert.ok(size <= 1000000)
  execFileSync(process.execPath, ['tests/ui/prepare.mjs', fixture])
  async function open(args = []) {
    browser = await chromium.launch({
      ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: 'chrome' }),
      args: ['--allow-file-access-from-files', '--disable-background-networking', ...args],
    })
    const page = await browser.newPage({ viewport: { width: 960, height: 640 }, locale: 'zh-CN', colorScheme: 'light', timezoneId: 'Asia/Shanghai' })
    await prepare(page)
    return page
  }
  if (!process.argv.includes('--screens-only')) {
    const page = await open()
    await homeAnimation(page)
    await interactions(page)
    await languages(page)
    await motion(page)
    await browser.close()
  }
  // 独立浏览器固定截图的光栅化与颜色配置，性能测试使用系统默认渲染。
  await screenshots(await open(['--disable-gpu', '--disable-partial-raster', '--force-color-profile=srgb', '--run-all-compositor-stages-before-draw']))
  assert.deepEqual(errors, [])
} finally {
  await browser?.close()
  rmSync(root, { recursive: true, force: true })
}
