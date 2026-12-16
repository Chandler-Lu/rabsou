// SPDX-License-Identifier: AGPL-3.0-only
const routes = { chat: '/chat/completions', responses: '/responses' } as const
export type Protocol = keyof typeof routes

function pathOf(address: string) {
  try { return new URL(address).pathname.replace(/\/+$/, '') }
  catch { return undefined }
}

export function detectProtocol(address: string): Protocol | undefined {
  const path = pathOf(address)
  if (path?.endsWith(routes.responses)) return 'responses'
  if (path?.endsWith(routes.chat)) return 'chat'
}

// 只改接口后缀，保留服务商前缀和版本。无效地址交给主进程拒绝。
export function protocolEndpoint(address: string, protocol: Protocol) {
  const value = address.trim()
  const path = pathOf(value)
  if (path === undefined || /[?#]/.test(value) || path.endsWith('/embeddings')) return value
  const current = detectProtocol(value)
  const base = value.replace(/\/+$/, '')
  return (current ? base.slice(0, -routes[current].length) : base) + routes[protocol]
}
