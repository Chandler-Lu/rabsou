// SPDX-License-Identifier: AGPL-3.0-only
import { computed, shallowRef } from 'vue'
import palette from '../src-tauri/icons/palette.json'
import logo from '../src-tauri/icons/icon.svg?raw'

export type ThemeColor = keyof typeof palette
export const themeColors = Object.keys(palette) as ThemeColor[]
export const colorModes = ['system', 'light', 'dark'] as const
export type Appearance = { themeColor: ThemeColor, colorMode: typeof colorModes[number] }

export function readAppearance(value: Partial<Appearance>): Appearance {
  return {
    themeColor: value.themeColor && Object.hasOwn(palette, value.themeColor) ? value.themeColor : 'default',
    colorMode: value.colorMode && colorModes.includes(value.colorMode) ? value.colorMode : 'system',
  }
}

export const savedAppearance = shallowRef(readAppearance({}))
export const previewAppearance = shallowRef<Appearance>()
export const appearance = computed(() => previewAppearance.value ?? savedAppearance.value)

function tint(color: ThemeColor) {
  return `rgb(${palette[color].join(',')})`
}

export function applyAppearance(root: HTMLElement, { themeColor, colorMode }: Appearance) {
  root.dataset.themeColor = themeColor
  root.dataset.colorMode = colorMode
  root.style.setProperty('--tint', tint(themeColor))
}

// 图标只来自内置矢量图和固定色板。主窗口、设置预览共用这八个地址。
const icons = new Map<ThemeColor, string>()
export function themeIcon(color: ThemeColor) {
  let url = icons.get(color)
  if (!url) {
    const svg = logo.replace('#11675c', tint(color))
    url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }))
    icons.set(color, url)
  }
  return url
}
