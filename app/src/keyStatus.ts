// SPDX-License-Identifier: AGPL-3.0-only
import { reactive, watch } from 'vue'
import { backend, type KeySlot, type Privacy } from './backend'

type State = 'saved' | 'empty' | 'checking' | 'unknown'

// 同一窗口内仅在接口变化时重查状态。更换地址、关闭或保存后丢弃迟到的回复。
export function useKeyStatus(addressOf: (slot: KeySlot) => string, policy: () => Privacy['policy']) {
  const states = reactive<Record<KeySlot, State>>({ chat: 'empty', embedding: 'empty', image: 'empty', embedded: 'empty', pdf: 'empty' })
  const versions = { chat: 0, embedding: 0, image: 0, embedded: 0, pdf: 0 }
  for (const slot of ['chat', 'embedding', 'image', 'embedded', 'pdf'] as const) {
    watch(() => addressOf(slot), (address, _, cleanup) => {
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
