// SPDX-License-Identifier: AGPL-3.0-only
import { reactive, watch } from 'vue'
import { backend, type KeySlot, type Privacy } from './backend'

type State = 'saved' | 'empty' | 'checking' | 'unknown'

// 只检查设置页当前显示的接口。更换地址、关闭或保存后，旧的凭据库回复不能改变新状态。
export function useKeyStatus(active: (slot: KeySlot) => string, policy: () => Privacy['policy']) {
  const states = reactive<Record<KeySlot, State>>({ chat: 'empty', embedding: 'empty', image: 'empty', pdf: 'empty' })
  const versions = { chat: 0, embedding: 0, image: 0, pdf: 0 }
  for (const slot of ['chat', 'embedding', 'image', 'pdf'] as const) {
    watch(() => active(slot), (address, _, cleanup) => {
      const current = ++versions[slot]
      states[slot] = address ? 'checking' : 'empty'
      if (!address) return
      const timer = setTimeout(async () => {
        if (current !== versions[slot]) return
        try {
          const saved = await backend.credentialSaved(slot, policy())
          if (current === versions[slot]) states[slot] = saved ? 'saved' : 'empty'
        } catch {
          if (current === versions[slot]) states[slot] = 'unknown'
        }
      }, 180)
      cleanup(() => clearTimeout(timer))
    })
  }
  function stored(slot: KeySlot, saved: boolean) {
    versions[slot]++
    states[slot] = saved ? 'saved' : 'empty'
  }
  return { states, stored }
}
