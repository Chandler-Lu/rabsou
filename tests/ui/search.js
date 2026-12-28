// SPDX-License-Identifier: AGPL-3.0-only
// 浏览器中用合成消息验证正式前端。只记录请求计数和界面性能。
const roots = ['项目文档', '会议纪要', '技术资料'].map((label, i) => ({ label, id: i + 1, excludes: [], path: '/sample/' + label, offline: false, shared: false }))
const statusFixture = { roots, indexed: 100000, generation: 1, offline: 0, partial: 0, failed: [], projectId: 1, projects: [{ id: 1, name: '研发项目', roots: [1, 2, 3] }], indexing: false }
const nextFrame = () => new Promise(resolve => requestAnimationFrame(resolve))
const pause = ms => new Promise(resolve => setTimeout(resolve, ms))
const formats = ['pdf', 'docx', 'pptx', 'xlsx', 'md']
const rows = Array.from({ length: 100000 }, (_, i) => ({
  fileId: i + 1, name: '项目预算与执行情况 ' + (i + 1) + '.' + formats[i % 5],
  dir: roots[i % 3].label, root: i % 3 + 1, ext: formats[i % 5], mtime: new Date(2026, 5, i % 28 + 1, 12).getTime(),
  size: 1024 * (i % 4096 + 1), count: 2, nameHit: true, offline: false, score: 0,
}))
let current = 0
let result = []
let requests = 0
let hideSimilar = false
let sentAt = 0
let completed = 0
let snippetReads = 0
let updateStatus
let sendIndex
let pushNotice
const decisions = []
let privacy = { policy: { chat: { model: '', endpoint: '' }, embedding: { model: '', endpoint: '' },
  image: 'local', embedded: { image: 'local', endpoint: '', model: '' }, pdf: 'local', model: '', endpoint: '', global: 'off', trusted: [] }, bypass: false,
  roots: roots.map(({ id }) => ({ id, identity: 'test-' + id, mode: null })) }

window.__TAURI__ = { core: { Channel: class {}, async invoke(command, args) {
  if (command === 'local_models') {
    const data = missingOcrModels()
    data.models[0].state = 'ready'
    return data
  }
  if (command === 'vector_storage') return []
  if (command === 'get_egress') return structuredClone(privacy)
  if (command === 'credential_saved') return false
  if (command === 'set_egress') return privacy = JSON.parse(JSON.stringify(args.edit))
  if (command === 'list_egress_log') return [{ id: 1, at: 100000, purpose: 'ocr', mode: 'manual',
    endpoint: 'https://mock.external.test', files: [{ path: '#2/#1', pages: 2, chars: 0 }], chars: 0, ok: true }]
  if (command === 'watch_egress') { pushNotice = msg => args.onEvent.onmessage(msg); return }
  if (command === 'confirm_egress') { decisions.push([args.requestId, args.allow]); return true }
  if (command === 'wake_ready') return 42
  if (command === 'input_ready') return 210
  if (command === 'set_system_language') return
  if (command === 'preview_color_mode') return
  if (command === 'get_settings') return { language: 'zh-CN', autoUpdateChecks: false, background: false, shortcut: '', trayStyle: 'color', hideDock: false }
  if (command === 'get_login_status') return 'disabled'
  if (command === 'index_status') {
    sendIndex = (event, data) => args.onEvent.onmessage({ event, data })
    updateStatus = data => sendIndex('ready', data)
    return updateStatus(statusFixture)
  }
  if (command === 'indexed_types') return { 1: ['docx', 'pdf'], 2: ['log', 'md', ''], 3: ['md'] }
  if (command === 'cancel_search') {
    if (current === args.queryId) current = 0
    return
  }
  if (command === 'preview') return mockPreview(args.fileId)
  if (command === 'snippets') {
    snippetReads += args.fileIds.length
    return args.fileIds.map(fileId => ({
      fileId, text: '项目预算已纳入年度计划，本季度将完成首批采购和预算复核。', marks: [[2, 4], [23, 25]],
    }))
  }
  if (command === 'sort_results') {
    const field = { size: 'size', mtime: 'mtime', type: 'ext' }[args.order.sort] || 'fileId'
    const dir = args.order.desc ? -1 : 1
    return result.slice().sort((a, b) => dir * (a[field] > b[field] ? 1 : a[field] < b[field] ? -1 : 0))
      .map(r => r.fileId)
  }
  if (command !== 'search') throw Error('未模拟此命令')
  const { req, onEvent } = args
  const send = (event, data) => onEvent.onmessage({ event, data })
  sentAt = performance.now()
  requests++
  current = req.queryId
  hideSimilar = req.hideSimilar
  result = rows.filter(row => (!req.filter.rootIds.length || req.filter.rootIds.includes(row.root))
    && (!req.filter.exts.length || req.filter.exts.includes(row.ext))
    && row.mtime >= (req.filter.mtimeFrom ?? -Infinity) && row.mtime <= (req.filter.mtimeTo ?? Infinity)
    && row.size >= (req.filter.sizeMin ?? 0) && row.size <= (req.filter.sizeMax ?? Infinity))
  send('started', { candidates: result.length })
  for (let i = 0; i < result.length; i += 50) {
    if (i && i % 2500 === 0) await nextFrame()
    if (current !== req.queryId) return
    const hits = result.slice(i, i + 50)
    send('batch', { hits, verified: i + hits.length })
  }
  send('done', { total: result.length, order: result.map(r => r.fileId),
    scores: result.map(r => 100000 - r.fileId + 1), elapsedMs: Math.round(performance.now() - sentAt) })
  completed = req.queryId
} } }

window.checkComposition = async () => {
  const field = document.querySelector('.searchbox input')
  const before = requests
  field.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }))
  for (const value of ['yu', 'yu suan', '预算']) {
    field.value = value
    field.dispatchEvent(new InputEvent('input', { bubbles: true, isComposing: true }))
    await pause(190)
  }
  const during = requests - before
  const ended = performance.now()
  field.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: '预算' }))
  await pause(350)
  const after = requests - before
  if (during || after !== 1 || Math.round(sentAt - ended) < 150) throw Error('组字时序异常')
  return { during, after, delayMs: Math.round(sentAt - ended) }
}

window.checkScroll = async () => {
  if (!current || completed !== current || result.length !== 100000) throw Error('请先完成十万条查询')
  const list = document.querySelector('.scroll')
  const rowHeight = list.querySelector('.result').offsetHeight
  if (list.scrollHeight !== rowHeight * result.length) throw Error('列表总高度异常')
  const frames = []
  let maxRows = 0
  const startReads = snippetReads
  let blank = 0
  for (const start of [0, 50000, 99500]) {
    list.scrollTop = start * rowHeight
    await nextFrame()
    let last = await nextFrame()
    for (let i = 1; i <= 60; i++) {
      const index = start + i * 3
      list.scrollTop = index * rowHeight
      const now = await nextFrame()
      frames.push(now - last)
      last = now
      const mounted = list.querySelectorAll('.result')
      maxRows = Math.max(maxRows, mounted.length)
      if (!mounted.length || +mounted[0].dataset.index > index
        || +mounted[mounted.length - 1].dataset.index < index + Math.ceil(list.clientHeight / rowHeight) - 1) blank++
    }
  }
  list.scrollTop = list.scrollHeight
  await nextFrame()
  await nextFrame()
  const lastIndex = +list.querySelector('.result:last-of-type').dataset.index
  if (blank || lastIndex !== 99999 || maxRows >= 100) throw Error('滚动时结果行异常')
  frames.sort((a, b) => a - b)
  return { rows: result.length, frames: frames.length, maxRows, blank, lastIndex,
    p95Ms: +frames[Math.ceil(frames.length * .95) - 1].toFixed(2), maxMs: +frames.at(-1).toFixed(2),
    above50Ms: frames.filter(t => t > 50).length, snippetReads: snippetReads - startReads }
}

window.checkFilters = async () => {
  const before = requests
  const dialog = document.querySelector('.filters')
  const open = () => document.querySelector('.filter-toggle').click()
  const field = (element, value) => {
    element.value = value
    element.dispatchEvent(new Event('input', { bubbles: true }))
  }
  const apply = dialog.querySelector('.filter-actions .primary')
  if (!dialog.open) open()
  await nextFrame()
  const choices = () => [...dialog.querySelectorAll('.type-choices button')].map(button => button.textContent.trim()).join()
  if (choices() !== 'PDF,DOCX,MD,LOG,无扩展名') throw Error('类型与当前项目不符')
  dialog.querySelector('.type-choices button:last-child').click()
  dialog.querySelector('.root-choices input').click()
  await nextFrame()
  if (choices() !== 'PDF,DOCX') throw Error('类型未按目录收窄')
  dialog.querySelectorAll('.type-choices button')[0].click()
  dialog.querySelectorAll('.type-choices button')[1].click()
  const [since, until] = dialog.querySelectorAll('[type=date]')
  field(since, '2026-06-03')
  field(until, '2026-06-14')
  const [min, max] = dialog.querySelectorAll('[inputmode=decimal]')
  field(min, '2')
  field(max, '1')
  await pause(200)
  if (!apply.disabled || !dialog.querySelector('[role=alert]') || requests !== before) throw Error('无效范围未拦截')
  field(max, '3')
  await nextFrame()
  apply.click()
  await pause(300)
  const chips = document.querySelectorAll('.applied span')
  if (chips.length !== 4 || result.length !== 1402 || requests !== before + 1) throw Error('筛选结果异常')
  open()
  await nextFrame()
  dialog.querySelector('.filter-actions button').click()
  dialog.querySelector('.filter-actions button:nth-child(2)').click()
  await pause(200)
  if (requests !== before + 1 || dialog.open) throw Error('取消后意外修改筛选')
  return { results: result.length, groups: chips.length, requests: requests - before,
    clipped: [...chips].filter(chip => chip.scrollWidth > chip.clientWidth).length }
}

window.checkColumns = async () => {
  const before = requests
  const el = selector => document.querySelector(selector)
  if (el('.summary .breakdown, .summary .toggle-preview')) throw Error('旧的分栏入口仍存在')
  const trigger = el('.column-toggle')
  trigger.click()
  await nextFrame()
  const [left, right] = document.querySelectorAll('#column-options input')
  const check = (facets, preview) => {
    if (left.checked !== facets || !!el('.facets') !== facets ||
        right.checked !== preview || !!el('.preview') !== preview) throw Error('分栏状态不一致')
    const list = el('.workspace .result-list > .scroll').getBoundingClientRect()
    if (facets && el('.facets').getBoundingClientRect().right > list.left + 1) throw Error('分布栏遮挡列表')
    if (preview && el('.preview').getBoundingClientRect().right > innerWidth + 1) throw Error('预览栏超出窗口')
  }
  check(true, true)
  left.click()
  await nextFrame()
  check(false, true)
  right.click()
  await nextFrame()
  check(false, false)
  left.click()
  await nextFrame()
  check(true, false)
  right.click()
  await nextFrame()
  check(true, true)
  right.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await nextFrame()
  if (trigger.getAttribute('aria-expanded') !== 'false' || document.activeElement !== trigger || requests !== before) throw Error('分栏交互错误')
  return { combinations: 4, searches: requests - before }
}

window.checkHideSimilar = async () => {
  if (document.querySelector('.filters .hide-similar, .facets .dupes')) throw Error('残留旧的去重入口')
  const checkbox = document.querySelector('.facets .hide-similar input')
  if (checkbox.checked) throw Error('默认应显示全部结果')
  checkbox.click()
  await pause(350)
  const chip = document.querySelector('[aria-label="移除筛选 隐藏重复"]')
  if (!chip || !hideSimilar || !document.querySelector('.facets .hide-similar input').checked) throw Error('未应用隐藏重复')
  chip.click()
  await pause(350)
  if (hideSimilar || document.querySelectorAll('.applied span').length !== 4) throw Error('移除隐藏重复时影响其他条件')
  return { applied: true, restored: true }
}

window.checkOrdering = async () => {
  const field = document.querySelector('.searchbox input')
  const press = key => field.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
  const currentName = () => document.querySelector('.current .filename strong')?.title
  const select = document.querySelector('.ordering select')
  const direction = document.querySelector('.ordering button')
  const options = [...select.options].map(option => option.value)
  if (options.join() !== 'score,size,mtime,type' || select.value !== 'score' ||
      select.selectedOptions[0].textContent !== '匹配度' || direction.textContent.trim() !== '降序') {
    throw Error('初始排序应为匹配度降序')
  }
  field.focus()
  for (let i = 0; i < 10; i++) press('ArrowDown')
  press('ArrowUp')
  await pause(120)
  const name = currentName()
  const keyboardIndex = +document.querySelector('.current').dataset.index
  if (keyboardIndex !== 9) throw Error('上下键异常')
  let checked = 0
  const check = async () => {
    await nextFrame()
    await nextFrame()
    await nextFrame()
    const y = document.querySelector('.current')?.getBoundingClientRect()
    const view = document.querySelector('.scroll').getBoundingClientRect()
    if (!y || y.top < view.top - 1 || y.bottom > view.bottom + 1 || currentName() !== name) {
      throw Error('排序后选中结果丢失')
    }
    checked++
  }
  for (const sort of ['size', 'mtime', 'type', 'score']) {
    select.value = sort
    select.dispatchEvent(new Event('change', { bubbles: true }))
    await check()
    if (select.value !== sort) throw Error('排序字段异常')
    direction.click()
    await check()
  }
  return { checked, keyboardIndex, options }
}

// 在刚载入的页面上用模拟目录选择器和项目快照验证界面命令，不调用系统文件管理器。
window.checkRestrictedFolders = async () => {
  const el = selector => document.querySelector(selector)
  const folders = roots.map((root, i) => ({ ...root, unreadable: i }))
  updateStatus({ ...statusFixture, roots: folders, generation: 2 })
  await nextFrame()
  const trigger = el('footer .unreadable-count')
  if (trigger?.innerText !== '跳过 3 项' || el('aside[role=status]')) throw Error('子目录受限时应保留项目在线状态')
  trigger.click()
  await nextFrame()
  const labels = [...document.querySelectorAll('.project-entry small')].map(node => node.innerText)
  if (labels.join() !== '跳过 1 项,跳过 2 项' || el('.rebuild').disabled) throw Error('文件夹跳过统计错误')
  el('.project-actions .primary').click()
  updateStatus({ ...statusFixture, generation: 3 })
  await nextFrame()
  if (el('footer .unreadable-count')) throw Error('恢复访问后仍提示跳过')
}

window.checkProjects = async () => {
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const el = selector => document.querySelector(selector)
  const click = async selector => {
    el(selector).click()
    await nextFrame()
  }
  const type = async (selector, value) => {
    const field = el(selector)
    field.value = value
    field.dispatchEvent(new Event('input', { bubbles: true }))
    await nextFrame()
  }
  const project = { id: 2, name: '档案整理', roots: [4, 5, 6] }
  const expected = ['/sample/甲 组', '/sample/乙', '/sample/丙']
  const projectRoots = expected.map((path, i) => ({ id: i + 4, path, label: path.split('/').at(-1), excludes: [] }))
  const projects = [...statusFixture.projects, project]
  let saves = 0
  let switches = 0
  let chosen = 0
  core.invoke = async (command, args) => {
    if (command === 'choose_folders') {
      chosen++
      return expected.slice(1)
    }
    if (command !== 'change_project') return invoke(command, args)
    const edit = args.edit
    if (edit.action === 'save' && edit.id === null && edit.name === project.name
      && JSON.stringify(edit.paths) === JSON.stringify(expected)) {
      saves++
      updateStatus({ ...statusFixture, projects, roots: projectRoots, projectId: 2, indexed: 9, generation: 2 })
    } else if (edit.action === 'select' && edit.id === 1) {
      switches++
      updateStatus({ ...statusFixture, projects, generation: 3 })
    } else throw Error('项目请求错误')
  }
  try {
    await click('.folder')
    await click('.project-menu .manage')
    await click('.new-project')
    await type('.project-fields input', project.name)
    await type('#paths', '"/sample/甲 组"\n/sample/乙\n/sample/乙')
    await click('.project-fields button')
    if (el('#paths').value !== expected.join('\n')) throw Error('批量选择合并错误')
    await click('.project-actions .primary')
    if (el('.folder span').innerText !== project.name || !el('footer').innerText.includes('9')) throw Error('项目切换失败')
    await click('.folder')
    await click('.project-menu .manage')
    if (document.querySelectorAll('.project-entry').length !== 3 || !el('.project-roots').innerText.includes('甲 组')) throw Error('文件夹清单错误')
    await click('.project-list button')
    if (!el('.project-roots').innerText.includes('项目文档') || el('.project-roots').innerText.includes('甲 组')) throw Error('项目切换串目录')
    await click('.project-row + .project-row button')
    await type('#paths', '/sample/临时')
    await click('.project-actions button')
    if (saves !== 1 || switches !== 1 || chosen !== 1 || !el('.project-list')) throw Error('取消操作错误')
    return { saves, switches, chosen, paths: expected.length, projects: document.querySelectorAll('.project-list button').length }
  } finally {
    core.invoke = invoke
  }
}

function mockPreview(id) {
  const ext = rows[id - 1].ext
  const parts = [
    '年度采购安排',
    '项目组已确认首批采购清单，各部门将在月底前完成设备验收。',
    '本期😀预算覆盖设备采购、运输和安装费用。财务组将在验收完成后统一办理付款。',
    '执行情况',
    '样品已交付，设备按计划分批到货。下一步将核对发票、合同和验收记录。',
    '下季度预算将根据执行情况调整。',
  ]
  const kind = { docx: 'paragraph', pdf: 'page', pptx: 'slide', md: 'line', xlsx: 'cell' }[ext]
  const locs = []
  let text = ''
  for (const [i, part] of parts.entries()) {
    const start = text.length
    text += part + (i === parts.length - 1 ? '' : '\n')
    const loc = { start, end: text.length, kind }
    if (kind === 'paragraph') {
      if (i === 0 || i === 3) loc.heading = i ? 2 : 1
      loc.label = '第 ' + (i+1) + ' 段'
    } else if (kind === 'line') loc.label = String(i + 1)
    else if (kind === 'cell') loc.label = '采购!B' + (i+5)
    else {
      loc.page = i < 3 ? 0 : 1
      loc.label = '第 ' + (loc.page + 1) + (kind === 'slide' ? ' 张幻灯片' : ' 页')
    }
    locs.push(loc)
  }
  return { text, locs, marks: [...text.matchAll(/预算/g)].map(m => [m.index, m.index+2]), ordinals: [0, 1],
    offset: 0, more: false, partial: false }
}

function checkPreviewWidth() {
  const width = selector => document.querySelector(selector).getBoundingClientRect().width
  const results = width('.workspace .result-list > .scroll')
  const preview = width('.workspace > .preview')
  const available = width('.workspace') - width('.splitter')
  if (Math.abs(results - available * .65) > 1 || Math.abs(preview - available * .35) > 1 ||
      document.querySelector('.splitter').getAttribute('aria-valuenow') !== '65') throw Error('默认分栏比例错误')
  for (const tools of document.querySelectorAll('.preview-head, .preview-tools, .pdf-tools')) {
    if (tools.scrollWidth > tools.clientWidth + 1) throw Error('预览工具栏溢出')
  }
  return [results, preview]
}

// 先运行 checkComposition，并等首轮查询完成。
window.checkPreview = async () => {
  const el = selector => document.querySelector(selector)
  const frames = async () => { await nextFrame(); await nextFrame() }
  const press = async (key, shiftKey = false) => {
    el('.searchbox input').dispatchEvent(new KeyboardEvent('keydown', { key, shiftKey, bubbles: true }))
    await frames()
  }
  const assertFocus = ordinal => {
    const mark = el('.reader mark.focus')
    const rect = mark?.getBoundingClientRect()
    const box = el('.reader').getBoundingClientRect()
    if (!mark || mark.textContent !== '预算' || rect.top < box.top - 1 || rect.bottom > box.bottom + 1
      || el('.jump span').textContent !== ordinal + ' / 2') throw Error('预览定位错误')
  }
  const core = window.__TAURI__.core
  const invoke = core.invoke
  let opened = 0
  let revealed = 0
  let release
  core.invoke = async (command, args) => {
    if (command === 'open_file') { opened++; return }
    if (command === 'reveal_file') { revealed++; return }
    if (command === 'preview' && args.fileId === 3) await new Promise(done => { release = done })
    return invoke(command, args)
  }
  try {
    const widths = checkPreviewWidth()
    assertFocus(1)
    await press('F3')
    assertFocus(2)
    await press('F3')
    assertFocus(1)
    await press('F3', true)
    assertFocus(2)
    el('.jump button').click()
    await frames()
    assertFocus(1)
    el('.result[data-index="1"]').click()
    await frames()
    assertFocus(1)
    if (!el('.reader [aria-level="1"]') || opened) throw Error('单击未预览标题')
    const displayed = el('.preview-head strong').innerText
    await press('ArrowDown')
    if (el('.preview-head strong').innerText !== displayed || !el('.reader [aria-level="1"]')) throw Error('预览替换过早')
    if (el('.preview-head button:enabled') || !el('.preview[inert]')) throw Error('读取期间仍可操作旧文件')
    await pause(165)
    if (!el('.preview-wait') || el('.preview-head strong').innerText !== displayed || !el('.reader [aria-level="1"]')) throw Error('慢读取提示或预览内容错误')
    await press('ArrowDown')
    release()
    await frames()
    assertFocus(1)
    if (!el('.reader [role=table]') || !el('.preview-tools').textContent.includes('采购!B7')) throw Error('迟到的预览覆盖当前单元格')
    await press('F3')
    assertFocus(2)
    if (!el('.preview-tools').textContent.includes('采购!B10')) throw Error('单元格跳转错误')
    await press('Enter')
    el('.preview-head button[aria-label="在文件夹中显示"]').click()
    await frames()
    if (opened !== 1 || revealed !== 1) throw Error('文件操作未发送')
    el('.column-toggle').click()
    await frames()
    el('#column-options label:last-child input').click()
    await frames()
    if (el('.reader')) throw Error('预览未收起')
    el('#column-options label:last-child input').click()
    el('.column-toggle').click()
    await frames()
    assertFocus(1)
    const bar = el('.splitter')
    checkPreviewWidth()
    const width = el('.scroll').clientWidth
    bar.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }))
    await frames()
    if (el('.scroll').clientWidth >= width) throw Error('分隔条未调整')
    bar.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    await frames()
    checkPreviewWidth()
    return { opened, revealed, jump: true, staleIgnored: true, table: true, heading: true, resize: true, widths }
  } finally {
    core.invoke = invoke
  }
}

// 模拟长文的连续窗口。按实际 UTF-16 长度校验续读请求，并检查两端淘汰和折返。
window.checkLongPreview = async () => {
  const el = selector => document.querySelector(selector)
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const chunks = []
  let offset = 0
  for (let i = 0; i < 6; i++) {
    const matched = i === 1 || i === 4
    const text = '资料😀\n'.repeat(36) + (matched ? '项目预算' : '项目进展') + '\n年度计划'.repeat(40)
    const a = text.indexOf('预算')
    chunks.push({ offset, text, more: i < 5, partial: false,
      ordinals: matched ? [i === 1 ? 0 : 1] : [], marks: matched ? [[a, a + 2]] : [],
      locs: [{ start: 0, end: text.length, kind: 'page', label: '第 ' + (i + 1) + ' 页', page: i }] })
    offset += text.length
  }
  let jumps = 0
  const requests = []
  core.invoke = async (command, args) => {
    if (command !== 'preview') return invoke(command, args)
    if (!args.direction) {
      jumps++
      return chunks[args.hitIndex === 1 ? 4 : 1]
    }
    const before = args.direction === 'before'
    const found = chunks.findIndex(p => (before ? p.offset + p.text.length : p.offset) === args.around)
    requests.push(found)
    if (found < 0) throw Error('续读偏移错误')
    return chunks[found]
  }
  const wait = async () => { for (let i = 0; i < 5; i++) await nextFrame() }
  try {
    el('.result[data-index="0"]').click()
    await wait()
    el('.jump button:last-child').click()
    await wait()
    if (el('.preview-tools > span').textContent !== '第 5 页' || el('mark.focus')?.textContent !== '预算') throw Error('跨窗口跳转错误')
    const box = el('.reader')
    const check = async (before, index) => {
      box.scrollTop = before ? 0 : box.scrollHeight
      await wait()
      const mounted = [...box.querySelectorAll('.preview-page')]
      if (requests.at(-1) !== index || mounted.length > 3 || !mounted.some(p => +p.dataset.offset === chunks[index].offset)) {
        throw Error('长文拼接错误')
      }
    }
    await check(false, 5)
    await check(true, 3)
    await check(true, 2)
    await check(true, 1)
    await check(true, 0)
    await check(false, 3)
    return { jumps, requests, mounted: box.querySelectorAll('.preview-page').length }
  } finally {
    core.invoke = invoke
  }
}

// 先运行 checkComposition。用真实解析器生成的页图逐像素核对界面框的位置。
window.checkPdfView = async (keep = false) => {
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const el = selector => document.querySelector(selector)
  const frames = async () => { await nextFrame(); await nextFrame() }
  const click = async selector => { el(selector).click(); await frames() }
  const press = async shiftKey => {
    el('.searchbox input').dispatchEvent(new KeyboardEvent('keydown', { key: 'F3', shiftKey, bubbles: true }))
    await frames()
  }
  const results = []
  const verify = async (page, focus) => {
    checkPreviewWidth()
    const img = el('.pdf-paper img')
    await img.decode()
    const rect = img.getBoundingClientRect()
    const marks = [...document.querySelectorAll('.pdf-paper i')].map(i => i.getBoundingClientRect())
    if (marks.length !== window.samplePages[page].marks.length ||
        document.querySelectorAll('.pdf-paper i.focus').length !== focus ||
        el('.pdf-tools span').innerText !== (page+1) + ' / 3') throw Error('框数、页码或当前命中错误')
    const canvas = document.createElement('canvas')
    const w = canvas.width = img.naturalWidth
    const h = canvas.height = img.naturalHeight
    const ctx = canvas.getContext('2d')
    ctx.drawImage(img, 0, 0)
    const pixels = ctx.getImageData(0, 0, w, h).data
    let ink = 0
    let missed = 0
    for (let k = 0; k < w*h; k++) {
      if (pixels[k*4] > 100) continue
      ink++
      const x = rect.left + (k%w + .5)*rect.width/w
      const y = rect.top + (Math.floor(k/w) + .5)*rect.height/h
      if (!marks.some(b => b.left-1 <= x && x <= b.right+1 && b.top-1 <= y && y <= b.bottom+1)) missed++
    }
    if (!ink || missed) throw Error('高亮未覆盖页面文字 ' + missed + '/' + ink)
    results.push([page + 1, marks.length, focus, ink, missed])
  }
  let fail = false
  core.invoke = async (cmd, args) => {
    if (cmd === 'preview') {
      const data = mockPreview(args.fileId)
      for (const loc of data.locs) if (loc.page === 1) loc.page = 2
      return data
    }
    if (cmd === 'page_image') {
      if (fail) throw '原文件不可用'
      args.onCount.onmessage(3)
      return Uint8Array.from(atob(window.samplePages[args.page].bytes), c => c.charCodeAt(0)).buffer
    }
    if (cmd === 'page_marks') return window.samplePages[args.page].marks
    return invoke(cmd, args)
  }
  try {
    await click('.result[data-index="1"]')
    if (el('.view-mode')) throw Error('非 PDF 显示了原页切换')
    await click('.result[data-index="0"]')
    await click('.view-mode button:last-child')
    await verify(0, 2)
    await click('[aria-label="放大"]')
    await verify(0, 2)
    await click('[aria-label="下一页"]')
    await verify(1, 1)
    await press(false)
    await verify(2, 1)
    await press(true)
    await verify(0, 2)
    fail = true
    await click('[aria-label="下一页"]')
    if (!el('.pdf-viewport [role=alert]') || el('.pdf-paper')) throw Error('离线未清除旧页')
    fail = false
    await click('.pdf-viewport button')
    await verify(1, 1)
    await click('[aria-label="上一页"]')
    if (!keep) await click('.view-mode button:first-child')
    return results
  } finally {
    core.invoke = invoke
  }
}

// 从空白查询开始，检查六种状态、后台设置和索引控制。消息只含合成数据。
window.checkDesktop = async () => {
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const el = selector => document.querySelector(selector)
  const wait = async () => { await nextFrame(); await nextFrame() }
  const click = async selector => {
    if (!el(selector) || el(selector).disabled) throw Error('按钮不可用 ' + selector)
    el(selector).click()
    await wait()
  }
  const has = (selector, text) => {
    if (!el(selector)?.innerText.includes(text)) throw Error('未显示 ' + text)
  }
  const field = el('.searchbox input')
  const type = async value => {
    field.value = value
    field.dispatchEvent(new Event('input', { bubbles: true }))
    await pause(250)
    await wait()
  }
  const generation = (() => { let n = 2; return () => ++n })()
  const publish = async data => {
    updateStatus({ ...statusFixture, ...data, generation: generation() })
    await wait()
  }
  let saved = { language: 'zh-CN', background: false, shortcut: '' }
  let attempts = 0
  let controls = 0
  let searches = 0
  const record = async (code, key) => {
    el('#hotkey').dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key, code, altKey: true, shiftKey: true }))
    await wait()
  }
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings') return saved
    if (cmd === 'set_settings') {
      if (args.patch.shortcut === 'Alt+Shift+X') throw '快捷键已被占用'
      saved = { ...args.patch }
      return saved
    }
    if (cmd === 'index_current') return sendIndex('current', [[1,'材料/进度.pdf'],[2,'复核.txt'],[99,'其他项目.txt']])
    if (cmd === 'pause_index' || cmd === 'resume_index') {
      controls++
      return sendIndex('paused', cmd === 'pause_index')
    }
    if (cmd === 'list_files') return args.failed && attempts === 0 ? [{ id: 7, root: 1, name: '失败.pdf', relative: '失败.pdf', failure: 'password' }] : []
    if (cmd === 'retry_file') {
      if (args.fileId !== 7) throw Error('重试文件错位')
      attempts++
      return publish({ indexed: 2, failed: [] })
    }
    if (cmd === 'search') {
      searches++
      const send = (event, data) => args.onEvent.onmessage({ event, data })
      if (args.req.regex && args.req.text === '(') return send('failed', { code: 'invalid_query', message: '正则表达式有误' })
      const offline = args.req.text === '预算'
      send('started', { candidates: 1 })
      if (offline) send('batch', { hits: [{ ...rows[0], offline: true }], verified: 1 })
      return send('done', { order: offline ? [1] : [], scores: offline ? [1] : [], elapsedMs: 9 })
    }
    return invoke(cmd, args)
  }
  try {
    await publish({ projects: [], projectId: null, roots: [], indexed: 0 })
    has('.empty', '从一个项目开始')
    await publish({ indexing: true, indexed: 0 })
    has('.empty', '正在扫描文件夹')
    sendIndex('progress', [[1, 5, 10], [2, 2, 6], [99, 200, 200]])
    await wait()
    has('.empty', '正在建立索引')
    if (el('.empty progress').value !== 7 || el('.empty progress').max !== 16) throw Error('进度串项目')
    el('.empty h2').dispatchEvent(new MouseEvent('mouseenter'))
    await wait()
    has('.current-files', '材料/进度.pdf')
    if (el('.current-files').getBoundingClientRect().bottom > el('.empty progress').getBoundingClientRect().top) throw Error('文件提示遮挡进度条')
    has('.current-files', '复核.txt')
    if (el('.current-files').textContent.includes('其他项目')) throw Error('当前文件串项目')
    await click('[aria-label="暂停索引"]')
    if (document.querySelector('.current-files')) throw Error('暂停后残留文件名')
    has('.empty', '索引已暂停')
    await click('[aria-label="继续索引"]')
    await publish({ indexed: 1, indexing: true })
    await type('无匹配')
    has('.empty', '没有找到匹配的文件')
    has('aside', '索引未完成')
    await click('nav label:first-child input')
    await type('(')
    has('.empty', '正则表达式有误')
    await type('预算')
    has('.preview-tools', '离线预览')
    if (!el('.view-mode button:last-child').disabled || !el('.reader mark')) throw Error('离线预览错误')
    const before = searches
    sendIndex('progress', [[1, 8, 16]])
    await pause(210)
    el('.index-progress span').dispatchEvent(new MouseEvent('mouseenter'))
    await wait()
    has('.current-files', '复核.txt')
    el('.index-progress span').dispatchEvent(new MouseEvent('mouseleave'))
    await wait()
    if (document.querySelector('.current-files')) throw Error('移开后残留文件名')
    if (searches !== before || !el('.reader mark')) throw Error('上报进度打断搜索')
    await type('')
    await publish({ indexed: 1, failed: [[7, 'password']] })
    await click('.failed-count')
    has('.catalog', '失败.pdf')
    has('.catalog', '需要密码')
    await click('.catalog article > button')
    has('.catalog', '没有未索引文件')
    await click('.catalog .heading button')
    await click('.show-settings')
    if (el('.settings').textContent.includes('默认显示分布栏')) throw Error('设置里仍有分布栏开关')
    if (el('#hotkey').value || el('.settings .background input').checked || el('.proxy input').checked) throw Error('默认设置错误')
    const verify = '.search-settings .verify input'
    if (!el(verify).checked) throw Error('复核出处默认值错误')
    await click('[data-group=search]')
    await click(verify)
    await click('[data-group=models]')
    await click('.proxy input')
    await click('[data-group=general]')
    await click('.settings .actions button')
    await click('.show-settings')
    if (el('.proxy input').checked || !el(verify).checked) throw Error('取消后代理或复核设置被覆盖')
    await click('[data-group=search]')
    await click(verify)
    await click('[data-group=models]')
    await click('.proxy input')
    await click('[data-group=general]')
    const mac = navigator.platform.includes('Mac')
    if (!!el('.settings .dock') !== mac || !el('[value="color"]').checked) throw Error('图标默认值错误')
    await click('.settings .background input')
    await click('.choice label:last-child')
    if (mac) await click('.dock input')
    await record('KeyR', 'r')
    await click('.settings .primary')
    if (!saved.systemProxy || !saved.background || saved.shortcut !== 'Alt+Shift+R') throw Error('设置保存失败')
    if (saved.trayStyle !== 'monochrome' || saved.hideDock !== mac) throw Error('图标设置保存失败')
    await click('.show-settings')
    if (!el('[value="monochrome"]').checked || (mac && !el('.dock input').checked)) throw Error('图标设置丢失')
    if (!el('.proxy input').checked || el(verify).checked || saved.answers.verify !== false) throw Error('系统代理或复核设置丢失')
    await click('[data-group=models]')
    await click('.proxy input')
    await click('[data-group=general]')
    await record('KeyX', 'x')
    await click('.settings .primary')
    has('.settings [role=alert]', '快捷键已被占用')
    if (!saved.systemProxy || saved.shortcut !== 'Alt+Shift+R') throw Error('冲突后覆盖了旧设置')
    await click('.choice label:first-child')
    if (mac) await click('.dock input')
    await click('.capture button')
    await click('.settings .primary')
    if (saved.systemProxy || saved.shortcut || saved.hideDock || saved.trayStyle !== 'color') throw Error('恢复默认图标或清除快捷键失败')
    el('.show-settings').focus()
    window.dispatchEvent(new Event('rabsou-show'))
    await wait()
    await wait()
    if (el('footer .startup') || /(?:启动|唤出) \d+ ms/.test(el('footer').innerText)) throw Error('底栏仍显示启动或唤出时间')
    if (document.activeElement !== field || controls !== 2 || attempts !== 1) throw Error('唤出焦点或索引控制错误')
    return { states: 6, project: [7, 16], controls, attempts, settings: true, proxy: true, conflict: true, focus: true, iconModes: 2, dock: mac }
  } finally {
    core.invoke = invoke
  }
}

window.checkPrivacy = async () => {
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, value, event = 'input') => {
    el(s).value = value
    el(s).dispatchEvent(new Event(event, { bubbles: true }))
    await nextFrame()
  }
  const mode = () => el('.modes input:checked').value
  const endpoint = 'https://mock.external.test/ocr'
  await click('footer .local')
  if (!el('.privacy').open || mode() !== 'off' || !el('.modes input').disabled) throw Error('默认外发规则错误')
  await set('#image-service', 'http', 'change')
  await set('#ocr-address', endpoint)
  if (mode() !== 'manual') throw Error('首次配置应逐次确认')
  await click('.modes [value=auto]')
  await set('.rule select', 'off', 'change')
  await click('.privacy .primary')
  if (privacy.policy.global !== 'auto' || privacy.roots[0].mode !== 'off' || !el('.local.automatic')) throw Error('保存失败')
  await click('footer .local')
  if (el('.rule select').value !== 'off') throw Error('目录规则丢失')
  await set('#ocr-address', endpoint + '/new')
  if (mode() !== 'manual') throw Error('新地址继承自动发送')
  await click('.privacy .heading button')
  if (!el('.privacy article').innerText.includes('2 页')) throw Error('外发记录不完整')
  await click('.privacy .heading button')
  await set('#ocr-address', '')
  await set('#image-service', 'local:medium', 'change')
  await click('.privacy .primary')
  const notice = { endpoint, purpose: 'ocr', files: [{ name: '合成图片', pages: [1], text: null }] }
  pushNotice({ ...notice, requestId: 1 })
  pushNotice({ ...notice, requestId: 2, purpose: 'chat', files: [{ name: '合成段落', pages: [], text: '<img>资料' }] })
  await nextFrame()
  if (!el('.consent').open || !el('.consent').innerText.includes('第 2 页')) throw Error('缺少确认页码')
  el('.consent').dispatchEvent(new Event('cancel', { cancelable: true }))
  await nextFrame()
  if (el('.consent img') || !el('.consent').innerText.includes('<img>资料')) throw Error('正文应按纯文本展示')
  await click('.consent .primary')
  pushNotice({ ...notice, requestId: 3 })
  await nextFrame()
  pushNotice({ ...notice, requestId: 3, closed: true })
  await nextFrame()
  if (el('.consent').open || JSON.stringify(decisions.slice(-2)) !== '[[1,false],[2,true]]') throw Error('请求串号或过期')
  return { modes: 3, folders: privacy.roots.length, decisions: decisions.slice(-2), expired: true, audit: true }
}

function checkInsets(selector) {
  const dialog = document.querySelector(selector)
  const bounds = dialog.getBoundingClientRect()
  const scroll = [...dialog.querySelectorAll('.scroll')].find(item => item.getClientRects().length)
  if (dialog.scrollWidth > dialog.clientWidth || scroll.scrollWidth > scroll.clientWidth
    || bounds.top < 0 || bounds.bottom > innerHeight) throw Error('设置页超出窗口 ' + selector)
  for (const item of dialog.querySelectorAll('button, select, textarea, input, code, progress')) {
    const rect = item.getBoundingClientRect()
    if (rect.width && (rect.left < bounds.left + 12 || rect.right > bounds.right - 12)) throw Error('控件超出边距 ' + item.tagName)
  }
  const actions = dialog.querySelector('.actions').getBoundingClientRect()
  if (actions.top < scroll.getBoundingClientRect().bottom - 1 || actions.bottom > bounds.bottom) throw Error('底部按钮被遮挡')
}

function missingOcrModels() {
  const models = ['medium', 'small', 'bge-small-zh-v1.5', 'multilingual-e5-small'].map((id, i) => ({
    id, name: i < 2 ? 'PP-OCRv6 ' + id : id, kind: i < 2 ? 'ocr' : 'embedding', source: 'builtin', state: 'missing',
    checked: false, total: 24000000, received: 0,
    assets: (i < 2 ? ['det.onnx', 'rec.onnx', 'dictionary.txt'] : ['model_int8.onnx', 'tokenizer.json']).map(name => ({ name })),
    preset: i < 2 ? null : { pooling: i === 2 ? 'cls' : 'mean', queryPrefix: 'query: ', passagePrefix: 'passage: ', maxTokens: 512 },
  }))
  return { ocr: 'medium', embedding: null, models }
}

window.checkModels = async () => {
  const commands = window.__TAURI__.core
  const old = commands.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const select = async (kind, id) => {
    const field = el(kind === 'embedding' ? '#local-embedding' : '#' + kind + '-service')
    field.value = kind === 'embedding' ? id : 'local:' + id
    field.dispatchEvent(new Event('change'))
    await nextFrame()
  }
  const data = missingOcrModels()
  const config = structuredClone(privacy)
  const endpoint = 'https://vectors.example.test/v1'
  config.policy.embedding = { endpoint, model: 'original' }
  let downloads = 0, imports = 0, manual = 0, reject, files = 0
  commands.invoke = async (cmd, args) => {
    if (cmd === 'get_egress') return structuredClone(config)
    if (cmd === 'set_egress') {
      Object.assign(config, JSON.parse(JSON.stringify(args.edit)))
      return structuredClone(config)
    }
    if (cmd === 'open_model_page') {
      if (Object.keys(args).sort().join() !== 'id,kind' || args.id !== 'medium') throw Error('下载页面只接收模型标识')
      manual++
      return
    }
    if (cmd === 'local_models') return structuredClone(data)
    if (cmd === 'set_local_model') {
      data[args.kind] = args.id
      const model = data.models.find(m => m.id === args.id)
      if (model?.state === 'changed') model.state = 'ready'
      return structuredClone(data)
    }
    if (cmd === 'choose_model_file') return '/sample/test' + ++files
    if (cmd === 'add_custom_model') {
      imports++
      if (args.model.kind === 'ocr') {
        if (!args.model.copy || args.model.det !== '/sample/test3' || args.model.rec !== '/sample/test4' || args.model.dict !== '/sample/test5') throw Error('识别模型参数错误')
        data.models.push({ ...data.models[0], id: 'custom-123456789013', source: 'imported', name: args.model.name, state: 'ready', assets: [] })
        return structuredClone(data)
      }
      if (args.model.kind !== 'embedding' || args.model.options.pooling !== 'mean' || args.model.copy ||
        args.model.tokenizer !== '/sample/test2' || args.model.model !== '/sample/test1') throw Error('模型参数错误')
      data.models.push({ ...data.models[3], id: 'custom-123456789012', source: 'path', name: args.model.name, state: 'ready', preset: null, assets: [] })
      return structuredClone(data)
    }
    if (cmd === 'remove_model') {
      if (args.id !== data.models.at(-1).id) throw Error('移除模型错误')
      data.models.pop()
      data.embedding = null
      return structuredClone(data)
    }
    if (cmd === 'stop_download') { reject('已停止'); return }
    if (cmd === 'download_model') {
      const model = data.models.find(m => m.id === args.id && m.kind === args.kind)
      downloads++
      args.onEvent.onmessage({ name: model.assets[0].name, done: 100, total: 500 })
      if (downloads === 1) return new Promise((_, stop) => { reject = stop })
      model.state = 'ready'
      return structuredClone(data)
    }
    return old(cmd, args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=models]')
    checkInsets('.settings')
    await click('.open-models')
    await click('.models summary')
    await click('.open-download')
    if (manual !== 1 || downloads || imports || document.querySelectorAll('.models details[open] code').length !== 3)
      throw Error('手动下载错误')
    checkInsets('.models')
    if (el('.models .download').disabled || el('.models input, .models select')) throw Error('模型管理页应只保留管理操作')
    await click('.models .ocr .entry:nth-of-type(2) .download')
    checkInsets('.models')
    if (el('.models progress').position !== 0.2) throw Error('没有显示进度')
    await click('.models .transfer button')
    if (!el('.models [role=alert]')) throw Error('没有提示中断')
    await click('.models .ocr .entry:nth-of-type(2) .download')
    if (el('.models .ocr .entry:nth-of-type(2) .download') || downloads !== 2) throw Error('恢复失败')
    await click('.models .embedding .add')
    await click('.models .segmented label:last-child input')
    const name = el('.models form input[required]')
    name.value = '测试模型'
    name.dispatchEvent(new Event('input'))
    for (const pick of document.querySelectorAll('.models .pick')) { pick.click(); await nextFrame() }
    await click('.models .presets button:last-child')
    await click('.models .primary')
    if (downloads !== 2 || imports !== 1 || data.models.length !== 5) throw Error('离线导入异常')
    if (data.embedding !== null) throw Error('导入后自动切换向量模型')
    await click('.models .heading button')
    await click('.open-api')
    await click('.api-tabs [value=ocr]')
    if (el('#local-ocr, .local-choice') || el('.providers').textContent.includes('本地识别模型')) throw Error('识别模型仍然单列')
    for (const slot of ['image', 'embedded']) {
      const field = el('#' + slot + '-service')
      const [medium, small] = field.options
      if (medium.value !== 'local:medium' || !medium.disabled || !medium.textContent.includes('未安装') ||
        small.value !== 'local:small' || small.disabled || !small.textContent.includes('PP-OCRv6 small') ||
        field.value || !field.selectedOptions[0].disabled || field.querySelector('option[value=local]')) throw Error('识别模型顺序或安装状态错误')
    }
    await select('image', 'small')
    await select('embedded', 'medium')
    if (el('#image-service').value !== 'local:small' || el('#embedded-service').value !== 'local:small')
      throw Error('未安装的模型不应覆盖两处本地选择')
    await click('.api-tabs [value=embedding]')
    if (!el('#local-embedding option[value="bge-small-zh-v1.5"]').disabled) throw Error('未安装的向量模型可选')
    await select('embedding', 'custom-123456789012')
    if (el('#api-endpoint') || el('.vectors') || data.embedding !== null) throw Error('本地向量草稿影响了当前模型')
    await click('.privacy .actions button')
    if (data.ocr !== 'medium' || data.embedding !== null) throw Error('取消后更改了模型')
    await click('.open-api')
    await click('.api-tabs [value=embedding]')
    if (el('#local-embedding').value !== '' || !el('#api-endpoint')) throw Error('取消后未还原接口')
    if (Math.abs(el('#local-embedding').getBoundingClientRect().left - el('#api-endpoint').getBoundingClientRect().left) > 1)
      throw Error('向量设置控件未对齐')
    el('#api-endpoint').value = ''
    el('#api-endpoint').dispatchEvent(new Event('input'))
    await nextFrame()
    await select('embedding', 'custom-123456789012')
    await click('.api-tabs [value=ocr]')
    await select('embedded', 'small')
    await click('.privacy .primary')
    if (data.ocr !== 'small' || data.embedding !== 'custom-123456789012' || downloads !== 2) throw Error('保存后模型选择错误')
    await click('.open-api')
    await click('.api-tabs [value=embedding]')
    if (el('#local-embedding').value !== data.embedding || el('#api-endpoint')) throw Error('重开后本地模型丢失')
    await select('embedding', '')
    if (el('#api-endpoint')?.value !== endpoint || el('#api-model')?.value !== 'original') throw Error('未恢复原有向量接口')
    await click('.privacy .primary')
    if (data.embedding !== null) throw Error('未切换回接口向量模型')
    await click('.open-models')
    await click('.models .embedding .remove')
    await click('.models .confirm button:last-child')
    if (data.models.length !== 4 || data.embedding !== null) throw Error('移除记录错误')
    await click('.models .ocr .add')
    const ocrName = el('.models form input[required]')
    ocrName.value = '识别测试'
    ocrName.dispatchEvent(new Event('input'))
    for (const pick of document.querySelectorAll('.models .pick')) { pick.click(); await nextFrame() }
    await click('.models .primary')
    if (downloads !== 2 || imports !== 2 || !el('.models .ocr .entry:last-of-type .remove')) throw Error('识别导入异常')
    await click('.models .heading button')
    await click('.open-api')
    await click('.api-tabs [value=ocr]')
    if (el('#image-service').value !== 'local:small' || el('#embedded-service').value !== 'local:small')
      throw Error('未回显已保存的识别模型')
    if (el('#image-service').options[2].value !== 'local:custom-123456789013') throw Error('导入的模型应排在外部接口前')
    await select('image', 'custom-123456789013')
    await click('.privacy .primary')
    if (data.ocr !== 'custom-123456789013') throw Error('自定义识别模型选择错误')
    data.models.at(-1).state = 'changed'
    await click('.open-api')
    await click('.api-tabs [value=ocr]')
    await click('.confirm-model')
    await click('.privacy .primary')
    if (data.models.at(-1).state !== 'ready') throw Error('变化后的模型未确认')
    await click('.settings .actions button')
    return { imports, downloads, manual, files, progress: true, retry: true, removed: true, cancelled: true, restored: true, confirmed: true }
  } finally { commands.invoke = old }
}

window.checkPicture = async () => {
  const core = window.__TAURI__.core
  const old = core.invoke
  const ext = rows[0].ext
  const el = selector => document.querySelector(selector)
  const field = el('.searchbox input')
  let automatic = 0
  const models = missingOcrModels()
  core.invoke = async (cmd, args) => {
    if (cmd === 'local_models') return structuredClone(models)
    if (cmd === 'download_model') {
      if (args.id !== 'medium' || args.kind !== 'ocr') throw Error('默认应下载高精度模型')
      automatic++
      models.models[0].state = 'ready'
      return structuredClone(models)
    }
    if (cmd === 'preview') return { ...mockPreview(1), lowConfidence: [0] }
    if (cmd === 'page_image') {
      args.onCount.onmessage(1)
      return Uint8Array.from(atob(window.samplePages[0].bytes), c => c.charCodeAt(0)).buffer
    }
    if (cmd === 'page_marks') return window.samplePages[0].marks
    return old(cmd, args)
  }
  try {
    sendIndex('model', true)
    await nextFrame()
    if (automatic !== 1) throw Error('缺少首次识别模型请求')
    sendIndex('model', true)
    sendIndex('model', false)
    sendIndex('model', true)
    await nextFrame()
    if (automatic !== 1) throw Error('已就绪的模型不应重复下载')
    sendIndex('model', false)
    rows[0].ext = 'png'
    field.value = '扫描'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    await pause(390)
    if (!el('.preview-error')?.textContent.includes('识别结果可能不准')) throw Error('低置信度提示缺失')
    if (el('.view-mode button:last-child')?.textContent !== '原图') throw Error('没有原图预览')
    el('.view-mode button:last-child').click()
    await nextFrame()
    await nextFrame()
    await el('.pdf-paper img').decode()
    if (document.querySelectorAll('.pdf-paper i').length !== window.samplePages[0].marks.length) throw Error('图片高亮缺失')
    el('.view-mode button').click()
    await nextFrame()
    return { automatic, original: true, marked: true, lowConfidence: true }
  } finally {
    rows[0].ext = ext
    core.invoke = old
  }
}

window.checkProviders = async () => {
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, value) => {
    const input = el(s)
    input.value = value
    input.dispatchEvent(new Event(input.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    await nextFrame()
  }
  const core = window.__TAURI__.core
  const original = core.invoke
  const saved = []
  core.invoke = (command, args) => {
    if (command === 'set_credential') {
      if (args.value && !args.value.key) throw Error('没有密钥')
      saved.push(args.slot)
      return Promise.resolve()
    }
    return original(command, args)
  }
  try {
    await click('footer .local')
    await set('#image-service', 'baidu')
    await set('.keys input[type=password]', crypto.randomUUID())
    await set('.keys label:nth-child(2) input[type=password]', crypto.randomUUID())
    await click('.modes [value=auto]')
    await set('#pdf-service', 'mineru')
    if (!el('.privacy').textContent.includes('整份 PDF') || !el('.modes [value=manual]').checked) throw Error('未重置授权档位')
    await set('.pdf-select ~ .keys input', crypto.randomUUID())
    checkInsets('.privacy')
    await set('#pdf-service', 'uniparser')
    if (el('.pdf-select ~ .keys input').value) throw Error('密钥串用')
    await set('.pdf-select ~ .keys input', crypto.randomUUID())
    await click('.privacy .primary')
    if (privacy.policy.image !== 'baidu' || privacy.policy.pdf !== 'uniparser' || String(saved) !== 'image,pdf'
      || /"key"|"secret"/.test(JSON.stringify(privacy))) throw Error('密钥与普通设置没有隔离')
    pushNotice({ requestId: 17, endpoint: 'https://mineru.net/api/v4/file-urls/batch', purpose: 'pdf',
      files: [{ name: '测试.pdf', pages: [12], text: null }] })
    await nextFrame()
    if (!el('.consent').innerText.includes('整份 PDF · 12 页') || !el('.consent').innerText.includes('阿里云')) throw Error('整份文件说明错误')
    await click('.consent .actions button')
    if (String(decisions.at(-1)) !== '17,false') throw Error('拒绝失败')
    return { keysSeparate: true, manual: true, wholePdf: true }
  } finally { core.invoke = original }
}

window.checkCloudOcr = async () => {
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, value) => {
    const field = el(s)
    field.value = value
    field.dispatchEvent(new Event(field.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    await nextFrame()
  }
  const core = window.__TAURI__.core
  const original = core.invoke
  const before = structuredClone(privacy)
  const tokens = { image: crypto.randomUUID(), embedded: crypto.randomUUID(), pdf: crypto.randomUUID(), secret: crypto.randomUUID() }
  const saved = []
  core.invoke = async (command, args) => {
    if (command === 'set_credential') {
      const { slot, value } = args
      if (value?.key !== tokens[slot] || value.secret !== (slot === 'embedded' ? tokens.secret : '')) throw Error('服务凭据串用')
      saved.push(slot)
      return
    }
    if (command === 'credential_saved') return saved.includes(args.slot)
    if (command === 'set_egress' && Object.values(tokens).some(token => JSON.stringify(args).includes(token))) throw Error('密钥写入普通设置')
    return original(command, args)
  }
  try {
    await click('footer .local')
    for (const slot of ['image', 'embedded']) {
      const select = el('#' + slot + '-service')
      if (select.querySelector('[value=tencent]').label !== '腾讯通用文字识别'
        || select.querySelector('[value=deepseek]').label !== 'DeepSeek 文字识别') throw Error('识别服务名称错误')
    }
    await set('#image-service', 'tencent')
    await set('#image-key', tokens.embedded)
    await set('#image-secret', tokens.secret)
    await click('.modes [value=auto]')
    await set('#image-service', 'deepseek')
    if (el('#image-key').value || el('#image-secret') || el('#ocr-address') || !el('.modes [value=manual]').checked) throw Error('切换服务未清空凭据或重置规则')
    await set('#image-key', tokens.image)
    await set('#pdf-service', 'pages')
    if (el('#pdf-key') || !el('.providers').innerText.includes('仅发送需要识别的页面')) throw Error('扫描页未沿用图片配置')
    await set('#embedded-service', 'tencent')
    if (!el('#embedded-key').parentElement.innerText.includes('SecretId')
      || !el('#embedded-secret').parentElement.innerText.includes('SecretKey')) throw Error('腾讯凭据说明错误')
    await set('#embedded-key', tokens.embedded)
    await click('.privacy .primary')
    if (saved.length || !el('.privacy [role=alert]')?.textContent.includes('请填写完整的密钥')) throw Error('缺少密钥仍写入设置')
    await set('#embedded-secret', tokens.secret)
    await set('#pdf-service', 'deepseek')
    if (el('#pdf-key').value || !el('.providers .caution').innerText.includes('整份 PDF')) throw Error('整份 PDF 缺少单独确认')
    await set('#pdf-key', tokens.pdf)
    checkInsets('.privacy')
    await click('.privacy .primary')
    if (String(saved) !== 'image,embedded,pdf' || privacy.policy.image !== 'deepseek'
      || privacy.policy.embedded?.image !== 'tencent' || privacy.policy.pdf !== 'deepseek') throw Error('保存识别服务失败')
    await click('footer .local')
    await new Promise(resolve => setTimeout(resolve, 250))
    const inputs = [...document.querySelectorAll('.providers input[type=password]')]
    if (inputs.length !== 4 || inputs.some(input => input.value || !input.placeholder.includes('已保存'))) throw Error('重开时密钥状态错误')
    await click('.privacy .actions button')
    pushNotice({ requestId: 23, endpoint: 'https://api.deepseek.com/v1/tools/ocr', purpose: 'pdf',
      files: [{ name: '合成.pdf', pages: [8], text: null }] })
    await nextFrame()
    const notice = el('.consent').innerText
    if (!notice.includes('整份 PDF · 8 页') || !notice.includes('DeepSeek') || notice.includes('UniParser')) throw Error('外发确认的服务商或页数错误')
    await click('.consent .actions button')
    if (String(decisions.at(-1)) !== '23,false') throw Error('拒绝整份上传失败')
    return { saved, isolated: true, rejected: true }
  } finally { core.invoke = original; privacy = before }
}

window.checkOcrSpace = async () => {
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, value) => {
    const field = el(s)
    field.value = value
    field.dispatchEvent(new Event(field.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    await nextFrame()
  }
  const core = window.__TAURI__.core
  const original = core.invoke
  const before = structuredClone(privacy)
  const tokens = { image: crypto.randomUUID(), embedded: crypto.randomUUID(), pdf: crypto.randomUUID() }
  const endpoint = 'https://fixture.ocr.space/parse/image'
  const saved = []
  core.invoke = async (command, args) => {
    if (command === 'set_credential') {
      if (args.value?.key !== tokens[args.slot] || args.value.secret) throw Error('OCR.Space 凭据错误')
      saved.push(args.slot)
      return
    }
    if (command === 'set_egress' && Object.values(tokens).some(token => JSON.stringify(args).includes(token))) throw Error('识别密钥写入普通设置')
    return original(command, args)
  }
  try {
    await click('footer .local')
    for (const slot of ['image', 'embedded', 'pdf']) {
      await set('#' + slot + '-service', 'ocrspace')
      if (el('#' + slot + '-space-address').value || el('#' + slot + '-secret') || !el('.modes [value=manual]').checked) throw Error('免费版默认设置错误')
      await set('#' + slot + '-key', tokens[slot])
      if (slot !== 'image') {
        await click('.modes [value=auto]')
        await set('#' + slot + '-space-address', endpoint)
        if (el('#' + slot + '-key').value || !el('.modes [value=manual]').checked) throw Error('更改专用地址时沿用了原密钥或外发规则')
        await set('#' + slot + '-key', tokens[slot])
      }
    }
    if (!el('.providers .caution').innerText.includes('1 MB、3 页')) throw Error('缺少免费版 PDF 限制')
    checkInsets('.privacy')
    await click('.privacy .primary')
    if (String(saved) !== 'image,embedded,pdf' || privacy.policy.endpoint || privacy.policy.pdfEndpoint !== endpoint
      || privacy.policy.embedded.endpoint !== endpoint || privacy.policy.global !== 'manual') throw Error('OCR.Space 专用地址未按来源保存')
    await click('footer .local')
    if (el('#pdf-space-address').value !== endpoint || el('#embedded-space-address').value !== endpoint) throw Error('重开时专用地址错误')
    await set('#embedded-service', 'http')
    await set('#pdf-service', 'deepseek')
    if (el('#embedded-address').value || el('#pdf-space-address')) throw Error('更换服务保留了专用地址')
    await click('.privacy .actions button')
    pushNotice({ requestId: 24, endpoint, purpose: 'pdf', files: [{ name: '合成.pdf', pages: [3], text: null }] })
    await nextFrame()
    const notice = el('.consent').innerText
    if (!notice.includes('整份 PDF · 3 页') || !notice.includes('OCR.Space') || notice.includes('UniParser')) throw Error('OCR.Space 整份确认说明错误')
    await click('.consent .actions button')
    if (String(decisions.at(-1)) !== '24,false') throw Error('拒绝 OCR.Space 整份 PDF 失败')
    return { saved, free: true, pro: true, rejected: true }
  } finally { core.invoke = original; privacy = before }
}

window.checkDepth = async () => {
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const el = selector => document.querySelector(selector)
  const requests = []
  const folders = roots.map((r, i) => ({ ...r, images: i === 0 ? 4 : 0, scans: i === 1 ? 2 : 0 }))
  const ready = { ...statusFixture, generation: 11, roots: folders, partial: 2 }
  let hidden = false
  core.invoke = async (cmd, args) => {
    if (cmd === 'set_settings') {
      if (JSON.stringify(args.patch) !== '{"hideDeepPrompt":true}') throw Error('提示偏好混入其他设置')
      hidden = true
      return { hideDeepPrompt: true }
    }
    if (cmd === 'deep_parse') return requests.push(args.rootIds.join(','))
    if (cmd === 'rebuild_project') return requests.push('rebuild-' + args.generation)
    return invoke(cmd, args)
  }
  try {
    updateStatus({ ...ready, indexing: true })
    await nextFrame()
    if (el('.deep-prompt')) throw Error('首轮未完成')
    updateStatus(ready)
    await nextFrame()
    el('.notices > button').click()
    await nextFrame()
    const label = el('.deep-prompt').innerText
    if (!label.includes('4 张图片') || !label.includes('2 份')) throw Error('待识别数量错误')
    if (el('.deep-prompt button').textContent !== '不再提示') throw Error('提示按钮文案错误')
    el('.deep-prompt button').click()
    await nextFrame()
    if (!hidden || el('.deep-prompt') || requests.length) throw Error('关闭提醒时应只保存提示偏好')
    el('.folder').click()
    await nextFrame()
    el('.project-menu .manage').click()
    await nextFrame()
    if (el('.retry-folder') || el('.project-roots').innerText.includes('重试')) throw Error('文件夹仍有重试入口')
    el('.project-actions .rebuild').click()
    await nextFrame()
    updateStatus({ ...ready, generation: 12 })
    await nextFrame()
    if (requests[0] !== 'rebuild-11' || el('.deep-prompt')) throw Error('重建项目后重复提醒')
    updateStatus({ ...ready, roots: [{ ...folders[0], images: 5 }, { ...folders[1], scans: 3 }, { ...folders[2], offline: true, scans: 1 }] })
    await nextFrame()
    if (el('.deep-prompt')) throw Error('文件数变化后重复提醒')
    el('footer button[title="深度解析"]').click()
    await nextFrame()
    if (!el('.deep-prompt')?.innerText.includes('5 张图片')) throw Error('无法手动查看待解析文件')
    el('.deep-prompt .primary').click()
    await nextFrame()
    if (requests[1] !== '1,2' || el('.deep-prompt')) throw Error('深度解析范围错误')
    updateStatus({ ...ready, generation: 13 })
    await nextFrame()
    if (el('.deep-prompt')) throw Error('手动解析后恢复了自动提醒')
    return { hidden, rebuild: requests[0], confirmed: requests[1] }
  } finally { core.invoke = invoke }
}

window.checkApis = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, v) => {
    const item = el(s)
    item.value = v
    item.dispatchEvent(new Event(item.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    await nextFrame()
  }
  const keys = []
  const tested = []
  const addresses = []
  const marker = crypto.randomUUID()
  core.invoke = async (cmd, args) => {
    if (cmd === 'set_api_key') {
      if (args.key !== marker && args.key !== null) throw Error('密钥参数错误')
      addresses.push(args.spec.endpoint)
      keys.push(args.key === null ? 'remove' : args.kind)
      return
    }
    if (cmd === 'set_credential') {
      if (args.value.key !== marker) throw Error('视觉密钥参数错误')
      addresses.push(args.policy.endpoint)
      return
    }
    if (cmd === 'set_egress' && JSON.stringify(args).includes(marker)) throw Error('密钥泄漏到普通设置')
    if (cmd === 'test_endpoint') {
      tested.push(args.kind)
      return { elapsedMs: 42, dimensions: args.kind === 'embedding' ? 768 : null }
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=models]')
    checkInsets('.settings')
    await click('.open-api')
    if (el('#chat-protocol').value !== 'chat') throw Error('旧配置应默认使用对话补全')
    await set('#api-endpoint', 'https://one.example/v1')
    await click('.probe')
    if (tested.length || !el('.privacy [role=alert]')) throw Error('配置不完整时不应发送')
    await set('#api-model', 'chat')
    await set('#api-key', marker)
    await set('#api-endpoint', 'https://two.example/v1')
    if (el('#api-key').value) throw Error('新地址继承密钥')
    await set('#api-key', marker)
    await click('.probe')
    if (!el('.connected')?.textContent.includes('42 ms') || privacy.policy.global !== 'manual') throw Error('对话接口保存或测试错误')
    await click('.modes [value=auto]')
    await click('.api-tabs [value=embedding]')
    if (el('#chat-protocol') || el('#api-key').value || el('#api-model').value) throw Error('向量接口继承对话设置')
    await set('#api-endpoint', 'https://embed.example/v1')
    await set('#api-model', 'embedding')
    await set('#api-key', marker)
    await click('.probe')
    if (!el('.connected')?.textContent.includes('768 维') || privacy.policy.global !== 'manual') throw Error('向量接口测试或档位错误')
    checkInsets('.privacy')
    await click('.api-tabs [value=chat]')
    if (el('#api-model').value !== 'chat' || el('#api-key').value) throw Error('对话配置丢失或密码回显')
    await click('.api-fields .remove input')
    await click('.api-tabs [value=ocr]')
    await set('#image-service', 'vision')
    await set('#ocr-address', 'https://vision.example/v1/chat/completions')
    await set('.providers input[type=text]', 'vision')
    await click('.probe')
    if (tested.join() !== 'chat,embedding,vision' || keys.join() !== 'chat,embedding,remove') throw Error('接口或密钥串用')
    await set('.providers input[type=password]', marker)
    await set('#vision-protocol', 'responses')
    if (el('.providers input[type=password]').value || el('#ocr-address').value !== 'https://vision.example/v1/responses') throw Error('切换视觉协议未重置地址或密钥')
    await set('.providers input[type=password]', marker)
    await click('.probe')
    checkInsets('.privacy')
    await click('.api-tabs [value=chat]')
    if (el('#chat-protocol').value !== 'chat') throw Error('对话和视觉共用了协议')
    await click('.modes [value=auto]')
    await set('#api-key', marker)
    await set('#chat-protocol', 'responses')
    if (el('#api-key').value || !el('.modes [value=manual]').checked || el('#api-endpoint').value !== 'https://two.example/v1/responses') throw Error('切换协议未重置对话密钥、地址或档位')
    await set('#api-endpoint', 'https://two.example/v1/chat/completions')
    if (el('#chat-protocol').value !== 'chat') throw Error('完整地址未切换到 Chat Completions')
    await set('#api-endpoint', 'https://two.example/v1/responses/')
    if (el('#chat-protocol').value !== 'responses') throw Error('完整地址未切换到 Responses')
    await set('#api-endpoint', 'https://two.example/v1')
    await set('#api-key', marker)
    await click('.probe')
    if (tested.join() !== 'chat,embedding,vision,vision,chat' || privacy.policy.chat.endpoint !== 'https://two.example/v1/responses'
        || privacy.policy.endpoint !== 'https://vision.example/v1/responses'
        || addresses.at(-1) !== privacy.policy.chat.endpoint || addresses.at(-2) !== privacy.policy.endpoint) throw Error('测试与凭据未绑定同一地址')
    await click('.privacy .primary')
    await click('.open-api')
    if (el('#chat-protocol').value !== 'responses' || el('#api-key').value) throw Error('重开后对话协议丢失或密钥回显')
    await click('.api-tabs [value=ocr]')
    if (el('#vision-protocol').value !== 'responses') throw Error('重开后视觉协议丢失')
    await click('.privacy .primary')
    await click('.settings .actions button')
    return { tested, keys, manual: true, dimensions: 768, protocols: ['chat', 'responses'] }
  } finally { core.invoke = original }
}

window.checkNatural = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const question = '找上个月的水务方案或规划演示文稿，不要初稿'
  const input = el('.searchbox input')
  let calls = 0
  let last
  core.invoke = async (command, args) => {
    if (command === 'interpret_query') {
      if (Object.keys(args).sort().join() !== 'question,smart,today' || !args.smart || args.question !== question) throw Error('请求内容超出范围')
      if (++calls > 1) throw '模型返回的检索条件无效'
      updateStatus({ ...statusFixture, generation: statusFixture.generation + 1 })
      await nextFrame()
      if (!el('.interpret').disabled) throw Error('索引更新打断了智能找文件')
      el('.interpret').click()
      return { text: '水务 方案 OR 规划 -初稿', exts: ['pptx', 'ppt'], nameOnly: false, mtimeFrom: '2026-11-01', mtimeTo: '2026-11-30' }
    }
    if (command === 'search') last = args.req
    return original(command, args)
  }
  try {
    input.value = question
    input.dispatchEvent(new Event('input'))
    await nextFrame()
    if (calls) throw Error('输入触发外发')
    el('.interpret').click()
    await pause(220)
    if (last?.text !== '水务 方案 OR 规划 -初稿' || last.filter.exts.join() !== 'pptx,ppt'
        || !el('.interpreted') || last.filter.mtimeFrom !== +new Date(2026, 10, 1)) throw Error('没有正确应用条件')
    updateStatus({ ...statusFixture, generation: statusFixture.generation + 2 })
    await nextFrame()
    if (calls !== 1 || !el('.interpreted')) throw Error('同项目重复外发或丢失转换结果')
    el('.interpreted button').click()
    await nextFrame()
    if (input.value !== question || el('.applied')) throw Error('撤销失败')
    el('.interpret').click()
    await pause(200)
    if (!el('.interpreted')?.textContent.includes('关键词检索') || last.text !== question || last.regex || calls !== 2) throw Error('没有按原句回退')
    return { explicit: true, undo: true, fallback: true, calls }
  } finally { core.invoke = original }
}

window.checkVectors = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const calls = []
  privacy.policy.embedding = { endpoint: 'https://api.example.test/v1/embeddings', model: '合成向量' }
  privacy.embeddingId = 'mock'
  privacy.policy.global = 'manual'
  privacy.roots[1].mode = 'off'
  core.invoke = async (cmd, args) => {
    if (cmd !== 'set_embedding') return original(cmd, args)
    if (args.identity !== 'test-1' || args.model !== 'mock') throw Error('授权串用')
    calls.push(args.action)
    privacy.roots[0].vectors = args.action === 'disable' ? null : { model: 'mock', paused: args.action === 'pause' }
    sendIndex('vectors', { root: 1, model: 'mock', done: 1, total: 3, parts: 16, stopped: ['pause', 'disable'].includes(args.action) })
    return structuredClone(privacy)
  }
  try {
    await click('footer .local')
    await click('.api-tabs [value=embedding]')
    if (!document.querySelectorAll('.vectors .enable')[1].disabled || calls.length) throw Error('默认不应运行向量化')
    await click('.vectors .enable')
    if (!el('.vector-confirm').open || !el('.vector-confirm').innerText.includes('https://api.example.test')
      || !el('.vector-confirm').innerText.includes('全文')) throw Error('缺少全文确认')
    checkInsets('.vector-confirm')
    await click('.vector-confirm .actions button')
    if (calls.length) throw Error('取消后错误启用')
    await click('.vectors .enable')
    await click('.vector-confirm .primary')
    if (!el('.vectors').innerText.includes('16 段') || !el('footer .vector-state')) throw Error('缺少向量进度')
    await click('.vectors .pause')
    if (!el('.vectors').innerText.includes('已暂停') || el('footer .vector-state')) throw Error('没有暂停')
    await click('.vectors .resume')
    checkInsets('.privacy')
    await click('.vectors .disable')
    if (calls.join() !== 'enable,pause,resume,disable') throw Error('向量授权操作异常')
    await click('.privacy .actions button')
    return { calls, cancelled: true, off: true, progress: 16 }
  } finally { core.invoke = original }
}

window.checkAnswers = async (keep = false) => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const source = { offset: 13, id: '1', quotes: ['原文😀'], repeat: false, fileId: 2, name: '合成资料.pdf', location: '第 3 页', before: '上文\n', body: '合成原文😀<img>', after: '\n下文' }
  const text = '假设项目预计在六月交付[1]。另一句话缺少来源。这个编号无效[12]。'
  let phase = 'deliver', calls = 0, opened = 0, stopped = 0, late
  core.invoke = async (cmd, args) => {
    if (cmd === 'search') {
      args.onEvent.onmessage({ event: 'done', data: { total: 0, order: [], scores: [], elapsedMs: 1 } })
      return
    }
    if (cmd === 'interpret_query') return { text: '项目 交付', exts: ['pdf'], mtimeFrom: null, mtimeTo: null, nameOnly: false }
    if (cmd === 'stop_answer') { stopped++; return }
    if (cmd === 'open_file') { opened = args.fileId; return }
    if (cmd === 'ask') {
      if (args.req.queryId != null || args.req.filter.exts.join() !== 'pdf' || args.req.generation !== 1) throw Error('问答范围错误')
      calls++
      if (phase === 'fail') throw '未同意发送资料'
      args.onEvent.onmessage({ event: 'embedding' })
      args.onEvent.onmessage({ event: 'answering' })
      args.onEvent.onmessage({ event: 'delta', data: '回答中<svg>' })
      if (phase === 'wait') return new Promise(resolve => { late = resolve })
      await pause(75)
      const a = text.indexOf('。') + 1, b = text.lastIndexOf('这个')
      args.onEvent.onmessage({ event: 'verifying' })
      return { text, verified: 'done', sources: [source], semantic: true, blocked: 2, sentences: [
        { start: 0, end: a, ids: ['1'], verdict: 'partial' },
        { start: a, end: b, ids: [], verdict: 'unsupported' },
        { start: b, end: text.length, ids: [], verdict: 'unsupported' },
      ] }
    }
    return original(cmd, args)
  }
  try {
    const input = el('.searchbox input')
    input.value = '项目何时交付？'
    input.dispatchEvent(new Event('input'))
    await pause(220)
    await click('.ask')
    if (!el('.answers .reply')?.textContent.includes('回答中<svg>') || el('.answers .reply svg')) throw Error('流式回复错误')
    await pause(100)
    if (el('.answers .partial')?.textContent !== '部分' || document.querySelectorAll('.answers .missing').length !== 2 || document.querySelectorAll('.answers .citation').length !== 1
      || !el('.answers .blocked').textContent.includes('2 个段落')) throw Error('引用核对或外发过滤错误')
    if (keep) return true
    await click('.answers .citation')
    if (el('.answers mark').textContent !== source.quotes[0] || el('.answers img') || !el('.answers').textContent.includes('第 3 页')) throw Error('出处未跳转到原文')
    await click('.answers .primary')
    await click('.answers .back')
    await click('.answers .heading button')
    phase = 'fail'
    await click('.ask')
    if (!el('.answers [role=alert]')?.textContent.includes('未同意') || el('.answers .reply')) throw Error('拒绝外发后显示了回答')
    phase = 'wait'
    await click('.answers .primary')
    await click('.answers .heading button')
    late({ text, sources: [source] })
    await nextFrame()
    if (stopped !== 1 || el('.answers').open || el('.answers .reply') || opened !== 2) throw Error('取消或打开文件出错')
    return { calls, opened, stopped, cited: 1, unsupported: 2, blocked: 2 }
  } finally { core.invoke = original }
}

window.checkSummary = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const field = el('.searchbox input')
  const type = text => {
    field.value = text
    field.dispatchEvent(new Event('input'))
  }
  let queryId, rewrites = 0, requests = 0, closed = 0
  core.invoke = async (cmd, args) => {
    if (cmd === 'search') {
      queryId = args.req.queryId
      const data = { hits: rows.slice(0, 1), verified: 1 }
      args.onEvent.onmessage({ event: 'batch', data })
      args.onEvent.onmessage({ event: 'done', data: { total: 1, order: [1], scores: [1], elapsedMs: 1 } })
      return
    }
    if (cmd === 'interpret_query') { rewrites++; throw Error('不应改写已有结果') }
    if (cmd === 'close_conversation') { closed++; return }
    if (cmd === 'ask') {
      if (!queryId || args.req.queryId !== queryId || args.req.question !== field.value) throw Error('未绑定当前搜索')
      requests++
      args.onEvent.onmessage({ event: 'answering' })
      const text = '结果' + requests + '[1]。'
      return { text, conversation: args.req.conversation ?? args.req.id, turn: 1, sources: [{ id: '1', quotes: [], repeat: false, fileId: 1, name: '合成资料', body: '资料' }], blockedFiles: 1,
        sentences: [{ start: 0, end: text.length, ids: ['1'], verdict: 'supported' }] }
    }
    return original(cmd, args)
  }
  try {
    type('资料甲')
    await nextFrame()
    await click('.ask')
    await pause(230)
    if (requests !== 1 || !el('.answers .citation') || !el('.answers .blocked')?.textContent.includes('1 个文件')) throw Error('直接总结失败')
    await click('.answers .heading button')
    await click('.ask')
    if (requests !== 2 || closed !== 1 || el('.answers .reused')) throw Error('关闭后仍保留先前会话')
    await click('.answers .regenerate')
    if (requests !== 3 || el('.answers .reused') || !el('.answers .reply').textContent.includes('结果3')) throw Error('没有重新生成')
    await click('.answers .heading button')
    type('资料乙')
    await pause(220)
    await click('.ask')
    if (requests !== 4 || el('.answers .reused')) throw Error('错误复用不同问题')
    await click('.answers .heading button')
    await click('.show-settings')
    await click('[data-group=models]')
    await click('.settings .open-api')
    await click('.privacy .actions button')
    await click('.settings .actions button')
    await click('.ask')
    if (requests !== 5 || el('.answers .reused') || rewrites) throw Error('修改配置后未失效')
    await click('.answers .heading button')
    updateStatus({ ...statusFixture, generation: 2 })
    await pause(220)
    await click('.ask')
    if (requests !== 6 || el('.answers .reused')) throw Error('索引更新后复用了旧回答')
    await click('.answers .heading button')
    type('资料丙')
    await nextFrame()
    await click('.ask')
    await click('.answers .heading button')
    await pause(220)
    if (requests !== 6 || rewrites) throw Error('等待检索时关闭仍触发请求')
    return { rewrites, requests, first: 1, reopened: 1, regenerated: 1, changed: 1, settings: 1, updated: 1, cancelled: 0 }
  } finally { core.invoke = original }
}

window.checkModelList = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const marker = crypto.randomUUID()
  const calls = []
  const base = 'https://models.example.test/relay/v1'
  const endpoint = base + '/responses'
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, value) => {
    const input = el(s)
    input.value = value
    input.dispatchEvent(new Event(input.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    await nextFrame()
  }
  let saved = true, saves = 0, resolveList
  core.invoke = async (cmd, args) => {
    if (cmd === 'credential_saved') {
      if (JSON.stringify(args).includes(marker)) throw Error('查询凭据状态不应提交新密钥')
      if (args.slot === 'chat') return saved && args.policy.chat.endpoint === endpoint
      return args.slot === 'image' || args.slot === 'pdf'
    }
    if (cmd === 'list_models') {
      const req = args.request
      if (Object.keys(req).sort().join() !== 'endpoint,global,key,kind') throw Error('模型列表请求参数错误')
      calls.push(req.kind)
      if (calls.length === 1 && (req.key || req.endpoint !== endpoint)) throw Error('没有使用当前接口保留的密钥')
      if (calls.length === 2) return new Promise(resolve => { resolveList = resolve })
      if (req.kind === 'embedding') throw '接口不支持模型列表'
      if (req.kind === 'vision' && req.key !== marker) throw Error('没有使用新输入的视觉密钥')
      return ['model-a', 'model-b', 'x'.repeat(230)]
    }
    if (cmd === 'set_api_key') {
      if (args.key !== marker && args.key !== null) throw Error('提交了占位符')
      saved = args.key !== null
      return
    }
    if (cmd === 'set_egress') {
      saves++
      if (JSON.stringify(args).includes(marker)) throw Error('普通配置记录了密钥')
    }
    if (cmd === 'test_endpoint') return { elapsedMs: 12, dimensions: null }
    return original(cmd, args)
  }
  function checkKey(s, text) {
    const input = el(s)
    if (input.value || !input.placeholder.includes(text)) throw Error('密钥状态错误 ' + s + ' ' + text)
  }
  try {
    await click('.show-settings')
    await click('[data-group=models]')
    await click('.open-api')
    await set('#api-endpoint', endpoint)
    await pause(230)
    checkKey('#api-key', '已保存')
    const fields = [...document.querySelectorAll('.api-fields > .line')].map(node => node.getBoundingClientRect())
    const steps = fields.slice(1).map((field, i) => Math.round(field.y - fields[i].bottom))
    if (fields.length !== 4 || new Set(steps).size !== 1) throw Error('接口设置行间距不一致')
    if (calls.length) throw Error('输入地址自动联网')
    await click('.fetch-models')
    if (saves || el('#api-model').tagName !== 'SELECT' || el('#api-model').value) throw Error('获取列表误选或保存了模型')
    await set('#api-model', 'model-b')
    checkInsets('.privacy')
    await click('.manual-model')
    if (el('#api-model').value !== 'model-b') throw Error('手动填写丢失所选模型')
    await click('.fetch-models')
    await set('#chat-protocol', 'chat')
    resolveList(['stale'])
    await pause(230)
    if (el('#api-model').tagName !== 'INPUT') throw Error('旧接口列表覆盖新接口')
    checkKey('#api-key', '未设置')
    await set('#chat-protocol', 'responses')
    await pause(230)
    checkKey('#api-key', '已保存')
    await click('.api-fields .remove input')
    await click('.probe')
    checkKey('#api-key', '未设置')
    await set('#api-key', marker)
    await click('.probe')
    checkKey('#api-key', '已保存')
    if (el('.consent').open || !el('.connected')) throw Error('测试不应弹出应用内确认')
    await click('.api-tabs [value=embedding]')
    await set('#api-endpoint', base)
    await click('.fetch-models')
    if (!el('.api-fields [role=alert]')) throw Error('列表错误应提示用户')
    await set('#api-model', 'manual')
    await click('.api-tabs [value=ocr]')
    await set('#image-service', 'vision')
    await set('#ocr-address', endpoint)
    await set('#pdf-service', 'mineru')
    await pause(230)
    checkKey('.keys input[type=password]', '已保存')
    checkKey('.pdf-select ~ .keys input[type=password]', '已保存')
    await set('.keys input[type=password]', marker)
    await click('.fetch-models')
    await set('#api-model', 'model-a')
    if (el('#api-model').tagName !== 'SELECT' || el('#api-model').value !== 'model-a') throw Error('视觉模型列表错误')
    checkInsets('.privacy')
    await click('.privacy .actions button')
    await click('.open-api')
    await pause(230)
    checkKey('#api-key', '已保存')
    if (el('#api-model').value !== 'model-b' || calls.join() !== 'chat,chat,embedding,vision' || saves !== 2) throw Error('切换接口影响了已保存配置')
    return { calls, saves, manual: true, masked: true, staleIgnored: true, gaps: steps }
  } finally { core.invoke = original }
}

window.checkKeyTabs = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const checks = []
  const config = structuredClone(privacy)
  Object.assign(config.policy, {
    image: 'baidu', pdf: 'mineru',
    chat: { model: 'chat', endpoint: 'https://mock.example.test/v1/responses' },
    embedding: { model: 'vector', endpoint: 'https://mock.example.test/v1/embeddings' },
  })
  let removed = false
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_egress') return structuredClone(config)
    if (cmd === 'credential_saved') {
      checks.push(args.slot)
      return !removed && args.slot !== 'embedding'
    }
    return original(cmd, args)
  }
  const expectHint = (node, expected) => {
    if (!node || node.value || !node.placeholder.includes(expected)) throw Error('密钥状态未正确显示')
  }
  try {
    await click('.show-settings')
    await click('[data-group=models]')
    await click('.open-api')
    await pause(240)
    expectHint(el('#api-key'), '已保存')
    const opened = checks.length
    for (let i = 0; i < 2; i++) {
      await click('.api-tabs [value=ocr]')
      await pause(230)
      const inputs = document.querySelectorAll('.keys input[type=password]')
      if (inputs.length !== 3) throw Error('图片或 PDF 凭据框缺失')
      for (const input of inputs) expectHint(input, '已保存')
      await click('.api-tabs [value=embedding]')
      await pause(230)
      expectHint(el('#api-key'), '未设置')
      await click('.api-tabs [value=chat]')
      await pause(230)
      expectHint(el('#api-key'), '已保存')
    }
    await click('.privacy .heading button')
    await pause(220)
    await click('.privacy .heading button')
    await pause(220)
    const additional = checks.length - opened
    if (additional) throw Error('标签切换与查看记录又查询了 ' + additional + ' 次凭据状态')
    if (checks.slice().sort().join() !== 'chat,embedding,image,pdf') throw Error('初始凭据状态缺失')
    await click('.privacy .actions button')
    removed = true
    await click('.open-api')
    await pause(240)
    expectHint(el('#api-key'), '未设置')
    await click('.privacy .actions button')
    await click('.settings .actions button')
    return { opened, additional, switches: 6, refreshed: true }
  } finally { core.invoke = original }
}

window.checkCatalogRetry = async (keep = false) => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = selector => document.querySelector('.catalog ' + selector)
  const entries = Array.from({ length: 54 }, (_, i) => ({
    id: i + 1, name: '实验记录 ' + (i + 1) + '.png', root: i % 3 + 1, offline: i === 2,
    relative: '资料汇总/本月归档/项目进度与记录/附件/原始数据/图片/实验记录 ' + (i + 1) + '.png',
    failure: ['empty', 'corrupt', 'deferred', 'imagelimit', 'ocr'][i % 5],
  }))
  let calls = 0
  core.invoke = async (cmd, args) => {
    if (cmd === 'list_files') return entries.slice(args.start, args.start + 50)
    if (cmd === 'retry_unindexed') {
      if (args.generation !== 14 || Object.keys(args).length !== 1) throw Error('批量重试传参错误')
      calls++
      return
    }
    return original(cmd, args)
  }
  try {
    updateStatus({ ...statusFixture, generation: 14, failed: entries.map(e => [e.id, e.failure]) })
    await nextFrame()
    document.querySelector('.failed-count').click()
    await nextFrame()
    const list = el('.catalog-list')
    if (!el('article:nth-child(3) > button').disabled || list.scrollWidth > list.clientWidth || list.scrollHeight <= list.clientHeight) throw Error('滚动或离线状态错误')
    const reason = row => el(`article:nth-child(${row}) span`).textContent
    if (reason(2) !== '文件损坏' || !reason(4).includes('解码内存超限') || !reason(5).includes('文字识别失败')) throw Error('图片失败原因未区分')
    if (keep) return { width: getComputedStyle(list, '::-webkit-scrollbar').width, page: list.children.length }
    el('.pages button:last-child').click()
    await nextFrame()
    if (list.children.length !== 4) throw Error('分页错误')
    el('.retry-all').click()
    el('.retry-all').click()
    await nextFrame()
    if (calls !== 1 || !el('article > button').disabled) throw Error('存在重复任务')
    entries.splice(0, entries.length, entries[2])
    updateStatus({ ...statusFixture, generation: 15, failed: [[3, 'deferred']] })
    await nextFrame()
    if (list.children.length !== 1 || !el('article > button').disabled) throw Error('更新后的页码或离线状态错误')
    return { pages: 2, calls, offline: 1 }
  } finally { core.invoke = original }
}

window.checkBackup = async (keep = '') => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = selector => document.querySelector(selector)
  const click = async selector => { el(selector).click(); await nextFrame() }
  const fill = async (selector, value) => {
    el(selector).value = value
    el(selector).dispatchEvent(new Event('input', { bubbles: true }))
    await nextFrame()
  }
  const checkSize = () => {
    const sheet = el('.backup[open]') || el('.settings[open]')
    const scroll = sheet.querySelector('.scroll')
    if (scroll.clientWidth < scroll.scrollWidth || sheet.scrollHeight > sheet.clientHeight + 1) throw Error('设置内容溢出')
  }
  const file = '/sample/备份/旧路径'
  const paths = [{ path: file }]
  const demo = '仅供合成测试的密码'
  const calls = []
  let imported = 0
  let failed = 0
  let repaired = 0
  const update = () => updateStatus({ ...statusFixture, generation: 17 + repaired,
    projects: [{ ...statusFixture.projects[0], missing: paths }] })
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings' && imported) return { language: 'zh-CN', background: true, shortcut: 'Ctrl+K', trayStyle: 'monochrome', hideDock: false,
      themeColor: 'purple', colorMode: 'dark' }
    if (cmd === 'export_settings') {
      if (args.password !== demo) throw Error('备份密码未提交')
      calls.push([args.includeProjects, args.includeKeys])
      return 4
    }
    if (cmd === 'select_backup') return true
    if (cmd === 'cancel_backup') return
    if (cmd === 'preview_backup') {
      if (args.password !== demo) { failed++; throw '备份密码错误，或文件已损坏' }
      return { platform: 'windows', samePlatform: false, keys: 4, global: 'manual', trusted: [], image: 'baidu', pdf: 'mineru',
        endpoints: ['https://sample.test/v1/responses'], projects: [['研发项目', [file]]] }
    }
    if (cmd === 'import_settings') {
      if (!args.includeProjects || 'password' in args) throw Error('导入参数错误')
      imported++
      update()
      return { missing: 1, restart: false }
    }
    if (cmd === 'choose_folders') return ['/sample/新位置']
    if (cmd === 'change_project') {
      const edit = args.edit
      if (edit.action !== 'resolve' || edit.path !== file || edit.project !== 1 || edit.replacement !== '/sample/已修正') throw Error('路径修正串项目')
      repaired++
      paths.splice(0)
      return update()
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    checkSize()
    if (keep === 'settings') return true
    for (const [include, keys] of [[false, true], [true, false], [true, true]]) {
      await click('.settings .export')
      checkSize()
      if (el('.backup .include-projects').checked || !el('.backup .include-keys').checked) throw Error('备份默认选项错误')
      if (keep === 'export') return true
      await fill('.backup input[type=password]', demo)
      if (!el('.backup .primary').disabled) throw Error('未确认密码')
      await fill('.backup label:nth-child(2) input[type=password]', demo)
      if (include) await click('.backup .include-projects')
      if (!keys) {
        await click('.backup .include-keys')
        if (!el('.backup').innerText.includes('不会读取系统凭据')) throw Error('缺少密钥导出范围说明')
      }
      await click('.backup .primary')
      await nextFrame()
    }
    if (JSON.stringify(calls) !== '[[false,true],[true,false],[true,true]]' || el('.backup input[type=password]').value) throw Error('未清理导出状态')
    await click('.settings .import')
    await fill('.backup input[type=password]', '错误密码')
    await click('.backup .primary')
    if (imported || !el('.backup [role=alert]')) throw Error('错误密码触发导入')
    await fill('.backup input[type=password]', demo)
    await click('.backup .primary')
    checkSize()
    if (!el('.backup .cross') || !el('.backup').innerText.includes('Windows') || !el('.backup input[type=checkbox]').checked) throw Error('缺少跨平台提示')
    if (keep === 'preview') return true
    await click('.backup .primary')
    await nextFrame()
    if (!el('.settings [role=status]').textContent.includes('待修正') || !el('.settings .background input').checked) throw Error('未刷新导入结果')
    if (el('.settings [name=theme-color]:checked').value !== 'purple' || el('.settings [name=color-mode]:checked').value !== 'dark') throw Error('未刷新导入的外观')
    await click('.settings .actions button')
    await click('.folder')
    await click('.project-menu .manage')
    if (!el('.project-entry.unavailable')?.textContent.includes(file)) throw Error('导入错误路径丢失')
    if (keep === 'paths') return true
    await click('.project-entry.unavailable')
    await click('.project-fields .project-row button')
    if (el('#replacement').value !== '/sample/新位置') throw Error('没有选择新的文件夹')
    await fill('#replacement', '/sample/已修正')
    await click('.projects .primary')
    if (el('.project-entry.unavailable') || repaired !== 1) throw Error('修正失败')
    return { pathsAndKeys: calls, failed, imported, repaired }
  } finally { core.invoke = original }
}

window.checkExpansion = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const input = el('.searchbox input')
  const queries = []
  let checks = 0
  const type = async text => {
    input.value = text
    input.dispatchEvent(new Event('input'))
    await nextFrame()
  }
  core.invoke = async (cmd, args) => {
    if (cmd === 'interpret_query') {
      if (!args.smart) throw Error('未启用智能检索')
      const plan = { exts: [], mtimeFrom: null, mtimeTo: null, nameOnly: false }
      if (args.question === 'battery') return { ...plan, text: 'battery OR 电池' }
      return { ...plan, text: 'dsth', probe: 'dsth' }
    }
    if (cmd === 'search') {
      const { req, onEvent } = args
      queries.push(req)
      const hits = rows.slice(0, req.text === 'dsth' ? 0 : 3)
      onEvent.onmessage({ event: 'started', data: { candidates: hits.length } })
      onEvent.onmessage({ event: 'batch', data: { hits, verified: hits.length } })
      onEvent.onmessage({ event: 'done', data: { total: hits.length, elapsedMs: 1,
        order: hits.map(h => h.fileId), scores: hits.map(h => 1 / h.fileId) } })
      return
    }
    if (cmd === 'expand_term') {
      checks++
      if (Object.keys(args).join() !== 'queryId' || args.queryId !== queries.at(-1).queryId) throw Error('请求越界')
      await nextFrame()
      if (!el('.interpret').disabled || !el('.interpreted')?.textContent.includes('核对缩写')) throw Error('没有显示核对状态')
      return ['道生天合']
    }
    return original(cmd, args)
  }
  try {
    await type('battery')
    el('.interpret').click()
    await pause(230)
    if (queries.at(-1)?.text !== 'battery OR 电池' || checks) throw Error('对译错误或读取了片段')
    await type('dsth')
    await pause(220)
    if (checks) throw Error('普通搜索不应核对缩写')
    el('.interpret').click()
    await pause(300)
    if (input.value !== 'dsth OR 道生天合' || queries.at(-1)?.text !== input.value || checks !== 1
      || !el('.interpreted')?.textContent.includes('已补搜')) throw Error('没有补搜全称')
    el('.interpreted button').click()
    await pause(230)
    if (input.value !== 'dsth' || el('.interpreted') || checks !== 1 || queries.length !== 4) throw Error('撤销或首轮复用失败')
    return { searches: queries.map(q => q.text), checks, undo: true }
  } finally { core.invoke = original }
}

// 在旧设置上预览全部组合，再验证取消、失败、重试和重新打开。
window.checkAppearance = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  const mode = value => click('.settings [name=color-mode][value=' + value + ']')
  const choose = value => click('.settings [name=theme-color][value=' + value + ']')
  const root = document.documentElement
  const colors = ['default', 'red', 'orange', 'yellow', 'green', 'cyan', 'blue', 'purple']
  const logo = el('header img')
  const initial = logo.src
  let saved = await original('get_settings')
  let writes = 0, fail = false
  let nativeMode = 'system'
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings') return saved
    if (cmd === 'preview_color_mode') { nativeMode = args.mode; return }
    if (cmd === 'set_settings') {
      if (fail) throw '无法保存设置，请检查数据目录权限'
      writes++
      return saved = { ...saved, ...args.patch }
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=appearance]')
    checkInsets('.settings')
    if (root.dataset.themeColor !== 'default' || root.dataset.colorMode !== 'system') throw Error('旧版外观默认值错误')
    for (const style of ['system', 'light', 'dark']) {
      await mode(style)
      if (nativeMode !== style) throw Error('预览未同步原生窗口外观')
      const buttons = new Set()
      for (const color of colors) {
        await choose(color)
        if (root.dataset.themeColor !== color || root.dataset.colorMode !== style) throw Error('外观预览没有同步')
        if (style !== 'system' && getComputedStyle(root).colorScheme !== style) throw Error('手动深浅色失效')
        await logo.decode()
        if (logo.src !== el('.swatches input:checked + .sample img').src || logo.src !== el('.tray-style img').src) throw Error('彩色图标预览不一致')
        buttons.add(getComputedStyle(el('.settings .primary')).backgroundColor)
      }
      if (buttons.size !== 8) throw Error('按钮颜色没有跟随主题')
    }
    await click('.settings .actions button')
    if (writes || logo.src !== initial || root.dataset.colorMode !== 'system' || nativeMode !== 'system') throw Error('取消未恢复原外观')
    await click('.show-settings')
    await click('[data-group=appearance]')
    await mode('dark')
    await choose('cyan')
    await click('[data-group=general]')
    await click('.tray-style [value=monochrome]')
    fail = true
    await click('.settings .primary')
    if (writes || !el('.settings[open] [role=alert]')) throw Error('保存失败未保留草稿或未报错')
    fail = false
    await click('.settings .primary')
    if (saved.themeColor !== 'cyan' || saved.colorMode !== 'dark' || saved.trayStyle !== 'monochrome') throw Error('保存外观或黑白图标失败')
    await click('.show-settings')
    await click('[data-group=appearance]')
    if (!el('.settings [value=cyan]').checked || !el('.settings [value=dark]').checked) throw Error('保存后外观回显错误')
    await choose('default')
    await mode('system')
    await click('.settings .primary')
    if (writes !== 2 || logo.src !== initial || saved.trayStyle !== 'monochrome') throw Error('恢复默认颜色影响黑白图标')
    return { colors: colors.length, modes: 3, cancel: true, retry: true, monochrome: true, writes }
  } finally {
    el('.settings').close()
    core.invoke = original
  }
}

window.checkStartup = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  const auto = '.auto-start input', silent = '.silent-start input'
  let settings = await original('get_settings')
  let login = 'disabled', fail = false
  const edits = []
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings') return settings
    if (cmd === 'get_login_status') {
      if (login === 'unknown') throw Error('系统登录项不可用')
      return login
    }
    if (cmd === 'set_settings') {
      if (fail) throw '无法更新开机自启，请检查系统登录项和应用权限。'
      const { autoStart, ...prefs } = args.patch
      if (autoStart !== undefined) {
        edits.push(autoStart)
        login = autoStart ? 'enabled' : 'disabled'
      }
      return settings = prefs
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    if (el(auto).checked || el(silent).checked) throw Error('启动开关默认值错误')
    await click(auto)
    await click(silent)
    await click('.settings .actions button')
    await click('.show-settings')
    if (edits.length || el(auto).checked || el(silent).checked) throw Error('取消后启动偏好被保存')
    await click(silent)
    if (el('.settings').textContent.includes('启动时隐藏主窗口')) throw Error('静默启动说明仍然显示')
    checkInsets('.settings')
    await click('.settings .primary')
    if (!settings.silentStart || settings.background || edits.length) throw Error('静默启动影响其他开关')
    await click('.show-settings')
    await click(auto)
    fail = true
    await click('.settings .primary')
    if (!el('.settings').open || !el('.settings [role=alert]') || login !== 'disabled') throw Error('登录项保存失败提示错误')
    fail = false
    await click('.settings .primary')
    await click('.show-settings')
    if (!el(auto).checked || !el(silent).checked) throw Error('启动选项未保存')
    await click(auto)
    await click('.settings .primary')
    if (edits.join() !== 'true,false' || !settings.silentStart) throw Error('登录项更新错误')
    login = 'approval'
    await click('.show-settings')
    if (!el(auto).checked || !el('.settings .caution')) throw Error('缺少系统批准提示')
    await click('.settings .actions button')
    login = 'unknown'
    await click('.show-settings')
    if (!el(auto).disabled || el(silent).disabled) throw Error('登录项不可用时应能设置静默启动')
    await click('.settings .primary')
    if (edits.length !== 2) throw Error('登录项读取失败后被覆盖')
    return { edits, silent: settings.silentStart, cancel: true, approval: true, retry: true }
  } finally {
    el('.settings').close()
    core.invoke = original
  }
}

// 主设置和 MCP 各自保存，取消任一窗口都应保留另一窗口的设置。
window.checkSettingsEntries = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  let reads = 0, writes = 0, ids = []
  const settings = await original('get_settings')
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_mcp_settings') {
      reads++
      return { projectIds: [...ids], command: 'rabsou-mcp' }
    }
    if (cmd === 'set_settings') {
      const patch = args.patch
      if (patch.mcp) {
        if (Object.keys(patch).length !== 1) throw Error('MCP 保存混入主设置')
        ids = [...patch.mcp.projectIds]
        writes++
      }
      return settings
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    const main = el('.settings')
    if (reads || /清空搜索历史|允许手动检查更新|模型 API|内容外发|开启 MCP/.test(main.textContent)) {
      throw Error('主设置仍包含旧入口或提前读取了 MCP 授权')
    }
    if (main.textContent.includes('复核会把回答')) throw Error('复核说明仍然显示')
    const links = [...main.querySelectorAll('[data-group]')].map(item => item.textContent.trim())
    if (links.join() !== '通用,外观,检索与问答,模型与接口,工具与关于') throw Error('设置分组顺序错误')
    const entries = selector => [...main.querySelector(selector).closest('.scroll').querySelectorAll('.links button')]
      .map(item => item.textContent.replace('›', '').trim()).join()
    if (entries('.proxy') !== '接口设置,本地模型,MCP设置' || entries('.verify') !== '编辑同义词表,格式') throw Error('设置入口顺序错误')
    await click('[data-group=tools]')
    const tools = main.querySelector('.utilities')
    const labels = [...tools.querySelectorAll('button')].map(button => button.textContent.trim())
    if (labels.join() !== '索引体检,快捷键一览,重新开始引导'
      || main.querySelector('.about .show-shortcuts, .about .restart-guide')) throw Error('工具与帮助分组错误')
    const search = main.querySelector('.search-settings')
    const network = main.querySelector('.network-settings')
    const switches = group => [...group.querySelectorAll('.switch')].map(item => item.textContent.trim()).join()
    if (search.querySelector('strong').textContent !== '检索问答' || switches(search) !== '记录搜索历史,回答后复核出处'
      || !search.querySelector('.switch + .verify')) throw Error('检索问答开关顺序错误')
    if (!main.querySelector('.language').closest('.scroll').querySelector('.transfer') || switches(network) !== '使用系统代理'
      || switches(tools.parentElement) !== '自动检查更新'
      || main.querySelector('.about .auto-update') || !main.querySelector('.about .check-update')) throw Error('设置备份前的网络开关位置错误')
    // 模拟 WebKit 点击时焦点留在外层弹窗，覆盖点击图标的情况。
    const scroll = tools.parentElement
    scroll.scrollTop = scroll.scrollHeight
    const offset = scroll.scrollTop
    main.focus({ preventScroll: true })
    if (getComputedStyle(main).outlineStyle !== 'none') throw Error('设置容器出现系统焦点框')
    el('.show-shortcuts svg').dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await nextFrame()
    await click('.settings .shortcuts .sheet-back')
    if (document.activeElement !== el('.show-shortcuts') || scroll.scrollTop !== offset) throw Error('关闭快捷键一览后焦点或滚动位置错误')
    await click('[data-group=models]')
    await click('.open-api')
    if (el('#privacy-heading').textContent !== '接口设置' || !el('#chat-protocol')) throw Error('接口设置未打开对话模型')
    await click('.privacy .actions button')
    if (document.activeElement !== el('.open-api')) throw Error('关闭接口设置后焦点未返回入口')
    await click('.settings .proxy input')
    await click('.open-mcp')
    if (el('#mcp-heading').textContent !== 'MCP设置' || el('.mcp .switch input').checked) throw Error('MCP 初始状态错误')
    await click('.mcp .switch input')
    await click('.mcp-projects input')
    if (!el('.mcp .primary').disabled) throw Error('未选择项目时允许开启 MCP')
    await click('.mcp-projects input')
    await click('.mcp summary')
    if (!el('.mcp textarea').value.startsWith('codex mcp add')) throw Error('缺少 Codex 命令')
    await click('.mcp .segmented label:last-child')
    if (JSON.parse(el('.mcp textarea').value).mcpServers.rabsou.command !== 'rabsou-mcp') throw Error('MCP 配置错误')
    checkInsets('.mcp')
    await click('.mcp .primary')
    if (document.activeElement !== el('.open-mcp')) throw Error('保存 MCP 设置后焦点未返回入口')
    if (ids.join() !== '1' || writes !== 1 || !main.open || !el('.settings .proxy input').checked) throw Error('MCP 独立保存失败')
    await click('.settings .actions button')
    await click('.show-settings')
    await click('[data-group=models]')
    await click('.open-mcp')
    if (!el('.mcp-projects input:checked')) throw Error('取消主设置后丢失 MCP 授权')
    await click('.mcp .switch input')
    await click('.mcp .actions button')
    await click('.settings .primary')
    if (writes !== 1 || ids.join() !== '1') throw Error('主设置保存覆盖了 MCP 授权')
    await click('.show-settings')
    await click('[data-group=models]')
    await click('.open-mcp')
    await click('.mcp .switch input')
    await click('.mcp .primary')
    if (writes !== 2 || ids.length) throw Error('关闭 MCP 未撤销授权')
    return { links, reads, writes }
  } finally {
    el('.mcp .sheet-back')?.click()
    el('.privacy')?.close()
    el('.settings').close()
    core.invoke = original
  }
}

// 只模拟主进程消息，检查版本提示和默认浏览器的目标地址。
window.checkUpdates = async (keep = false) => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const opened = []
  let checks = 0, finish
  let settings = await original('get_settings')
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings') return settings
    if (cmd === 'set_settings') return settings = args.patch
    if (cmd === 'get_mcp_settings') return { projectIds: [], command: 'rabsou-mcp' }
    if (cmd === 'open_project_page') { opened.push(args.url); return }
    if (cmd === 'check_update') {
      checks++
      if (args !== undefined) throw Error('检查更新携带了本机数据')
      if (checks === 1) return new Promise(resolve => { finish = resolve })
      if (checks === 2) return { status: 'unpublished' }
      if (checks === 3) throw Error('模拟断网')
      return { status: 'available', tag: 'v0.10' }
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=tools]')
    const button = '.check-update'
    const notice = '.about .notice'
    const version = '.about .version small'
    const releaseLink = '.about .version a'
    const normalColor = getComputedStyle(el(version)).color
    const installed = el(version).textContent
    const automatic = '.auto-update input'
    if (checks || opened.length || el(automatic).checked || el(button).disabled) throw Error('打开设置时发生联网或检查更新状态错误')
    await click(automatic)
    if (checks || !el(automatic).checked) throw Error('自动检查须等保存后生效')
    await el('.about img').decode()
    await click('.about a')
    await click('.about .details div:last-child a')
    await click('.settings .actions button')
    if (settings.autoUpdateChecks || checks) throw Error('取消后仍开启了更新检查')
    settings = { ...settings, disableUpdateChecks: true }
    await click('.show-settings')
    await click('[data-group=tools]')
    if (!el(button).disabled || !el(automatic).disabled || el(automatic).checked) throw Error('关闭更新检查后仍可检查')
    await click('.settings .primary')
    if (!settings.disableUpdateChecks) throw Error('保存主设置改变了原先的更新偏好')
    settings = { ...settings, disableUpdateChecks: false }
    await click('.show-settings')
    await click('[data-group=tools]')
    await click(button)
    await click(button)
    if (checks !== 1 || !el(button).disabled) throw Error('重复检查更新')
    finish({ status: 'current' })
    await nextFrame()
    for (const text of ['已是最新版本', '暂未找到', '检查失败', '发现新版本 v0.10']) {
      if (!el(notice)?.textContent.includes(text) || el(button).disabled) throw Error('缺少更新提示 ' + text)
      const available = text.startsWith('发现新版本')
      if ((getComputedStyle(el(version)).color !== normalColor) !== available
        || !!el(releaseLink) !== available || el(version).textContent !== installed) throw Error('当前版本号或发布页提示错误')
      if (text === '检查失败') await click(notice + ' a')
      if (checks < 4) await click(button)
    }
    checkInsets('.settings')
    if (opened.length !== 3) throw Error('自动打开了网页')
    const label = el(version).getBoundingClientRect()
    const link = el(releaseLink).getBoundingClientRect()
    if (link.left < label.right || link.top >= label.bottom || el(releaseLink).textContent !== '查看发布页') {
      throw Error('发布页链接应在当前版本号旁')
    }
    await click(releaseLink)
    const repo = 'https://github.com/Chandler-Lu/rabsou'
    if (opened.join() !== ['https://www.yeslu.cn/', repo, repo + '/releases', repo + '/releases/latest'].join()) {
      throw Error('网页地址错误')
    }
    return { checks, opened, disabled: true }
  } finally {
    if (!keep) el('.settings').close()
    core.invoke = original
  }
}

// 覆盖默认开启、手动关闭和重新开启，使用本机模拟的版本响应。
window.checkAutoUpdates = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  let settings = await original('get_settings')
  let checks = 0, opened = 0
  // 旧版设置缺少自动检查字段时，应显示默认开启。
  delete settings.autoUpdateChecks
  localStorage.removeItem('rabsou.update')
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings') return settings
    if (cmd === 'set_settings') return settings = args.patch
    if (cmd === 'open_project_page') { opened++; return }
    if (cmd === 'check_update') {
      checks++
      if (args !== undefined) throw Error('自动检查携带本机数据')
      return { status: 'available', tag: 'v0.10' }
    }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=tools]')
    if (!el('.auto-update input').checked) throw Error('缺少设置时自动检查应默认开启')
    await click('.auto-update input')
    await click('.settings .actions .primary')
    await click('.show-settings')
    await click('[data-group=tools]')
    if (el('.auto-update input').checked || checks) throw Error('未保留手动关闭状态')
    await click('.auto-update input')
    await click('.settings .actions .primary')
    if (!settings.autoUpdateChecks || checks) throw Error('开关未保存或在保存时阻塞了界面')
    for (let i = 0; i < 60 && !el('.show-settings.updated'); i++) await pause(100)
    if (checks !== 1 || opened || !el('.show-settings').title.includes('v0.10')) throw Error('新版本提示错误')
    await click('.show-settings')
    await click('[data-group=tools]')
    await click('.update-available')
    if (!el('.about .notice').textContent.includes('v0.10') || !el('.auto-update input').checked
      || !el('.about .version a') || document.activeElement !== el('.check-update')) throw Error('无法查看自动检查的结果')
    await click('.auto-update input')
    await click('.settings .actions .primary')
    if (settings.autoUpdateChecks || el('.show-settings.updated') || checks !== 1 || opened) throw Error('关闭自动检查失败')
  } finally {
    core.invoke = original
    localStorage.removeItem('rabsou.update')
  }
}

// 使用已选中的第二份文件验证切换文案不重跑检索，也不更改用户内容。
window.checkLanguages = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const initial = Object.getOwnPropertyDescriptor(navigator, 'languages')
  const el = selector => document.querySelector(selector)
  const click = async selector => { el(selector).click(); await nextFrame(); await nextFrame() }
  const system = async tag => {
    Object.defineProperty(navigator, 'languages', { configurable: true, value: [tag] })
    window.dispatchEvent(new Event('languagechange'))
    await nextFrame()
  }
  let saved = await original('get_settings')
  let fail = false
  let searches = 0
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_settings') return { ...saved }
    if (cmd === 'set_settings') {
      if (fail) throw '无法保存设置，请检查数据目录权限'
      return saved = { ...args.patch }
    }
    if (cmd === 'get_mcp_settings') return { projectIds: [], command: 'rabsou-mcp' }
    if (cmd === 'search') {
      searches++
      args.onEvent.onmessage({ event: 'batch', data: { hits: rows.slice(0, 2), verified: 2 } })
      args.onEvent.onmessage({ event: 'done', data: { total: 2, order: [1, 2], scores: [2, 1], elapsedMs: 5 } })
      return
    }
    return original(cmd, args)
  }
  const select = async (language, cancel = false) => {
    await click('.show-settings')
    checkInsets('.settings')
    const dropdown = el('#language')
    if (dropdown.options.length !== 5 || dropdown.value !== saved.language) throw Error('语言选项或回显错误')
    dropdown.value = language
    dropdown.dispatchEvent(new Event('change', { bubbles: true }))
    await click(cancel ? '.settings .actions button' : '.settings .primary')
  }
  const check = (language, prompt, paragraph) => {
    if (document.documentElement.lang !== language || el('.searchbox input').placeholder !== prompt
      || document.title !== (language.startsWith('zh') ? '兔搜' : 'RabSou')
      || el('.preview-tools > span').title !== paragraph) throw Error('界面语言错误 ' + language)
    if (el('.current .filename strong').title !== rows[1].name || el('.reader mark.focus').textContent !== '预算'
      || el('.searchbox input').value !== '预算' || searches !== 1) throw Error('切换语言打断了搜索或预览')
    for (const selector of ['header', 'nav', 'footer', '.summary', '.preview-tools']) {
      const item = el(selector)
      if (item.scrollWidth > item.clientWidth + 1) throw Error('界面溢出 ' + selector)
    }
  }
  try {
    const field = el('.searchbox input')
    field.value = '预算'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    await pause(300)
    await click('.result[data-index="1"]')
    await select('ja', true)
    check('zh-CN', '搜索文件名和正文', '第 3 段')
    await select('en')
    check('en', 'Search file names and contents', 'Paragraph 3')
    fail = true
    await select('ja')
    if (!el('.settings[open] [role=alert]')?.textContent.includes('permissions')) throw Error('保存失败提示未翻译')
    await click('.settings .actions button')
    check('en', 'Search file names and contents', 'Paragraph 3')
    fail = false
    await select('zh-TW')
    check('zh-TW', '搜尋檔名和內文', '第 3 段')
    await select('ja')
    await system('zh-HK')
    check('ja', 'ファイル名と本文を検索', '第 3 段落')
    await select('system')
    check('zh-TW', '搜尋檔名和內文', '第 3 段')
    await system('en-GB')
    check('en', 'Search file names and contents', 'Paragraph 3')
    await select('zh-CN')
    check('zh-CN', '搜索文件名和正文', '第 3 段')
    return { languages: 4, system: true, cancel: true, failedSave: true, searches }
  } finally {
    core.invoke = original
    if (initial) Object.defineProperty(navigator, 'languages', initial)
    else delete navigator.languages
    window.dispatchEvent(new Event('languagechange'))
  }
}

// v0.4 在发布构建中注入合成的 IPC 返回值，保留真实的菜单、键盘和事件处理。
window.checkSearchTools = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  let last, saved, exportId, writes = 0
  const el = s => document.querySelector(s)
  const field = el('.searchbox input')
  const type = async text => {
    field.focus()
    field.value = text
    field.dispatchEvent(new InputEvent('input', { bubbles: true }))
    await pause(270)
  }
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  const names = () => [...document.querySelectorAll('.result .filename strong')].map(b => b.title).join('|')
  core.invoke = async (cmd, args) => {
    if (cmd === 'history_record') {
      writes++
      saved = { ...args, id: 1, name: null, lastTotal: args.total, projectId: 1 }
      return
    }
    if (cmd === 'history_list') return saved ? [saved] : []
    if (cmd === 'export_results') {
      exportId = args.queryId
      args.onProgress.onmessage({ done: 2, total: 2 })
      return { rows: 2, path: 'sample.' + args.format }
    }
    if (cmd === 'search') {
      last = args.req
      const hits = rows.slice(0, last.within.length ? 1 : 2)
      const send = (event, data) => args.onEvent.onmessage({ event, data })
      send('started', { candidates: hits.length })
      send('batch', { hits, verified: hits.length })
      send('facets', { types: [
        { key: 'pdf', count: 1, children: [{ key: 'pdf', count: 1 }] },
        { key: 'web', count: 16, children: [{ key: 'html', count: 15 }, { key: 'epub', count: 1 }] },
        { key: 'powerpoint', count: 2, children: [{ key: 'pptx', count: 2 }] },
      ], years: [], folders: [], approx: 0 })
      send('done', { total: hits.length, order: hits.map(r => r.fileId), scores: hits.map(() => 1), elapsedMs: 3 })
      return
    }
    return original(cmd, args)
  }
  try {
    await type('预算')
    const first = names()
    await click('.result')
    await type('')
    field.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'ArrowDown' }))
    await nextFrame()
    await click('.library .record')
    await pause(280)
    if (!first || names() !== first || last.text !== '预算' || writes !== 1) throw Error('历史重跑失败')
    await click('.summary .export')
    const [csv, xlsx] = [...document.querySelectorAll('.search-tool .primary')].map(b => b.getBoundingClientRect())
    const gap = xlsx.left - csv.right
    if (csv.top !== xlsx.top || Math.abs(csv.width - xlsx.width) > 1 || gap < 8 || gap > 16) throw Error('导出格式按钮应等宽并排')
    for (const [index, format] of ['csv', 'xlsx'].entries()) {
      exportId = undefined
      await click('.search-tool .primary:nth-child(' + (index + 1) + ')')
      if (exportId !== last.queryId || !el('.search-tool [role=status]').textContent.includes('sample.' + format)) throw Error('导出请求或进度错误')
    }
    await click('.search-tool .actions button')
    await click('.summary .narrow')
    await type('执行')
    if (last.within.length !== 1 || last.within[0].text !== '预算' || last.text !== '执行' || names() === first) throw Error('条件链错误')
    await click('.applied button')
    await pause(280)
    if (last.within.length || names() !== first || field.value !== '预算') throw Error('退回外层条件失败')
    if (!el('.facets')) throw Error('默认未显示分布栏')
    el('.facets').style.flexBasis = '148px'
    await click('.facets details:nth-of-type(2) summary')
    const right = el('.facets summary small').getBoundingClientRect().right
    for (const row of document.querySelectorAll('.facets summary, .facets details[open] button')) {
      const box = row.getBoundingClientRect()
      const count = row.querySelector('small').getBoundingClientRect()
      if (Math.abs(count.right - right) > 1 || Math.abs(count.top + count.height / 2 - box.top - box.height / 2) > 1)
        throw Error('窄栏分类计数错位')
    }
    await click('.facets summary')
    await click('.facets details button')
    await pause(270)
    if (last.filter.exts.join() !== 'pdf') throw Error('类型筛选错误')
    await type('')
    return { history: true, export: true, within: true, facets: true }
  } finally { core.invoke = original }
}

window.checkTemporary = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  let saved = 0, closed = 0, correct = false
  const el = s => document.querySelector(s)
  core.invoke = async (cmd, args) => {
    if (cmd === 'adhoc_open') {
      args.onEvent.onmessage({ processed: 2, unrecognized: 0, finished: true })
      return { session: 123, files: 2, skipped: 0, status: { ...statusFixture, projects: [], projectId: null, indexed: 2, generation: 123 } }
    }
    if (cmd === 'adhoc_close') { closed = args.session; return }
    if (cmd === 'history_record') { saved++; return }
    if (cmd === 'search') {
      correct = args.req.adhoc === 123
      args.onEvent.onmessage({ event: 'batch', data: { hits: rows.slice(0, 2), verified: 2 } })
      args.onEvent.onmessage({ event: 'done', data: { total: 2, order: [1,2], scores: [2,1], elapsedMs: 2 } })
      return
    }
    return original(cmd, args)
  }
  try {
    window.dispatchEvent(new CustomEvent('rabsou-drop', { detail: { path: '/sample', folder: true } }))
    await nextFrame()
    const field = el('.searchbox input')
    field.value = '预算'
    field.dispatchEvent(new InputEvent('input', { bubbles: true }))
    await pause(300)
    el('.result').click()
    await nextFrame()
    if (!correct || saved || el('.star') || el('.ask') || !el('.temp-bar')) throw Error('临时会话未隔离')
    updateStatus({ ...statusFixture, generation: 2 })
    await nextFrame()
    el('.temp-bar button').click()
    await nextFrame()
    await nextFrame()
    if (closed !== 123 || saved || field.value || !el('.star')) throw Error('临时搜索退出异常')
    return { isolated: correct, writes: saved, closed: true }
  } finally { core.invoke = original }
}

// 使用独立页面，检查包内路径、只读提示和文件夹开关。
window.checkArchiveMembers = async () => {
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const first = rows[0]
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  let saved
  core.invoke = async (cmd, args) => {
    if (cmd === 'open_file') return true
    if (cmd === 'update_root') { saved = args; return }
    return invoke(cmd, args)
  }
  try {
    rows[0] = { ...first, container: { fileId: 202, name: '合同.zip', dir: '资料' }, memberDir: '附件/交付' }
    const input = el('.searchbox input')
    input.value = '预算'
    input.dispatchEvent(new Event('input', { bubbles: true }))
    for (let n = 0; n < 200 && !el('.archive-icon'); n++) await pause(25)
    if (!el('.location').textContent.includes('合同.zip › 附件 › 交付')) throw Error('包内路径显示错误')
    if (!el('.member-notice')?.textContent.includes('只读副本')) throw Error('缺少只读说明')
    await click('.preview-head button')
    if (!document.body.innerText.includes('修改不会写回压缩包')) throw Error('缺少打开提示')
    await click('.folder')
    await click('.project-menu .manage')
    await click('.project-entry')
    const archives = 'input[aria-describedby="archive-hint"]'
    const embedded = 'input[aria-describedby="embedded-hint"]'
    if (el(archives).checked || el(embedded).checked) throw Error('文件夹开关应默认关闭')
    await click(embedded)
    await click('.project-actions .primary')
    if (!saved?.embedded || saved.archives !== false || saved.id !== 1 || saved.excludes.length) throw Error('内嵌图片开关保存错误')
    await click('.project-entry')
    await click(archives)
    await click('.project-actions .primary')
    if (!saved?.archives || saved.embedded !== false || saved.id !== 1 || saved.excludes.length) throw Error('压缩包开关保存错误')
    return { path: true, readonly: true, defaultOff: true, saved: true }
  } finally {
    rows[0] = first
    core.invoke = invoke
  }
}

window.checkFormats = async (keep = false) => {
  const core = window.__TAURI__.core
  const invoke = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  let saved
  core.invoke = async (cmd, args) => {
    if (cmd === 'formats_get') return {
      rules: { log: 'ignore', md: 'html' },
      builtins: { plain: ['txt','md','log'], html: ['html'], archive: ['zip','7z'] },
      unknown: [{ ext: 'nfo', count: 312 }, { ext: 'dbx', count: 9 }],
    }
    if (cmd === 'formats_set') { saved = args.rules; return }
    return invoke(cmd,args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=search]')
    await click('.settings .open-formats')
    const field = el('.formats form input')
    const type = async value => {
      field.value = value
      field.dispatchEvent(new Event('input', { bubbles: true }))
      await nextFrame()
      await click('.formats form button')
    }
    await type('a/b')
    if (!el('.formats [role=alert]')) throw Error('未拦截无效扩展名')
    await type('.ABC')
    await click('.formats .rule:not(form) button')
    await click('.formats [value=unknown]')
    if (!el('.formats .unknown-row').textContent.includes('312')) throw Error('统计顺序错误')
    await click('.formats .unknown-row button')
    await click('.formats [value=builtins]')
    await click('.formats .builtin button')
    await click('.formats .builtin button')
    await click('.formats .builtin:last-child button')
    await click('.formats [value=custom]')
    if (el('.formats .scroll').scrollWidth > el('.formats .scroll').clientWidth + 1) throw Error('格式页横向溢出')
    if (keep) return true
    await click('.formats .primary')
    if (saved?.md !== 'html' || saved.abc !== 'txt' || saved.nfo !== 'txt' || saved.zip !== 'ignore'
        || saved['7z'] !== 'ignore' || Object.keys(saved).length !== 5) throw Error('规则保存错误')
    await click('.settings .actions button')
    return { aliases: 3, ignored: 2, removed: 1, invalid: 1 }
  } finally { core.invoke = invoke }
}

window.checkImageProfiles = async () => {
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const set = async (s, value) => {
    const field = el(s)
    field.value = value
    field.dispatchEvent(new Event(field.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    await nextFrame()
  }
  const core = window.__TAURI__.core
  const original = core.invoke
  const before = structuredClone(privacy)
  const tokens = { image: crypto.randomUUID(), embedded: crypto.randomUUID() }
  const saved = [], tested = []
  core.invoke = async (cmd, args) => {
    if (cmd === 'set_credential') {
      if (args.value.key !== tokens[args.slot]) throw Error('密钥串用')
      saved.push(args.slot)
      return
    }
    if (cmd === 'test_endpoint') {
      tested.push(args.kind)
      return { elapsedMs: 21, dimensions: null }
    }
    if (cmd === 'set_egress' && Object.values(tokens).some(token => JSON.stringify(args).includes(token))) throw Error('密钥进入设置')
    return original(cmd, args)
  }
  try {
    await click('footer .local')
    if (el('#image-service').value !== 'local:medium' || el('#embedded-service').value !== 'local:medium') throw Error('新配置应分别使用本地识别')
    await set('#embedded-service', 'vision')
    await set('#embedded-address', 'https://office.example/v1/responses')
    await set('#embedded-model', 'office')
    const officeKey = 'section:has(#embedded-service) input[type=password]'
    const imageKey = 'section:has(#image-service) input[type=password]'
    await set(officeKey, tokens.embedded)
    if (el('.modes [value=manual]').disabled || !el('.modes [value=manual]').checked || !el('#pdf-service [value=pages]').disabled) throw Error('单独开启内嵌图片的外发或 PDF 规则错误')
    await set('#image-service', 'vision')
    await set('#ocr-address', 'https://image.example/v1')
    await set('#api-model', 'image')
    await set(imageKey, tokens.image)
    await set('#pdf-service', 'pages')
    if (el(officeKey).value !== tokens.embedded || el('#embedded-protocol').value !== 'responses' || el('#vision-protocol').value !== 'chat') throw Error('两组草稿互相影响')
    checkInsets('.privacy')
    await click('section:has(#embedded-service) .probe')
    await click('section:has(#image-service) .probe')
    if (saved.join() !== 'image,embedded' || tested.join() !== 'embedded,vision') throw Error('保存或测试接口错误')
    await click('.privacy .primary')
    await click('footer .local')
    if (el('#api-model').value !== 'image' || el('#embedded-model').value !== 'office'
      || el('#ocr-address').value !== 'https://image.example/v1/chat/completions'
      || el('#embedded-address').value !== 'https://office.example/v1/responses' || el(officeKey).value || el(imageKey).value) throw Error('重开时配置错误')
    await set('#embedded-service', 'local:medium')
    if (el('#pdf-service').value !== 'pages' || el('#image-service').value !== 'vision') throw Error('关闭内嵌外发影响独立图片')
    await click('.privacy .actions button')
    await click('footer .local')
    if (el('#embedded-service').value !== 'vision') throw Error('取消后修改仍生效')
    await set('#image-service', 'local:medium')
    if (el('#embedded-service').value !== 'vision' || el('#pdf-service').value !== 'local') throw Error('独立图片与扫描页设置错误')
    await set('#embedded-service', 'follow')
    await click('.privacy .primary')
    if (privacy.policy.embedded !== null) throw Error('跟随设置未保存')
    return { saved, tested, reopened: true, cancel: true, pdf: true }
  } finally { core.invoke = original; privacy = before }
}

window.checkLocalVectors = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame() }
  const config = structuredClone(privacy)
  const local = missingOcrModels()
  local.embedding = local.models[2].id
  local.models[2].state = 'ready'
  const model = 'local:bge-small-zh-v1.5:int8:512'
  config.embeddingId = model
  config.localEmbedding = { name: 'BGE', key: model, ready: true }
  config.roots[0].mode = 'off'
  config.policy.global = 'off'
  let stored = [{ model: 'local:previous:512', bytes: 1024, parts: 2 }]
  const calls = []
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_egress') return structuredClone(config)
    if (cmd === 'local_models') return structuredClone(local)
    if (cmd === 'vector_storage') return stored
    if (cmd === 'clear_vectors') {
      if (args.model !== stored[0].model) throw Error('清理模型错误')
      calls.push('clear')
      stored = []
      return
    }
    if (cmd !== 'set_embedding') return original(cmd, args)
    if (args.model !== model || args.identity !== 'test-1') throw Error('模型错误')
    calls.push(args.action)
    config.roots[0].vectors = { model, paused: false }
    sendIndex('vectors', { model, root: 1, done: 1, total: 30, parts: 16, rate: 40, seconds: 85 })
    return structuredClone(config)
  }
  try {
    await click('footer .local')
    await click('.api-tabs [value=embedding]')
    if (!el('.vectors').innerText.includes('1 KB') || el('#api-endpoint')) throw Error('模型占用或本机模式错误')
    await click('.vectors .enable')
    if (el('.vector-confirm').open || !el('.vectors').innerText.includes('约剩 2 分钟')) throw Error('禁止外发时本机启用或进度错误')
    await click('.clear-model')
    await click('.vector-confirm .primary')
    if (calls.join() !== 'enable,clear' || el('.clear-model')) throw Error('清理结果错误')
    checkInsets('.privacy')
    await click('.privacy .actions button')
    return { calls, local: true, remaining: 2 }
  } finally { core.invoke = original }
}

window.checkLocalHttp = async () => {
  const core = window.__TAURI__.core
  const original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  let resets = 0, saves = 0
  core.invoke = async (cmd, args) => {
    if (cmd === 'get_mcp_settings') return { projectIds: [1], command: 'rabsou-mcp' }
    if (cmd === 'http_get' && !args.reveal) return { enabled: false, port: 0 }
    if (cmd === 'http_set') {
      if (!args.enabled || args.port !== 0 || args.projectIds) throw Error('监听参数错误')
      saves++
      return { enabled: true, port: 49732 }
    }
    if (cmd === 'http_token_reset') { resets++; return }
    return original(cmd, args)
  }
  try {
    await click('.show-settings')
    await click('[data-group=models]')
    await click('.open-mcp')
    if (el('.http .switch input').checked) throw Error('默认开启了本机接口')
    await click('.http .switch input')
    const port = el('.http input[type=number]')
    port.value = '65536'
    port.dispatchEvent(new Event('input'))
    await nextFrame()
    if (!el('.mcp .primary').disabled) throw Error('端口上限失效')
    port.value = ''
    port.dispatchEvent(new Event('input'))
    await nextFrame()
    await click('.mcp .primary')
    const curl = el('.http textarea').value
    if (!curl.includes('127.0.0.1:49732/v1/projects') || !curl.includes('RABSOU_TOKEN')) throw Error('示例缺少端口或令牌变量')
    await click('.http .reset')
    if (resets) throw Error('提前重置了令牌')
    await click('.http .caution + button')
    if (resets !== 1) throw Error('令牌未更新')
    checkInsets('.mcp')
    await click('.mcp .primary')
    if (saves !== 1 || el('.mcp[open]')) throw Error('本机服务保存异常')
    return { saves, resets, randomPort: true }
  } finally {
    el('.mcp .sheet-back')?.click()
    el('.settings').close()
    core.invoke = original
  }
}

window.checkConversation = async () => {
  const core = window.__TAURI__.core, original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  let sent = 0, closed = 0, regenerated = 0
  core.invoke = async (cmd, args) => {
    if (cmd === 'search') return args.onEvent.onmessage({ event: 'done', data: { total: 0, order: [], scores: [], elapsedMs: 1 } })
    if (cmd === 'interpret_query') return { text: '示例', nameOnly: false, exts: [] }
    if (cmd === 'close_conversation') { if (args.conversation === 97) closed++; return }
    if (cmd !== 'ask') return original(cmd, args)
    if (sent && args.req.conversation !== 97) throw Error('会话丢失')
    if (args.req.regenerate) regenerated++
    else sent++
    const text = '第' + sent + '轮[9]。'
    return { conversation: 97, turn: sent, text, verified: 'done',
      sentences: [{ start: 0, end: text.length, ids: ['9'], verdict: 'supported' }],
      sources: [{ id: '9', quotes: [], repeat: sent > 1, fileId: 1, name: '例', location: '第 1 页', body: '原文' + sent }] }
  }
  const type = async (selector, text) => {
    const field = el(selector)
    field.value = text
    field.dispatchEvent(new Event('input'))
    await nextFrame()
  }
  try {
    await type('.searchbox input', '第一组')
    await pause(220)
    await click('.ask')
    for (let i = 2; i <= 10; i++) {
      await type('.answers .follow input', '那第' + i + '组呢？')
      await click('.answers .follow button')
      if (document.querySelectorAll('.answers article').length !== i) throw Error('对话列表轮次错误')
    }
    if (el('.answers .follow') || document.querySelectorAll('.answers .regenerate').length !== 1) throw Error('轮次上限或重新生成范围错误')
    await click('.answers .regenerate')
    await click('.answers article:first-child .citation')
    if (el('.answers mark')?.textContent !== '原文1') throw Error('旧出处定位错误')
    await click('.answers .back')
    await click('.answers .heading button')
    if (el('.answers article') || closed !== 1 || regenerated !== 1) throw Error('会话未清除')
    return { sent, closed, regenerated }
  } finally { core.invoke = original }
}

window.checkAnswerCopy = async () => {
  const previous = Object.getOwnPropertyDescriptor(navigator, 'clipboard')
  const output = []
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async value => { output.push(value) } } })
  try {
    await window.checkAnswers(true)
    const el = s => document.querySelector('.answers ' + s)
    const rect = s => el(s).getBoundingClientRect()
    const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
    const source = rect('.source'), field = rect('.follow input'), send = rect('.follow button')
    if (Math.abs(source.left - field.left) > 1 || Math.abs(source.right - send.right) > 1 ||
      field.height !== send.height || field.top !== send.top || field.left - rect('.follow').left < 16) throw Error('追问栏与出处未对齐')
    const copy = rect('.copy-answer'), regenerate = rect('.regenerate')
    if (copy.top !== regenerate.top || copy.height !== regenerate.height || Math.abs(copy.right - regenerate.left) > 1) throw Error('回答操作按钮未并排对齐')
    await click('.copy-answer')
    const menu = rect('.copy-menu')
    if (!menu.height || menu.top < 0 || menu.left < 0 || menu.right > innerWidth || menu.bottom > copy.top ||
      rect('.copy-answer').left !== copy.left || rect('.regenerate').top !== regenerate.top ||
      rect('.follow input').top !== field.top || rect('.source').top !== source.top) throw Error('复制菜单越界或挤动问答内容')
    await click('.copy-menu .plain')
    if (rect('.copy-menu').height || !el('.turn-actions [role=status]')) throw Error('复制后菜单或提示错误')
    await click('.copy-answer')
    if (!el('.copy-menu button').classList.contains('plain')) throw Error('上次复制格式未记住')
    await click('.copy-menu .markdown')
    if (!output[0].startsWith('问：') || !output[1].startsWith('**问：**') ||
      output.some(s => !s.includes('（未找到依据）') || !s.includes('（部分有依据）') || !s.includes('原文😀') || s.includes('<img>'))) throw Error('复制结果有误')
    return { formats: output.length, remembered: true }
  } finally {
    if (previous) Object.defineProperty(navigator, 'clipboard', previous)
    else delete navigator.clipboard
    document.querySelector('.answers .heading button')?.click()
  }
}

window.checkFileSummary = async () => {
  const core = window.__TAURI__.core, original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  const type = (s, text) => { el(s).value = text; el(s).dispatchEvent(new Event('input')) }
  let cancelled = 0, runs = 0, follow = false, id
  core.invoke = async (cmd, args) => {
    if (cmd === 'search') {
      args.onEvent.onmessage({ event: 'batch', data: { hits: rows.slice(0, 2), verified: 2 } })
      args.onEvent.onmessage({ event: 'done', data: { total: 2, order: [1, 2], scores: [2, 1], elapsedMs: 1 } })
      return
    }
    if (cmd === 'document_outline') return { name: '示例', chars: 250000, sections: [
      { label: '第 1 页', first: 0, end: 1, chars: 100000 }, { label: '第 2 页', first: 1, end: 2, chars: 150000 }
    ] }
    if (cmd === 'stop_answer') { cancelled++; return }
    if (cmd === 'summarize_file' || cmd === 'ask') {
      const { req } = args
      if (cmd === 'ask') follow = req.conversation === id
      else {
        if (req.files[0].first !== 0 || req.files[0].end !== 1) throw Error('选页错误')
        id = req.id
        args.onProgress.onmessage({ done: 1, total: 9 })
        if (++runs === 1) { await pause(400); throw Error('已取消') }
        if (runs === 2) throw '分段要点的出处编号与原文不符，无法合并'
        if (runs === 3) throw '模型响应无效，请检查接口类型和模型名称'
      }
      return { conversation: id, question: req.question, text: '总结[399]。', sources: [
        { fileId: 1, name: '示例', location: '第 1 页', id: '399', body: '原文内容', quotes: ['内容'] }
      ], sentences: [{ start: 0, end: 8, ids: ['399'] }] }
    }
    return original(cmd, args)
  }
  try {
    type('.searchbox input', '长文档')
    await pause(320)
    await click('.result[data-index="0"]')
    await click('.preview-head .summarize')
    const end = el('.answers select:last-child')
    end.selectedIndex = 1
    end.dispatchEvent(new Event('change'))
    await nextFrame()
    if (!el('.answers .summarize').disabled) throw Error('超长范围未拦截')
    end.selectedIndex = 0
    end.dispatchEvent(new Event('change'))
    await nextFrame()
    await click('.answers .summarize')
    if (!el('.answers [role="status"]')?.textContent.includes('2 / 9')) throw Error('进度错误')
    await click('.answers .heading button')
    el('.result[data-index="0"]').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }))
    await nextFrame()
    await click('.file-menu')
    await click('.answers .summarize')
    await pause(420)
    const error = () => el('.answers [role="alert"]')?.textContent
    if (runs !== 2 || !error()?.includes('出处编号') || !el('.answers .scroll').textContent.includes('示例')
      || el('.answers .actions').textContent.trim() !== '重新生成') throw Error('分段失败提示或重试入口错误')
    await click('.answers .actions .primary')
    if (runs !== 3 || !error()?.includes('模型名称') || !el('.answers .actions').textContent.includes('接口设置')) throw Error('接口异常缺少设置入口')
    await click('.answers .actions .primary')
    if (runs !== 4 || error()) throw Error('重试未恢复总结')
    await click('.answers .citation')
    if (el('.answers .excerpt mark')?.textContent !== '内容' || !el('#answer-title').textContent.includes('399')) throw Error('总结出处跳转错误')
    await click('.answers .back')
    type('.answers .follow input', '还有吗')
    await nextFrame()
    await click('.answers .follow button')
    if (!follow || cancelled !== 1 || document.querySelectorAll('.answers article').length !== 2) throw Error('总结或追问错误')
    return { cancelled, runs, follow }
  } finally { el('.answers .heading button')?.click(); core.invoke = original }
}

window.checkCompare = async (save = false) => {
  const core = window.__TAURI__.core, original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  core.invoke = async (cmd, args) => {
    if (cmd === 'search') {
      args.onEvent.onmessage({ event: 'batch', data: { hits: rows.slice(0, 3), verified: 3 } })
      args.onEvent.onmessage({ event: 'done', data: { total: 3, order: [1, 2, 3], scores: [3, 2, 1], elapsedMs: 1 } })
      return
    }
    if (cmd === 'document_outline') return { name: '示例' + args.fileId, chars: 10, sections: [{ label: '第 1 页', first: 0, end: 1, chars: 10 }] }
    if (cmd === 'compare_files') {
      if (args.req.files.map(f => f.fileId).join() !== '2,1') throw Error('文件顺序错误')
      const sources = ['A3', 'B7'].map((id, i) => ({ id, offset: 0, fileId: 2 - i, name: '示例', body: '原文' + id, location: '第 1 页', quotes: [] }))
      let text = ''
      const sentences = ['same', 'different', 'only_a', 'only_b'].map((group, i) => {
        const start = text.length, ids = [['A3', 'B7'], ['B7'], ['A3'], ['B7']][i]
        text += '说法' + ids.map(id => '[' + id + ']').join('') + '\n'
        return { group, start, end: text.length, ids, verdict: i === 1 ? 'unsupported' : 'supported' }
      })
      return { conversation: args.req.id, question: args.req.question, text, sources, sentences }
    }
    return original(cmd, args)
  }
  try {
    el('.searchbox input').value = '对比样本'
    el('.searchbox input').dispatchEvent(new Event('input'))
    await pause(300)
    await click('.summary .pick')
    await click('.result[data-index="1"]')
    const mark = el('.result[data-picking][aria-selected=true] .pick-mark').getBoundingClientRect()
    if (mark.right >= el('.result[data-picking][aria-selected=true] .details').getBoundingClientRect().left) throw Error('对比勾选框遮挡文件信息')
    if (el('.summary .compare')) throw Error('应选两份文件')
    await click('.result[data-index="0"]')
    if (!el('.result[data-index="2"]').disabled || el('.summary .extract, .table-dialog')) throw Error('双文件对比的选择范围错误')
    await click('.result[data-index="0"]')
    if (el('.result[data-index="2"]').disabled || el('.summary .compare')) throw Error('取消选择后无法重新选取')
    await click('.result[data-index="0"]')
    await click('.summary .compare')
    if (save) await click('.answers .reply .add-evidence')
    const labels = Array.from(document.querySelectorAll('.answers .group'), e => e.textContent)
    if (labels.length !== 4 || document.querySelectorAll('.answers .missing').length !== 1) throw Error('对比分组错误')
    await click('.answers .citation')
    if (el('.answers mark')?.textContent !== '原文A3' || !el('#answer-title').textContent.includes('A3')) throw Error('出处定位错误')
    return labels
  } finally {
    el('.answers .heading button')?.click()
    if (el('.summary .pick')?.getAttribute('aria-pressed') === 'true') el('.summary .pick').click()
    core.invoke = original
  }
}

window.checkEvidence = async () => {
  const core = window.__TAURI__.core, original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  const items = [1, 2].map(id => ({ id, fileId: 1, name: '草稿', relPath: '目录/草稿', created: 1, quote: '摘录' + id, location: '第 1 页', stale: id === 2 }))
  const saved = [], outputs = []
  const clears = []
  core.invoke = async (cmd, args) => {
    if (cmd === 'evidence_add') { saved.push(args); return }
    if (cmd === 'evidence_list') return structuredClone(items)
    if (cmd === 'evidence_context') return ['前', '摘录1', '后']
    if (cmd === 'evidence_update') {
      if (args.order) items.sort((a, b) => args.order.indexOf(a.id) - args.order.indexOf(b.id))
      else items.find(e => e.id === args.id).note = args.note
      return
    }
    if (cmd === 'evidence_export') { outputs.push(args.output); return true }
    if (cmd === 'evidence_delete') { items.splice(items.findIndex(e => e.id === args.id), 1); return }
    if (cmd === 'evidence_clear') {
      clears.push(args)
      if (args.ids.join() !== items.map(row => row.id).join()) return false
      items.length = 0
      return true
    }
    return original(cmd, args)
  }
  try {
    await window.checkAnswers(true)
    await click('.answers .citation')
    await click('.answers .actions .add-evidence')
    await click('.answers .heading button')
    await window.checkCompare(true)
    if (el('.summary .pick')?.getAttribute('aria-pressed') === 'true') await click('.summary .pick')
    await click('.result[data-index="0"]')
    const range = document.createRange()
    range.selectNodeContents(el('.preview .reading-text'))
    const sel = getSelection()
    sel.removeAllRanges()
    sel.addRange(range)
    await click('.preview .add-evidence')
    if (saved.map(v => v.origin).join() !== 'answer,compare,preview' || saved[0].selections[0].start !== 19 ||
        saved[1].selections.length !== 2 || !saved[2].selections[0].end) throw Error('摘录入口错误')
    await click('.show-evidence')
    await click('.evidence .quote')
    if (el('.evidence mark')?.textContent !== '摘录1') throw Error('回到原文失败')
    await click('.evidence .heading button')
    await click('.evidence .edit')
    if (!el('.evidence .clear-all').disabled) throw Error('编辑备注时仍可清空')
    el('.evidence textarea').value = '备注示例'
    el('.evidence textarea').dispatchEvent(new Event('input'))
    await click('.evidence .save')
    await click('.evidence article .line:last-child button:nth-child(2)')
    await click('.evidence .markdown')
    await click('.evidence input[type="checkbox"]')
    await click('.evidence .docx')
    if (items[0].id !== 2 || !outputs[0].body.includes('备注示例') || outputs[0].body.includes('目录') ||
        !outputs[0].body.includes('原文已变化') || !JSON.stringify(outputs[1]).includes('目录/草稿')) throw Error('管理或导出失败')
    await click('.evidence .remove')
    await click('.evidence .remove')
    if (items.length !== 1) throw Error('删除失败')
    await click('.evidence .heading button')
    items.push({ ...items[0], id: 3, fileId: 2, name: '草稿二', stale: true })
    await click('.show-evidence')
    await click('.evidence .clear-all')
    const confirmation = el('.evidence-clear')
    if (!confirmation.open || !confirmation.textContent.includes('研发项目') || !confirmation.textContent.includes('2 条摘录')
        || !confirmation.textContent.includes('原文件') || document.activeElement !== el('.evidence-clear [autofocus]')) throw Error('清空确认范围或焦点错误')
    await click('.evidence-clear [autofocus]')
    if (confirmation.open || clears.length || items.length !== 2) throw Error('取消清空失败')
    await click('.evidence .clear-all')
    items.push({ ...items[0], id: 4, quote: '新摘录' })
    await click('.evidence-clear .primary')
    if (clears[0]?.ids.join() !== '1,3' || !el('.evidence [role=status]')?.textContent.includes('已更新')
        || document.querySelectorAll('.evidence article').length !== 3) throw Error('清单变化未保留摘录')
    await click('.evidence .clear-all')
    await click('.evidence-clear .primary')
    if (clears.length !== 2 || clears[1].generation !== saved[0].generation || clears[1].ids.join() !== '1,3,4'
        || items.length || el('.evidence .actions') || !el('.evidence').textContent.includes('暂无摘录')) throw Error('删除全部失败')
    await click('.evidence .heading button')
    await click('.show-evidence')
    if (el('.evidence .clear-all') || el('.evidence article')) throw Error('清空后重新打开失败')
    return { origins: saved.map(v => v.origin), formats: outputs.map(v => v.format), cancelled: true, refreshed: true, cleared: clears[1].ids.length, remaining: items.length }
  } finally {
    el('.evidence .heading button')?.click()
    core.invoke = original
  }
}

window.checkDiagnostics = async () => {
  let code = 'not_in_text'
  const core = window.__TAURI__.core, original = core.invoke
  const el = s => document.querySelector(s)
  const click = async s => { el(s).click(); await nextFrame(); await nextFrame() }
  core.invoke = async (cmd, args) => {
    if (cmd === 'search') {
      args.onEvent.onmessage({ event: 'batch', data: { hits: rows.slice(0, 2), verified: 2 } })
      args.onEvent.onmessage({ event: 'done', data: { total: 2, order: [1, 2], scores: [2, 1], elapsedMs: 1 } })
      return
    }
    if (cmd === 'diagnose') return { id: 1, code, report: { legacyIndex: true, steps: ['ok', code], flags: [], models: [
      { kind: 'ocr', state: 'ready', source: 'builtin' }, { kind: 'embedding', source: 'path', state: 'unreachable' },
    ] } }
    if (cmd === 'list_egress_log') return ['map','merge','compare','answer','verify','rewrite','extract'].map((task, id) => ({
      id, task, purpose: 'chat', mode: 'manual', at: 1000, endpoint: 'mock', files: [{ path: '#1/#2', turn: 2, chars: 12, pages: 0 }], ok: true
    }))
    return original(cmd, args)
  }
  try {
    el('.searchbox input').value = '诊断样本'
    el('.searchbox input').dispatchEvent(new Event('input'))
    await pause(280)
    await click('.why')
    await click('.search-tool .primary')
    const health = el('.model-health').textContent
    if (!health.includes('已暂停') || !health.includes('可用')) throw Error('本地模型状态缺失')
    for (const [state, label] of [['embedded_pending', '内嵌图片'], ['counting', '统计完整结果'], ['index_stale', '索引体检']]) {
      code = state
      await click('.search-tool .primary')
      const text = el('.search-tool').textContent
      if (!text.includes(label) || !text.includes('旧版索引')) throw Error('漏搜诊断状态缺失')
    }
    await click('.search-tool .actions button:last-child')
    await click('footer .local')
    await click('.privacy .heading button')
    const tasks = new Set(Array.from(document.querySelectorAll('.privacy article strong'), e => e.textContent))
    if (tasks.size !== 7) throw Error('外发任务类别不全')
    await click('.privacy .heading button')
    await click('.privacy .heading button:last-child')
    return { health, labels: tasks.size }
  } finally { core.invoke = original }
}
