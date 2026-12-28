// SPDX-License-Identifier: AGPL-3.0-only
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { verifyDesktop, verifyTour } from './regression.mjs'
import { verifyAccessibility, verifyDismiss } from './accessibility.mjs'

const require = createRequire(new URL('../../app/package.json', import.meta.url))
const { chromium } = require('playwright-core')
process.chdir(fileURLToPath(new URL('../../', import.meta.url)))
const dir = mkdtempSync(join(tmpdir(), 'rabsou-axe-'))
let browser
try {
  const fixture = join(dir, 'fixture')
  const pages = process.argv.slice(2)
  if (pages.length > 1) throw Error('只需提供一份合成页图目录')
  execFileSync(process.execPath, ['tests/ui/prepare.mjs', fixture, ...pages])
  const executablePath = process.env.CHROME_PATH
  browser = await chromium.launch({
    ...(executablePath ? { executablePath } : { channel: 'chrome' }),
    args: ['--allow-file-access-from-files', '--disable-background-networking'],
  })
  const page = await browser.newPage({ viewport: { width: 960, height: 640 }, locale: 'zh-CN', colorScheme: 'light' })
  const errors = []
  page.on('pageerror', error => errors.push(error.name))
  await page.route(/^https?:/, route => route.abort())
  await page.goto(pathToFileURL(join(fixture, 'index.html')).href)
  await page.waitForSelector('.show-settings')
  if (pages.length) {
    await verifyDesktop(page)
    await page.reload()
    await page.waitForSelector('.show-settings')
  }
  await verifyAccessibility(page)
  await verifyTour(page)
  await verifyDismiss(page)
  if (errors.length) throw new Error(errors.join(', '))
} finally {
  await browser?.close()
  rmSync(dir, { recursive: true, force: true })
}
