// SPDX-License-Identifier: AGPL-3.0-only
import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { afterEach, expect, test } from 'vitest'
import AppearancePicker from './AppearancePicker.vue'
import { appearance, colorModes, previewAppearance, readAppearance, savedAppearance, themeColors, themeIcon } from './appearance'
import { catalogs, preference, type Locale } from './messages'
import palette from '../src-tauri/icons/palette.json'

afterEach(() => {
  preference.value = 'system'
  previewAppearance.value = undefined
  savedAppearance.value = readAppearance({})
})

test('旧设置或未知选项分别回退到松石绿和跟随系统', () => {
  const defaults = { themeColor: 'default', colorMode: 'system' }
  expect(readAppearance({})).toEqual(defaults)
  expect(readAppearance(JSON.parse('{"themeColor":"constructor","colorMode":"other"}'))).toEqual(defaults)
  expect(readAppearance({ colorMode: 'dark' })).toEqual({ ...defaults, colorMode: 'dark' })
  expect(readAppearance({ themeColor: 'red' })).toEqual({ ...defaults, themeColor: 'red' })
})

test('预览与已保存的外观相互独立，结束预览后使用最近一次保存的选择', () => {
  savedAppearance.value = { themeColor: 'blue', colorMode: 'dark' }
  previewAppearance.value = { themeColor: 'yellow', colorMode: 'light' }
  expect(appearance.value).toEqual(previewAppearance.value)
  previewAppearance.value = undefined
  expect(appearance.value).toEqual({ themeColor: 'blue', colorMode: 'dark' })
  previewAppearance.value = { themeColor: 'green', colorMode: 'system' }
  savedAppearance.value = readAppearance(previewAppearance.value)
  previewAppearance.value = undefined
  expect(appearance.value).toEqual({ themeColor: 'green', colorMode: 'system' })
})

test('八种图标使用桌面色板，只改变底色，反复切换共用图标', async () => {
  expect(themeColors).toEqual(['default', 'red', 'orange', 'yellow', 'green', 'cyan', 'blue', 'purple'])
  const icons = new Set<string>()
  for (const color of themeColors) {
    const url = themeIcon(color)
    expect(themeIcon(color)).toBe(url)
    const content = await (await fetch(url)).text()
    expect(content).toContain('fill="rgb(' + palette[color].join(',') + ')"')
    expect(content).toContain('stroke="#fffaf0"')
    expect(content).toContain('fill="#ffce79"')
    icons.add(content)
  }
  expect(icons.size).toBe(8)
})

test('四种语言下，八种颜色和三种模式都有独立的名称与单选项', async () => {
  for (const key of Object.keys(catalogs) as Locale[]) {
    preference.value = key
    const { colors, modes } = catalogs[key].settingsText
    const html = await renderToString(createSSRApp(AppearancePicker, {
      themeColor: 'cyan', colorMode: 'dark', disabled: false,
    }))
    expect(new Set(Object.values(colors)).size).toBe(8)
    expect(new Set(Object.values(modes)).size).toBe(3)
    for (const color of themeColors) expect(html).toContain(colors[color])
    for (const mode of colorModes) expect(html).toContain(modes[mode])
    expect(html.match(/name="theme-color"/g)).toHaveLength(8)
    expect(html.match(/name="color-mode"/g)).toHaveLength(3)
    expect(html.match(/<input[^>]+checked/g)).toHaveLength(2)
    expect(html).toMatch(/value="cyan"[^>]*checked/)
    expect(html).toMatch(/value="dark"[^>]*checked/)
  }
})
