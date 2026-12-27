// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { backend, type ReleaseCheck } from './backend'
import { createUpdates } from './updates'

const on = { autoUpdateChecks: true, disableUpdateChecks: false }
const off = { ...on, autoUpdateChecks: false }
const day = 24 * 60 * 60 * 1000
const newer: ReleaseCheck = { status: 'available', tag: 'v0.10' }

beforeEach(() => {
  vi.useFakeTimers()
  const store = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => store.set(key, value),
  })
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

test('未设置时默认自动检查，手动关闭后停止', async () => {
  const run = vi.spyOn(backend, 'checkUpdate').mockResolvedValue(newer)
  const updates = createUpdates()
  updates.configure({})
  await vi.advanceTimersByTimeAsync(3000)
  expect(run).toHaveBeenCalledTimes(1)
  expect(updates.available.value).toBe('v0.10')
  updates.configure(off)
  await vi.advanceTimersByTimeAsync(day)
  expect(run).toHaveBeenCalledTimes(1)
  expect(updates.available.value).toBe('')
})

test('保存的关闭偏好和旧版禁用设置优先', async () => {
  const run = vi.spyOn(backend, 'checkUpdate').mockResolvedValue(newer)
  const updates = createUpdates()
  updates.configure(off)
  await vi.advanceTimersByTimeAsync(day)
  updates.configure(on)
  updates.configure({ ...on, disableUpdateChecks: true })
  await vi.advanceTimersByTimeAsync(day)
  expect(run).not.toHaveBeenCalled()
  expect(updates.available.value).toBe('')
})

test('重启恢复新版提示，满 24 小时才重查，版本已最新时清除提示', async () => {
  const run = vi.spyOn(backend, 'checkUpdate').mockResolvedValueOnce(newer).mockResolvedValue({ status: 'current' })
  const first = createUpdates()
  first.configure(on)
  expect(run).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(3000)
  expect(first.available.value).toBe('v0.10')
  expect(run).toHaveBeenCalledWith()
  first.configure(off)
  expect(first.available.value).toBe('')
  await vi.advanceTimersByTimeAsync(day / 2)
  const second = createUpdates()
  second.configure(on)
  expect(second.available.value).toBe('v0.10')
  await vi.advanceTimersByTimeAsync(day / 2 - 1)
  expect(run).toHaveBeenCalledTimes(1)
  await vi.advanceTimersByTimeAsync(1)
  expect(run).toHaveBeenCalledTimes(2)
  expect(second.available.value).toBe('')
})

test('手动检查共用进行中的请求，关闭后忽略延迟返回的提示', async () => {
  let finish!: (result: ReleaseCheck) => void
  const run = vi.spyOn(backend, 'checkUpdate').mockReturnValue(new Promise(resolve => { finish = resolve }))
  const updates = createUpdates()
  updates.configure(on)
  await vi.advanceTimersByTimeAsync(3000)
  expect(updates.checking.value).toBe(true)
  const manual = updates.check()
  expect(run).toHaveBeenCalledTimes(1)
  updates.configure(off)
  finish(newer)
  expect(await manual).toEqual(newer)
  expect(updates.checking.value).toBe(false)
  expect(updates.available.value).toBe('')
  await vi.advanceTimersByTimeAsync(day)
  expect(run).toHaveBeenCalledTimes(1)
})

test('断网后重启也按天重试，用户仍可手动检查', async () => {
  const run = vi.spyOn(backend, 'checkUpdate').mockRejectedValueOnce(Error('离线')).mockResolvedValue(newer)
  const first = createUpdates()
  first.configure(on)
  await vi.advanceTimersByTimeAsync(3000)
  expect(first.checking.value).toBe(false)
  first.configure(off)
  const next = createUpdates()
  next.configure(on)
  await vi.advanceTimersByTimeAsync(day - 1)
  expect(run).toHaveBeenCalledTimes(1)
  await next.check()
  expect(next.available.value).toBe('v0.10')
  await vi.advanceTimersByTimeAsync(day - 1)
  expect(run).toHaveBeenCalledTimes(2)
  await vi.advanceTimersByTimeAsync(1)
  expect(run).toHaveBeenCalledTimes(3)
})
