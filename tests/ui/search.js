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
let sentAt = 0
let completed = 0
let snippetReads = 0
let updateStatus

window.__TAURI__ = { core: { Channel: class {}, async invoke(command, args) {
  if (command === 'input_ready') return 210
  if (command === 'index_status') {
    updateStatus = data => args.onEvent.onmessage({ event: 'ready', data })
    return updateStatus(statusFixture)
  }
  if (command === 'cancel_search') {
    if (current === args.queryId) current = 0
    return
  }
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
  result = rows.filter(row => (!req.rootIds.length || req.rootIds.includes(row.root))
    && (!req.exts.length || req.exts.includes(row.ext))
    && row.mtime >= (req.mtimeFrom ?? -Infinity) && row.mtime <= (req.mtimeTo ?? Infinity)
    && row.size >= (req.sizeMin ?? 0) && row.size <= (req.sizeMax ?? Infinity))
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
  dialog.querySelector('.root-choices input').click()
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

window.checkOrdering = async () => {
  const field = document.querySelector('.searchbox input')
  const press = key => field.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
  const currentName = () => document.querySelector('.current .filename strong')?.title
  const select = document.querySelector('.ordering select')
  const direction = document.querySelector('.ordering button')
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
  for (const sort of ['size', 'mtime', 'type', 'score', 'default']) {
    select.value = sort
    select.dispatchEvent(new Event('change', { bubbles: true }))
    await check()
    if (select.value !== sort) throw Error('排序字段异常')
    direction.click()
    await check()
  }
  return { checked, keyboardIndex }
}

// 在刚载入的页面上用模拟目录选择器和项目快照验证界面命令，不调用系统文件管理器。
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
    await click('.new-project')
    await type('.project-fields input', project.name)
    await type('#paths', '"/sample/甲 组"\n/sample/乙\n/sample/乙')
    await click('.project-fields button')
    if (el('#paths').value !== expected.join('\n')) throw Error('批量选择合并错误')
    await click('.project-actions .primary')
    if (el('.folder span').innerText !== project.name || !el('footer').innerText.includes('9')) throw Error('项目切换失败')
    await click('.folder')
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
