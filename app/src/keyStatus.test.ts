// SPDX-License-Identifier: AGPL-3.0-only
import { effectScope, nextTick, ref } from 'vue'
import { afterEach, expect, test, vi } from 'vitest'
import { backend, type Privacy } from './backend'
import { useKeyStatus } from './keyStatus'

function setup() {
  vi.useFakeTimers()
  const scope = effectScope()
  const address = ref('')
  const policy: Privacy['policy'] = {
    global: 'manual', chat: { endpoint: '', model: '' }, embedding: { endpoint: '', model: '' },
    image: 'local', embedded: null, pdf: 'local', endpoint: '', model: '', trusted: [],
  }
  const state = scope.run(() => useKeyStatus(
    slot => slot === 'chat' ? address.value : '',
    () => ({ ...policy, chat: { ...policy.chat, endpoint: address.value } }),
  ))!
  const change = async (endpoint: string) => {
    address.value = endpoint
    await nextTick()
    await vi.advanceTimersByTimeAsync(200)
  }
  return { scope, state, change }
}

afterEach(() => {
  vi.restoreAllMocks()
  vi.useRealTimers()
})

test('只查已配置接口的凭据状态，旧服务的迟到回复不能冒充新服务', async () => {
  let finish!: (saved: boolean) => void
  const read = vi.spyOn(backend, 'credentialSaved')
    .mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    .mockResolvedValueOnce(false)
    .mockRejectedValueOnce('系统凭据库不可用')
  const { scope, state, change } = setup()
  expect(read).not.toHaveBeenCalled()
  await change('https://one.example/v1/chat/completions')
  expect(state.states.chat).toBe('checking')
  await change('https://two.example/v1/responses')
  finish(true)
  await nextTick()
  expect(state.states.chat).toBe('empty')
  await change('https://two.example/v1/chat/completions')
  expect(state.states.chat).toBe('unknown')
  expect(read.mock.calls.map(([slot]) => slot)).toEqual(['chat', 'chat', 'chat'])
  scope.stop()
})

test('写入与删除立即刷新，保存前的查询不能覆盖新状态', async () => {
  let finish!: (saved: boolean) => void
  vi.spyOn(backend, 'credentialSaved').mockImplementation(() => new Promise(resolve => { finish = resolve }))
  const { scope, state, change } = setup()
  await change('https://one.example/v1/responses')
  state.stored('chat', true)
  finish(false)
  await nextTick()
  expect(state.states.chat).toBe('saved')
  state.stored('chat', false)
  expect(state.states.chat).toBe('empty')
  scope.stop()
})

test('关闭设置清空状态，重开同一地址会重新检查已在系统中删除的密钥', async () => {
  const read = vi.spyOn(backend, 'credentialSaved').mockResolvedValueOnce(true).mockResolvedValueOnce(false)
  const { scope, state, change } = setup()
  const endpoint = 'https://one.example/v1/responses'
  await change(endpoint)
  await change(endpoint)
  expect(read).toHaveBeenCalledTimes(1)
  expect(state.states.chat).toBe('saved')
  await change('')
  expect(state.states.chat).toBe('empty')
  await change(endpoint)
  expect(read).toHaveBeenCalledTimes(2)
  expect(state.states.chat).toBe('empty')
  scope.stop()
})
