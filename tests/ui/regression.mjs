// SPDX-License-Identifier: AGPL-3.0-only
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { verifyGuide } from './guide.mjs'

// 每条用例从独立的合成快照开始。按用例声明取入口，跳过普通辅助函数。
export async function verifyDesktop(page) {
  const source = readFileSync('tests/ui/search.js', 'utf8')
  const cases = Array.from(source.matchAll(/^window\.(check\w+) = async/gm), match => match[1])
  assert.ok(cases.length >= 46)
  const searchFirst = new Set(['checkColumns', 'checkFilters', 'checkHideSimilar', 'checkOrdering',
    'checkPreview', 'checkScroll', 'checkLongPreview', 'checkPdfView'])
  for (const key of cases) {
    await page.reload()
    await page.waitForSelector('.show-settings')
    if (searchFirst.has(key)) {
      await page.fill('.searchbox input', '预算')
      await page.waitForFunction(() => completed && document.querySelector('.reader mark.focus'))
      if (key === 'checkLongPreview') await page.locator('.result[data-index="1"]').click()
      if (key === 'checkHideSimilar') await page.evaluate(() => window.checkFilters())
    }
    await page.evaluate(key => window[key](), key)
    console.log(key, 'ok')
  }
  console.log('桌面界面场景', cases.length)
}

// 无障碍检查结束时页面已经进入首次启动状态。
export async function verifyTour(page) {
  await page.setViewportSize({width: 550, height: 435})
  await verifyGuide(page, assert)
  console.log('四步引导与恢复 ok')
}
