// SPDX-License-Identifier: AGPL-3.0-only
import { effectScope } from 'vue'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { backend, searchPreferences, percent, sizeLabel, type SearchEvent } from './backend'
import { useSearch } from './search'
import { clearGroup, emptyFilters } from './filters'

let scope: ReturnType<typeof effectScope>
beforeEach(() => {
  vi.useFakeTimers()
  scope = effectScope()
})
afterEach(() => {
  scope.stop()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

function setup() {
  const state = scope.run(useSearch)!
  state.status.value = { projectId: 1, projects: [], indexing: false, roots: [], offline: 0, indexed: 3, generation: 1, partial: 0, failed: [] }
  return state
}

test('隐藏重复默认关闭，可从保存的搜索恢复和单独移除', async () => {
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  vi.spyOn(backend, 'cancel').mockResolvedValue()
  const state = setup()
  state.query.value = '预算'
  await vi.advanceTimersByTimeAsync(150)
  const spec = search.mock.calls[0][0]
  expect(spec.hideSimilar).toBe(false)
  state.restore({ ...spec, hideSimilar: true })
  await vi.advanceTimersByTimeAsync(150)
  expect(search.mock.calls[1][0].hideSimilar).toBe(true)
  expect(state.labels.value.map(item => item.group)).toEqual(['hideSimilar'])
  state.filters.value = clearGroup(state.filters.value, 'hideSimilar')
  await vi.advanceTimersByTimeAsync(150)
  expect(search.mock.calls[2][0].hideSimilar).toBe(false)
  expect(state.labels.value).toEqual([])
})

test('组字期间不查，停止输入 150 毫秒后只查最后的词', async () => {
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const state = setup()
  state.composing.value = true
  state.query.value = 'tu'
  await vi.advanceTimersByTimeAsync(200)
  state.composing.value = false
  state.query.value = '兔'
  await vi.advanceTimersByTimeAsync(100)
  state.query.value = '兔搜'
  await vi.advanceTimersByTimeAsync(149)
  expect(search).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(1)
  expect(search).toHaveBeenCalledTimes(1)
  expect(search.mock.calls[0][0].text).toBe('兔搜')
})

test('筛选与组字共用防抖，删除文件夹后取消旧查询并保留其他条件', async () => {
  const state = setup()
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const cancel = vi.spyOn(backend, 'cancel').mockResolvedValue()
  const roots = [1, 2].map(id => ({ id, label: '资料', excludes: [], path: '', shared: false, offline: false }))
  state.status.value = { ...state.status.value!, roots }
  state.options.regex = true
  state.query.value = '项目.*预算'
  state.composing.value = true
  state.filters.value = { ...emptyFilters(), roots: [2], types: 'pdf', min: '1', since: '2026-01-01' }
  await vi.advanceTimersByTimeAsync(300)
  expect(search).not.toHaveBeenCalled()
  state.composing.value = false
  await vi.advanceTimersByTimeAsync(150)
  const [req, send] = search.mock.calls[0]
  expect(req).toMatchObject({
    regex: true, text: '项目.*预算', within: [], approximate: false, synonyms: false,
    filter: { rootIds: [2], exts: ['pdf'], mtimeFrom: new Date(2026, 0, 1).getTime(), sizeMin: 1048576 },
  })
  state.status.value = { ...state.status.value!, roots: roots.slice(0, 1), generation: 2 }
  expect(cancel).toHaveBeenCalledExactlyOnceWith(req.queryId)
  send({ event: 'done', data: { elapsedMs: 123, total: 0, order: [], scores: [] } })
  expect(state.elapsed.value).toBeUndefined()
  await vi.advanceTimersByTimeAsync(150)
  expect(search).toHaveBeenCalledTimes(2)
  expect(search.mock.calls[1][0]).toMatchObject({ filter: { rootIds: [], exts: ['pdf'], sizeMin: 1048576 } })
  expect(state.labels.value.map(f => f.group)).toEqual(['types', 'date', 'size'])
})

test('迟到的旧结果不会覆盖新查询，清空时丢弃未完成的批次', async () => {
  const events: ((e: SearchEvent) => void)[] = []
  vi.spyOn(backend, 'search').mockImplementation(async (_, receive) => { events.push(receive) })
  const state = setup()
  state.query.value = '测试'
  await vi.advanceTimersByTimeAsync(150)
  state.options.word = true
  await vi.advanceTimersByTimeAsync(150)
  const finish = (elapsedMs: number): SearchEvent => ({
    event: 'done', data: { elapsedMs, order: [], scores: [], total: 0 },
  })
  events[1](finish(12))
  events[0](finish(99))
  expect(state.elapsed.value).toBe(12)
  state.query.value = ''
  events[1](finish(22))
  expect(state.elapsed.value).toBeUndefined()
  expect(state.pending.value).toBe(false)
})

test('有索引后自动执行预先输入的查询，表达式错误可以恢复', async () => {
  const state = scope.run(useSearch)!
  const search = vi.spyOn(backend, 'search').mockRejectedValueOnce('正则表达式有误')
  state.options.regex = true
  state.query.value = '['
  await vi.advanceTimersByTimeAsync(300)
  expect(search).not.toHaveBeenCalled()
  state.status.value = { projectId: 1, projects: [], indexing: false, roots: [], offline: 0, indexed: 1, generation: 1, failed: [], partial: 0 }
  await vi.advanceTimersByTimeAsync(150)
  expect(state.problem.value).toBe('正则表达式有误')
  expect(state.pending.value).toBe(false)
  state.query.value = '测试'
  expect(state.problem.value).toBe('')
})

test('命中按本次最高分换算，大小按二进制单位显示', () => {
  expect(percent(1, 3)).toBe(33)
  expect(percent(0, 0)).toBe(0)
  expect(sizeLabel(1024)).toBe('1 KB')
  expect(sizeLabel(2 ** 20)).toBe('1.0 MB')
})

test('仅文件名可与其余开关叠加，正则保留输入两端的空格', async () => {
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const state = setup()
  state.query.value = '  foo  '
  state.options.nameOnly = true
  state.options.caseSensitive = true
  state.options.word = true
  state.options.regex = true
  await vi.advanceTimersByTimeAsync(150)
  expect(search.mock.calls[0][0]).toMatchObject({
    text: '  foo  ', nameOnly: true, caseSensitive: true, word: true, regex: true,
  })
  state.options.nameOnly = false
  state.options.regex = false
  await vi.advanceTimersByTimeAsync(150)
  expect(search.mock.calls[1][0]).toMatchObject({ text: 'foo', nameOnly: false, regex: false })
})

test('仅有解析失败的文件时也能查询名称', async () => {
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const state = setup()
  state.status.value = { ...state.status.value!, indexed: 0, failed: [[9, 'password']] }
  state.query.value = '*.pdf'
  state.options.nameOnly = true
  await vi.advanceTimersByTimeAsync(150)
  expect(search).toHaveBeenCalledOnce()
  expect(search.mock.calls[0][0]).toMatchObject({ nameOnly: true, text: '*.pdf' })
})

test('简单正则无结果时才提供跨行选项，不自动扩大搜索范围', async () => {
  const state = setup()
  const request = vi.spyOn(backend, 'search').mockResolvedValue()
  state.options.regex = true
  state.options.word = true
  state.query.value = '项目.*预算'
  await vi.advanceTimersByTimeAsync(150)
  const [req, send] = request.mock.calls[0]
  expect(req.text).toBe('项目.*预算')
  expect(state.crossLine.value).toBeUndefined()
  send({ event: 'done', data: { total: 0, order: [], scores: [], elapsedMs: 0 } })
  const retry = state.crossLine.value!
  expect(retry.ordered).toBe('(?s)项目.*预算')
  expect(retry.either).toBe('(?s)项目.*预算|预算.*项目')
  await vi.advanceTimersByTimeAsync(300)
  expect(request).toHaveBeenCalledOnce()
  state.query.value = retry.either
  expect(state.crossLine.value).toBeUndefined()
  await vi.advanceTimersByTimeAsync(150)
  expect(request.mock.calls[1][0]).toMatchObject({ text: retry.either, regex: true, word: true })
})

test('普通搜索、仅文件名、已有匹配或复杂表达式不提供跨行改写', async () => {
  const state = setup()
  vi.spyOn(backend, 'search').mockImplementation(async (_, send) => {
    send({ event: 'done', data: { total: 0, order: [], scores: [], elapsedMs: 2 } })
  })
  state.query.value = '项目.*预算'
  await vi.advanceTimersByTimeAsync(150)
  expect(state.crossLine.value).toBeUndefined()
  state.options.regex = true
  state.options.nameOnly = true
  await vi.advanceTimersByTimeAsync(150)
  expect(state.crossLine.value).toBeUndefined()
  state.options.nameOnly = false
  for (const pattern of ['(?s)项目.*预算', '项目\\.*预算', '项目.*(预算|决算)', '项目.*预算.*报告', '项目[.*]预算']) {
    state.query.value = pattern
    await vi.advanceTimersByTimeAsync(150)
    expect(state.crossLine.value).toBeUndefined()
  }
  state.query.value = '项目.*项目'
  await vi.advanceTimersByTimeAsync(150)
  expect(state.crossLine.value).toEqual({ ordered: '(?s)项目.*项目', either: '' })
  state.hits.value = [{
    fileId: 1, name: '项目.txt', dir: '', container: null, memberDir: '', ext: 'txt', offline: false,
    score: 1, nameHit: false, size: 40, mtime: 0, count: 1,
  }]
  expect(state.crossLine.value).toBeUndefined()
})

test('到达的批次只追加，完成和切换排序时按文件编号保持选中并保留最高分', async () => {
  const state = setup()
  const request = vi.spyOn(backend, 'search').mockResolvedValue()
  const reorder = vi.spyOn(backend, 'reorder').mockResolvedValue([3, 9, 7])
  state.query.value = '报告'
  await vi.advanceTimersByTimeAsync(150)
  const [req, send] = request.mock.calls[0]
  expect(req).toMatchObject({ sort: 'score', desc: true })
  const row = (fileId: number) => ({
    fileId, name: '报告.txt', ext: 'txt', dir: '', container: null, memberDir: '', size: 100, mtime: 0, count: 0,
    nameHit: true, score: 0, offline: false,
  })
  send({ event: 'batch', data: { hits: [row(7), row(9)], verified: 2 } })
  state.selected.value = 1
  send({ event: 'batch', data: { hits: [row(3)], verified: 3 } })
  expect(state.hits.value.map(h => h.fileId)).toEqual([7, 9, 3])
  send({ event: 'done', data: { total: 3, order: [7, 3, 9], scores: [4, 2, 1], elapsedMs: 10 } })
  expect(state.selected.value).toBe(2)
  expect(state.bestScore.value).toBe(4)
  expect(state.hits.value.map(h => percent(h.score, state.bestScore.value))).toEqual([100, 50, 25])
  const next = { sort: 'size', desc: false } as const
  await state.reorder(next)
  expect(reorder).toHaveBeenCalledWith(req.queryId, 1, next)
  expect(request).toHaveBeenCalledOnce()
  expect(state.selected.value).toBe(1)
  expect(state.hits.value.map(h => h.fileId)).toEqual([3, 9, 7])
  expect(state.hits.value.map(h => h.score)).toEqual([2, 1, 4])
  expect(state.order.value).toEqual(next)
  state.query.value = '其他'
  await vi.advanceTimersByTimeAsync(150)
  expect(request.mock.calls[1][0]).toMatchObject(next)
})

test('排序失败保留原结果，过期排序不会覆盖新查询', async () => {
  const state = setup()
  const request = vi.spyOn(backend, 'search').mockResolvedValue()
  const reorder = vi.spyOn(backend, 'reorder').mockRejectedValueOnce('失败')
  state.query.value = '测试'
  await vi.advanceTimersByTimeAsync(150)
  const send = request.mock.calls[0][1]
  const hit = { fileId: 5, name: '测试.md', ext: 'md', dir: '', container: null, memberDir: '', size: 4, mtime: 0, count: 1, nameHit: true, offline: false, score: 0 }
  send({ event: 'batch', data: { hits: [hit], verified: 1 } })
  send({ event: 'done', data: { total: 1, order: [5], scores: [3], elapsedMs: 2 } })
  await state.reorder({ sort: 'type', desc: true })
  expect(state.order.value.sort).toBe('score')
  expect(state.hits.value[0].fileId).toBe(5)
  expect(state.problem.value).toContain('排序失败')
  reorder.mockResolvedValueOnce([5])
  const inflight = state.reorder({ sort: 'mtime', desc: false })
  state.query.value = '修改'
  await inflight
  expect(state.stale.value).toBe(true)
  expect(state.hits.value.map(h => h.fileId)).toEqual([5])
  expect(state.sorting.value).toBe(false)
  expect(state.order.value.sort).toBe('score')
  expect(state.problem.value).toBe('')
})

test('改词、清空和退出立即取消在途任务，不等待下一次防抖', async () => {
  const state = setup()
  const requests = vi.spyOn(backend, 'search').mockResolvedValue()
  const cancel = vi.spyOn(backend, 'cancel').mockResolvedValue()
  state.query.value = '甲'
  await vi.advanceTimersByTimeAsync(150)
  const [first, send] = requests.mock.calls[0]
  send({ event: 'started', data: { candidates: 1000 } })
  send({ event: 'batch', data: { hits: [], verified: 50 } })
  expect([state.candidates.value, state.verified.value]).toEqual([1000, 50])
  state.query.value = '乙'
  expect(cancel).toHaveBeenCalledWith(first.queryId)
  expect(requests).toHaveBeenCalledOnce()
  send({ event: 'failed', data: { code: 'read_error', message: '读取失败' } })
  expect(state.problem.value).toBe('')
  expect(state.candidates.value).toBeUndefined()
  expect(state.verified.value).toBe(0)
  state.query.value = '丙'
  await vi.advanceTimersByTimeAsync(150)
  state.query.value = ''
  expect(cancel).toHaveBeenLastCalledWith(requests.mock.calls[1][0].queryId)
  state.query.value = '丁'
  await vi.advanceTimersByTimeAsync(150)
  scope.stop()
  expect(cancel).toHaveBeenLastCalledWith(requests.mock.calls[2][0].queryId)
  expect(cancel).toHaveBeenCalledTimes(3)
})

test('失败事件终止搜索，后续迟到的完成消息无效', async () => {
  const state = setup()
  const requests = vi.spyOn(backend, 'search').mockResolvedValue()
  vi.spyOn(backend, 'cancel').mockResolvedValue()
  state.query.value = '资料'
  await vi.advanceTimersByTimeAsync(150)
  const send = requests.mock.calls[0][1]
  send({ event: 'failed', data: { code: 'read_error', message: '读取失败' } })
  send({ event: 'done', data: { total: 0, order: [], scores: [], elapsedMs: 2 } })
  expect(state.pending.value).toBe(false)
  expect(state.elapsed.value).toBeUndefined()
  expect(state.problem.value).toBe('读取失败')
})

test('同一屏只取缺失的摘要，快速滚动跳过中间屏，换词后丢弃旧摘要', async () => {
  const state = setup()
  const requests = vi.spyOn(backend, 'search').mockResolvedValue()
  const snippet = { fileId: 1, text: '示例', marks: [] }
  function deferred() {
    let resolve!: (rows: typeof snippet[]) => void
    const promise = new Promise<typeof snippet[]>(done => { resolve = done })
    return { promise, resolve }
  }
  const first = deferred()
  const slow = deferred()
  const read = vi.spyOn(backend, 'snippets')
    .mockReturnValueOnce(first.promise)
    .mockResolvedValueOnce([{ ...snippet, fileId: 4 }])
    .mockReturnValueOnce(slow.promise)
  state.query.value = '示例'
  await vi.advanceTimersByTimeAsync(150)
  const id = requests.mock.calls[0][0].queryId
  const task = state.loadVisible([1])
  void state.loadVisible([2, 3])
  void state.loadVisible([1, 4])
  first.resolve([snippet])
  await task
  expect(read.mock.calls).toEqual([[id, [1]], [id, [4]]])
  expect(state.snippets.size).toBe(2)
  const next = state.loadVisible([4, 5])
  expect(read).toHaveBeenLastCalledWith(id, [5])
  state.query.value = '新内容'
  slow.resolve([{ ...snippet, fileId: 5 }])
  await next
  expect(state.snippets.size).toBe(0)
})

test('切换项目后清除上一项目的文件夹限制，保留关键词和其他筛选', async () => {
  const state = setup()
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const cancel = vi.spyOn(backend, 'cancel').mockResolvedValue()
  const roots = [{ id: 1, label: '共用', path: '', excludes: [], shared: true, offline: false }]
  state.status.value = { ...state.status.value!, roots }
  state.filters.value = { ...emptyFilters(), roots: [1], types: 'xlsx' }
  state.query.value = '报表'
  await vi.advanceTimersByTimeAsync(150)
  state.status.value = { ...state.status.value!, projectId: 2, generation: 2 }
  expect(cancel).toHaveBeenCalledWith(search.mock.calls[0][0].queryId)
  await vi.advanceTimersByTimeAsync(150)
  expect(search).toHaveBeenCalledTimes(2)
  expect(search.mock.calls[1][0]).toMatchObject({ text: '报表', filter: { rootIds: [], exts: ['xlsx'] } })
  state.status.value = { ...state.status.value!, roots: [], indexed: 0, projectId: 3 }
  await vi.advanceTimersByTimeAsync(300)
  expect(search).toHaveBeenCalledTimes(2)
  expect(state.hits.value).toHaveLength(0)
})

test('智能找文件只在主动选择时发问题，保留目录和大小，支持撤销', async () => {
  const local = vi.spyOn(backend, 'search').mockResolvedValue()
  const remote = vi.spyOn(backend, 'interpret').mockResolvedValue({
    text: '水务 方案 OR 规划 -初稿', exts: ['pptx', 'ppt'], mtimeFrom: '2026-11-01', mtimeTo: '2026-11-30', nameOnly: true,
  })
  const state = setup()
  state.filters.value = { ...emptyFilters(), types: 'xlsx', min: '2', roots: [1] }
  state.options.regex = true
  state.query.value = '上个月文件名含水务的方案或者规划，演示文稿，不含初稿'
  const original = state.query.value
  vi.setSystemTime(new Date(2026, 11, 1, 0, 1))
  await vi.advanceTimersByTimeAsync(160)
  expect(remote).not.toHaveBeenCalled()
  await state.interpret()
  await vi.advanceTimersByTimeAsync(160)
  expect(remote).toHaveBeenCalledWith(original, '2026-12-01', true)
  expect(local.mock.lastCall![0]).toMatchObject({
    text: '水务 方案 OR 规划 -初稿', regex: false, nameOnly: true, filter: { rootIds: [1], sizeMin: 2097152,
    exts: ['pptx', 'ppt'], mtimeFrom: +new Date(2026, 10, 1), mtimeTo: +new Date(2026, 11, 1) - 1 },
  })
  state.undoInterpret()
  expect(state.query.value).toBe(original)
  expect(state.options.regex).toBe(true)
  expect(state.filters.value.types).toBe('xlsx')
  expect(remote).toHaveBeenCalledTimes(1)
})

test('忽略旧问题和旧项目的转换结果，失败后按原句检索', async () => {
  const local = vi.spyOn(backend, 'search').mockResolvedValue()
  const remote = vi.spyOn(backend, 'interpret').mockResolvedValue({
    text: '旧条件', exts: [], mtimeFrom: null, mtimeTo: null, nameOnly: false,
  })
  const state = setup()
  state.query.value = '原问题'
  const editing = state.interpret()
  state.query.value = '新问题'
  await editing
  expect(state.query.value).toBe('新问题')
  const switching = state.interpret()
  state.status.value = { ...state.status.value!, projectId: 2 }
  await switching
  expect(state.query.value).toBe('新问题')
  remote.mockRejectedValueOnce('模型返回的检索条件无效')
  state.options.regex = true
  await state.interpret()
  await vi.advanceTimersByTimeAsync(160)
  expect(state.fallback.value).toContain('关键词检索')
  expect(local.mock.lastCall![0]).toMatchObject({ text: '新问题', regex: false })
})

test('同一项目的索引刷新保留第一次转换，等待期间再次点击不重复外发', async () => {
  const local = vi.spyOn(backend, 'search').mockResolvedValue()
  const remote = vi.spyOn(backend, 'interpret').mockResolvedValue({
    text: '预算', exts: ['xlsx'], mtimeFrom: null, mtimeTo: null, nameOnly: false,
  })
  const state = setup()
  state.query.value = '找项目预算表'
  const first = state.interpret()
  state.status.value = { ...state.status.value!, indexed: 4, generation: 2 }
  expect(state.interpreting.value).toBe(true)
  await state.interpret()
  await first
  expect(remote).toHaveBeenCalledTimes(1)
  expect(state.query.value).toBe('预算')
  state.status.value = { ...state.status.value!, generation: 3 }
  await vi.advanceTimersByTimeAsync(160)
  expect(local.mock.lastCall![0]).toMatchObject({ text: '预算', filter: { exts: ['xlsx'] } })
  expect(state.previous.value?.question).toBe('找项目预算表')
  state.undoInterpret()
  expect(state.query.value).toBe('找项目预算表')
})

test('同项目刷新不清除回退提示，主动修改筛选条件仍让旧回复失效', async () => {
  const remote = vi.spyOn(backend, 'interpret').mockRejectedValueOnce('请求失败')
  const state = setup()
  state.query.value = '找预算'
  const first = state.interpret()
  state.status.value = { ...state.status.value!, generation: 2 }
  await first
  expect(state.fallback.value).toContain('关键词检索')
  remote.mockResolvedValueOnce({ text: '预算', exts: [], mtimeFrom: null, mtimeTo: null, nameOnly: false })
  const pending = state.interpret()
  state.options.regex = true
  await pending
  expect(state.query.value).toBe('找预算')
  expect(state.options.regex).toBe(true)
})

function abbreviationSearch(text = 'dsth', count = 1) {
  const state = setup()
  const local = vi.spyOn(backend, 'search').mockImplementation(async (_, send) => {
    const hit = { fileId: 1, name: '示例.txt', dir: '', container: null, memberDir: '', ext: 'txt', size: 10, mtime: 0, count, nameHit: true, offline: false, score: 0 }
    send({ event: 'batch', data: { hits: [hit], verified: 1 } })
    send({ event: 'done', data: { total: 1, order: [1], scores: [1], elapsedMs: 2 } })
  })
  vi.spyOn(backend, 'cancel').mockResolvedValue()
  vi.spyOn(backend, 'interpret').mockResolvedValue({
    text, probe: 'dsth', nameOnly: false, exts: [], mtimeFrom: null, mtimeTo: null,
  })
  const expand = vi.spyOn(backend, 'expandTerm').mockResolvedValue(['动态试验台', '"Dynamic System Test Hub"'])
  state.filters.value = { ...emptyFilters(), roots: [1], types: 'txt', min: '2' }
  state.query.value = 'dsth'
  return { state, local, expand }
}

test('复用已完成的首轮检索，只传查询编号，补搜保留原词和筛选，撤销不再核对', async () => {
  const { state, local, expand } = abbreviationSearch()
  await vi.advanceTimersByTimeAsync(160)
  expect(expand).not.toHaveBeenCalled()
  await state.interpret()
  expect(expand).toHaveBeenCalledExactlyOnceWith(local.mock.calls[0][0].queryId)
  await vi.advanceTimersByTimeAsync(160)
  expect(local).toHaveBeenCalledTimes(2)
  expect(local.mock.lastCall![0]).toMatchObject({
    text: 'dsth OR 动态试验台 OR "Dynamic System Test Hub"', filter: { exts: ['txt'], rootIds: [1], sizeMin: 2097152 },
  })
  expect(state.interpreting.value).toBe(false)
  state.undoInterpret()
  await vi.advanceTimersByTimeAsync(160)
  expect(state.query.value).toBe('dsth')
  expect(expand).toHaveBeenCalledTimes(1)
})

test('复杂问题先查原词再补搜，保留其余关键词和排除词，可一次撤销', async () => {
  const { state, local, expand } = abbreviationSearch('dsth 电池 OR battery -初稿')
  state.query.value = '找 dsth 的电池资料，排除初稿'
  await state.interpret()
  await vi.advanceTimersByTimeAsync(350)
  expect(local.mock.calls.map(([q]) => q.text)).toEqual([
    'dsth 电池 OR battery -初稿', 'dsth OR 动态试验台 OR "Dynamic System Test Hub" 电池 OR battery -初稿',
  ])
  expect(expand).toHaveBeenCalledTimes(1)
  state.undoInterpret()
  expect(state.query.value).toBe('找 dsth 的电池资料，排除初稿')
})

test.each(['撤销', '切换项目', '修改输入', '刷新索引'])('核对时%s，忽略晚到的别名且不重新外发', async action => {
  const { state, expand } = abbreviationSearch()
  let finish!: (terms: string[]) => void
  expand.mockReturnValue(new Promise<string[]>(resolve => { finish = resolve }))
  await vi.advanceTimersByTimeAsync(160)
  const request = state.interpret()
  await vi.advanceTimersByTimeAsync(1)
  expect(state.hits.value).toHaveLength(1)
  expect(state.interpreting.value).toBe(true)
  if (action === '撤销') state.undoInterpret()
  if (action === '切换项目') state.status.value = { ...state.status.value!, projectId: 2 }
  if (action === '修改输入') state.query.value = '新词'
  if (action === '刷新索引') state.status.value = { ...state.status.value!, generation: 2 }
  finish(['旧别名'])
  await request
  await vi.advanceTimersByTimeAsync(160)
  expect(state.query.value).toBe(action === '修改输入' ? '新词' : 'dsth')
  expect(state.interpreting.value).toBe(false)
  expect(expand).toHaveBeenCalledTimes(1)
})

test.each(['仅文件名', '文件名命中', '未获许可'])('%s时保留首轮搜索', async action => {
  const { state, local, expand } = abbreviationSearch('dsth', action === '文件名命中' ? 0 : 1)
  state.options.nameOnly = action === '仅文件名'
  expand.mockRejectedValueOnce('未同意发送资料')
  await state.interpret()
  await vi.advanceTimersByTimeAsync(350)
  expect(expand).toHaveBeenCalledTimes(1)
  expect(state.options.nameOnly).toBe(action === '仅文件名')
  expect(state.query.value).toBe('dsth')
  expect(state.hits.value).toHaveLength(1)
  expect(state.interpreting.value).toBe(false)
  expect(local).toHaveBeenCalledTimes(1)
})

test('再次点击智能找文件不会把本机提取的别名作为新问题发送', async () => {
  const { state } = abbreviationSearch()
  await state.interpret()
  await vi.advanceTimersByTimeAsync(350)
  expect(state.query.value).toContain('动态试验台')
  await state.interpret()
  await vi.advanceTimersByTimeAsync(350)
  expect(vi.mocked(backend.interpret).mock.calls.map(([question]) => question)).toEqual(['dsth', 'dsth'])
  state.undoInterpret()
  expect(state.query.value).toBe('dsth')
})

test('历史只记录停留三秒的最终查询，零结果也可记录', async () => {
  const spy = vi.spyOn(backend, 'historyRecord').mockResolvedValue()
  vi.spyOn(backend, 'search').mockImplementation(async (_, send) => {
    send({ event: 'done', data: { elapsedMs: 4, total: 0, order: [], scores: [] } })
  })
  const state = setup()
  state.query.value = '上'
  await vi.advanceTimersByTimeAsync(3149)
  state.query.value = '上海'
  await vi.advanceTimersByTimeAsync(3149)
  expect(spy).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(1)
  expect(spy).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ text: '上海' }), 0, 1)
  state.remember()
  expect(spy).toHaveBeenCalledTimes(1)
  expect(spy.mock.calls[0][0]).not.toHaveProperty('sort')
})

test('主动预览触发记录，取消和关闭历史时不写入', async () => {
  const spy = vi.spyOn(backend, 'historyRecord').mockResolvedValue()
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const state = setup()
  const done: SearchEvent = { event: 'done', data: { elapsedMs: 4, total: 0, order: [], scores: [] } }
  state.query.value = '一'
  await vi.advanceTimersByTimeAsync(150)
  state.remember()
  search.mock.calls[0][1](done)
  expect(spy).toHaveBeenCalledTimes(1)
  state.query.value = '二'
  await vi.advanceTimersByTimeAsync(150)
  search.mock.calls[1][1](done)
  state.query.value = ''
  await vi.advanceTimersByTimeAsync(3200)
  searchPreferences.history = false
  try {
    state.query.value = '三'
    await vi.advanceTimersByTimeAsync(150)
    search.mock.calls[2][1](done)
    state.remember()
    await vi.advanceTimersByTimeAsync(3200)
    expect(spy).toHaveBeenCalledTimes(1)
  } finally { searchPreferences.history = true }
})

test('近似结果追加在精确结果之后，保留精确分数和历史条数', async () => {
  searchPreferences.approximate = true
  try {
    const history = vi.spyOn(backend, 'historyRecord').mockResolvedValue()
    const request = vi.spyOn(backend, 'search').mockResolvedValue()
    const state = setup()
    state.query.value = 'battery'
    await vi.advanceTimersByTimeAsync(150)
    const send = request.mock.calls[0][1]
    const row = { fileId: 3, name: 'battery.txt', ext: 'txt', dir: '', container: null, memberDir: '', size: 9, mtime: 0, count: 1, nameHit: true, offline: false, score: 0 }
    send({ event: 'batch', data: { hits: [row], verified: 1 } })
    send({ event: 'done', data: { total: 1, order: [3], scores: [2], elapsedMs: 1 } })
    send({ event: 'approx', data: { hits: [{ ...row, approx: true, fileId: 1 }] } })
    send({ event: 'approxDone', data: { total: 1, order: [1], scores: [9] } })
    state.remember()
    expect(history.mock.calls[0][1]).toBe(1)
    expect(state.hits.value.map(h => h.fileId)).toEqual([3, 1])
    expect(state.bestScore.value).toBe(2)
    expect(state.approxBest.value).toBe(9)
    state.query.value = 'changed'
    send({ event: 'approx', data: { hits: [row] } })
    expect(state.stale.value).toBe(true)
    expect(state.hits.value.map(h => h.fileId)).toEqual([3, 1])
  } finally { searchPreferences.approximate = false }
})

test('重跑历史完整恢复嵌套选项和日期范围，忽略已移除目录', async () => {
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  const state = setup()
  const layer = { text: '归档', nameOnly: true, regex: false, caseSensitive: true, word: false,
    synonyms: false, approximate: false, within: [], filter: { rootIds: [98], exts: ['pdf'], folders: [] } }
  const filter = { rootIds: [], folders: [], exts: ['md', ''], sizeMin: 0, sizeMax: 654321,
    mtimeFrom: new Date(2026, 1, 1).getTime(), mtimeTo: new Date(2026, 2, 1).getTime() - 1 }
  expect(state.restore({ ...layer, text: '预算', nameOnly: false, regex: true, filter, within: [layer] })).toBe(1)
  await vi.advanceTimersByTimeAsync(160)
  expect(search).toHaveBeenCalledTimes(1)
  expect(search.mock.calls[0][0]).toMatchObject({ filter, text: '预算', regex: true, nameOnly: false,
    within: [{ text: '归档', nameOnly: true, caseSensitive: true, filter: { rootIds: [], exts: ['pdf'] } }] })
})

test('临时搜索停留和主动预览均不写入历史', async () => {
  const history = vi.spyOn(backend, 'historyRecord').mockResolvedValue()
  vi.spyOn(backend, 'search').mockImplementation(async (req, send) => {
    expect(req.adhoc).toBe(123)
    send({ event: 'done', data: { total: 0, order: [], scores: [], elapsedMs: 1 } })
  })
  const state = setup()
  state.adhoc.value = 123
  state.query.value = '临时查询'
  await vi.advanceTimersByTimeAsync(4000)
  state.remember()
  expect(history).not.toHaveBeenCalled()
})

test('首屏排定后可翻页，后台计数与新查询隔离', async () => {
  const state = setup()
  const search = vi.spyOn(backend, 'search').mockResolvedValue()
  vi.spyOn(backend, 'cancel').mockResolvedValue()
  state.query.value = '报告'
  await vi.advanceTimersByTimeAsync(150)
  const [, send] = search.mock.calls[0]
  const row = (fileId: number) => ({
    fileId, name: '报告.txt', ext: 'txt', dir: '', container: null, memberDir: '', size: 100, mtime: 0, count: 0,
    nameHit: true, score: 0, offline: false,
  })
  send({ event: 'started', data: { candidates: 3000, ranking: true } })
  send({ event: 'batch', data: { hits: Array.from({ length: 501 }, (_, i) => row(i)), verified: 1024 } })
  expect(state.hits.value).toHaveLength(0)
  const order = Array.from({ length: 500 }, (_, i) => 500 - i)
  const scores = order.map(id => id + 1)
  send({ event: 'ranked', data: { order, scores, verified: 1024, total: null } })
  expect(state.hits.value[0]).toMatchObject({ fileId: 500, score: 501 })
  expect(state.currentSpec.value?.text).toBe('报告')
  expect(state.ranked.value).toBe(500)
  state.selected.value = 499
  send({ event: 'batch', data: { hits: [row(501)], verified: 2048 } })
  send({ event: 'counting', data: { verified: 2048, candidates: 3000, matched: 502 } })
  expect(state.matched.value).toBe(502)
  expect(state.hits.value.map(h => h.fileId)).toEqual([...order, 0, 501])
  send({ event: 'done', data: { total: 502, order: [...order, 501, 0], scores: [...scores, 1, 0], elapsedMs: 700 } })
  expect(state.selected.value).toBe(499)
  expect(state.hits.value.slice(0, 500).map(h => h.fileId)).toEqual(order)
  state.query.value = '新查询'
  send({ event: 'ranked', data: { order, scores, verified: 1024, total: 1100 } })
  expect(state.hits.value).toHaveLength(502)
  expect(state.stale.value).toBe(true)
  expect(state.ranked.value).toBe(0)
  expect(state.knownTotal.value).toBeUndefined()
})

test('保留旧画面，先到的分布暂存，首批交接，同编号文件重新读摘要', async () => {
  const state = setup()
  const request = vi.spyOn(backend, 'search').mockResolvedValue()
  vi.spyOn(backend, 'cancel').mockResolvedValue()
  const row = { fileId: 2, name: '测试', ext: 'txt', dir: '', container: null, memberDir: '', size: 3, mtime: 0, count: 1, nameHit: true, offline: false, score: 0 }
  const batch = { event: 'batch', data: { hits: [row], verified: 1 } } as const
  state.query.value = '甲'
  await vi.advanceTimersByTimeAsync(150)
  const [first, send] = request.mock.calls[0]
  send({ ...batch, data: { hits: [row], verified: 1 } })
  send({ event: 'done', data: { total: 1, order: [2], scores: [1], elapsedMs: 4 } })
  state.snippets.set(2, { fileId: 2, text: '甲', marks: [] })
  state.query.value = '乙'
  expect(state.shown.value).toBe(first.queryId)
  await vi.advanceTimersByTimeAsync(199)
  const [next, update] = request.mock.calls[1]
  update({ event: 'facets', data: { types: [], folders: [], years: [], approx: 1 } })
  expect(state.facets.value).toBeUndefined()
  expect(state.snippets.get(2)?.text).toBe('甲')
  expect(state.dimmed.value).toBe(false)
  await vi.advanceTimersByTimeAsync(1)
  expect(state.dimmed.value).toBe(true)
  update({ event: 'batch', data: { hits: [row], verified: 1 } })
  expect(state.shown.value).toBe(next.queryId)
  expect(state.facets.value?.approx).toBe(1)
  expect(state.stale.value || state.dimmed.value).toBe(false)
  expect(state.snippets.size).toBe(0)
  state.query.value = '丙'
  state.status.value = { ...state.status.value!, generation: 2 }
  expect(state.hits.value).toEqual([])
  expect(state.shown.value).toBeUndefined()
})
