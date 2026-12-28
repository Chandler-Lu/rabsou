// SPDX-License-Identifier: AGPL-3.0-only
import { onMounted, onUnmounted } from 'vue'

const regions = ['header', '.facets', '.result-list', '.preview', 'footer']

export function useRegions(focusResult: () => void) {
  const last = new Map<string, HTMLElement>()
  function remember(event: FocusEvent) {
    const target = event.target
    if (!(target instanceof HTMLElement) || target.closest('dialog')) return
    const region = regions.find(selector => target.closest(selector))
    if (region) last.set(region, target)
  }
  onMounted(() => document.addEventListener('focusin', remember))
  onUnmounted(() => document.removeEventListener('focusin', remember))
  return (reverse: boolean) => {
    const current = regions.findIndex(selector => document.activeElement?.closest(selector))
    for (let n = 1; n <= regions.length; n++) {
      const i = (Math.max(current, reverse ? 0 : -1) + (reverse ? -n : n) + regions.length) % regions.length
      const selector = regions[i]
      const region = document.querySelector<HTMLElement>(selector)
      if (!region?.getClientRects().length || region.closest('[inert]')) continue
      const prior = last.get(selector)
      if (prior && region.contains(prior) && prior.tabIndex >= 0 && prior.getClientRects().length && !prior.matches(':disabled')) {
        prior.focus()
        return
      }
      if (selector === '.result-list') return focusResult()
      const first = [...region.querySelectorAll<HTMLElement>('input, button, summary, [tabindex="0"]')]
        .find(el => el.getClientRects().length && !el.matches(':disabled') && !el.closest('dialog'))
      if (first) { first.focus(); return }
    }
  }
}
