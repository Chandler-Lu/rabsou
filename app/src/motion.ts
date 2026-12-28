// SPDX-License-Identifier: AGPL-3.0-only
import { ref } from 'vue'

export const windowShown = ref(false)

export function calm() {
  return typeof matchMedia !== 'function' || matchMedia('(prefers-reduced-motion: reduce)').matches
}

export function duration(name: 'fast' | 'base' | 'slow') {
  return parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--t-' + name))
}

let theme: ViewTransition | undefined
const active = new Set<Animation>()
let stopScroll: (() => void) | undefined

function finish() {
  theme?.skipTransition()
  stopScroll?.()
  for (const animation of active) animation.finish()
  active.clear()
}

export function installMotion() {
  // 高频输入不扫描 DOM。只有正在播放的 CSS 动画才需要收尾。
  let playing = false
  const started = () => { playing = true }
  const interrupt = () => {
    finish()
    if (!playing) return
    playing = false
    for (const effect of document.getAnimations()) {
      if (effect.playState === 'running' && effect.effect?.getTiming().iterations !== Infinity) effect.finish()
    }
  }
  document.addEventListener('animationstart', started)
  document.addEventListener('transitionrun', started)
  let previous: HTMLElement | null = null
  const input = (event: Event) => {
    interrupt()
    previous = event.target instanceof Element
      ? event.target.closest('.segmented')?.querySelector<HTMLElement>('label:has(:checked)') ?? null : null
  }
  window.addEventListener('keydown', input, true)
  window.addEventListener('pointerdown', input, true)
  document.addEventListener('change', event => {
    const label = event.target instanceof Element ? event.target.closest('.segmented label') : null
    if (!label || !previous || previous === label || previous.parentElement !== label.parentElement || calm()) return
    const dx = previous.getBoundingClientRect().left - label.getBoundingClientRect().left
    const slider = document.createElement('i')
    slider.className = 'segment-slider'
    label.append(slider)
    const effect = animate(slider, [{ transform: 'translateX(' + dx + 'px)' }, { transform: 'none' }], 'fast')
    if (effect) void effect.finished.then(() => slider.remove(), () => slider.remove())
    else slider.remove()
    previous = null
  }, true)
  matchMedia('(prefers-reduced-motion: reduce)').addEventListener('change', interrupt)
}

export function animate(element: Element, frames: Keyframe[], speed: 'fast' | 'base' | 'slow' = 'base') {
  if (calm() || !element.animate) return
  const animation = element.animate(frames, {
    duration: duration(speed), easing: getComputedStyle(document.documentElement).getPropertyValue('--ease-out').trim(),
  })
  active.add(animation)
  const remove = () => active.delete(animation)
  void animation.finished.then(remove, remove)
  return animation
}

export function fadeTheme(update: () => void) {
  if (calm() || !document.startViewTransition) return update()
  theme?.skipTransition()
  const transition = document.startViewTransition(update)
  theme = transition
  const done = () => { if (theme === transition) theme = undefined }
  void transition.ready.catch(() => {})
  void transition.finished.then(done, done)
}

// 只记录真实可见的虚拟行，按文件编号关联排序前后的位置。
export function slideRows(viewport?: HTMLElement) {
  if (calm() || !viewport) return () => {}
  function visible(box: HTMLElement) {
    const bounds = box.getBoundingClientRect()
    const rows = new Map<string, { row: HTMLElement, top: number }>()
    for (const row of box.querySelectorAll<HTMLElement>('.result[data-id]')) {
      const rect = row.getBoundingClientRect()
      if (rect.bottom > bounds.top && rect.top < bounds.bottom) rows.set(row.dataset.id!, { row, top: rect.top })
    }
    return rows
  }
  const before = visible(viewport)
  return () => {
    for (const [id, { row, top }] of visible(viewport)) {
      const from = before.get(id)
      if (!from) animate(row, [{ opacity: 0 }, { opacity: 1 }], 'slow')
      else if (from.top !== top) animate(row, [{ transform: 'translateY(' + (from.top - top) + 'px)' }, { transform: 'none' }], 'slow')
    }
  }
}

export function moveToHit(box: HTMLElement, target: HTMLElement, offset: number) {
  const destination = box.scrollTop + offset
  if (calm()) { box.scrollTop = destination; return }
  animate(target, [{ opacity: .4 }, { opacity: 1 }])
  if (Math.abs(offset) >= box.clientHeight * 1.5) { box.scrollTop = destination; return }
  const start = performance.now(), from = box.scrollTop, time = duration('base')
  let frame = 0
  const end = () => {
    cancelAnimationFrame(frame)
    box.removeEventListener('wheel', end)
    stopScroll = undefined
  }
  stopScroll?.()
  stopScroll = end
  box.addEventListener('wheel', end, { passive: true })
  function step(now: number) {
    const ratio = Math.min(1, Math.max(0, now - start) / time)
    box.scrollTop = from + offset * (1 - (1 - ratio) ** 3)
    if (ratio < 1) frame = requestAnimationFrame(step)
    else end()
  }
  frame = requestAnimationFrame(step)
}
