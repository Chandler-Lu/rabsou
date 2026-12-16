// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { detectProtocol, protocolEndpoint } from './protocol'

test('基础地址保留版本和代理路径，切换协议不会叠加接口后缀', () => {
  const base = 'https://example.test/proxy/v1'
  const chat = base + '/chat/completions'
  const responses = base + '/responses'
  expect(protocolEndpoint(' ' + base + '// ', 'chat')).toBe(chat)
  expect(protocolEndpoint(base + '/', 'responses')).toBe(responses)
  expect(protocolEndpoint(responses + '/', 'responses')).toBe(responses)
  expect(protocolEndpoint(responses, 'chat')).toBe(chat)
  expect(protocolEndpoint(chat, 'responses')).toBe(responses)
  expect(detectProtocol(responses + '/')).toBe('responses')
  expect(detectProtocol(chat)).toBe('chat')
  expect(detectProtocol('https://responses')).toBeUndefined()
  expect(detectProtocol(base + '/responses/proxy')).toBeUndefined()
})

test('空地址不启用接口，不改写向量接口、查询或片段', () => {
  for (const address of ['', 'https://', 'https://example.test/embeddings', 'https://example.test/?a=/responses', 'https://example.test/#/responses']) {
    expect(protocolEndpoint(address, 'responses')).toBe(address)
  }
})
