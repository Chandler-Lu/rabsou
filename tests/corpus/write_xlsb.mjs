// SPDX-License-Identifier: AGPL-3.0-only
// 用独立的 SheetJS 写入 BIFF12。模块只作为本机测试工具传入。
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

const [, , modulePath, originals, variants, count] = process.argv
const XLSX = await import(pathToFileURL(modulePath).href)
for (let i = 0; i < Number(count); ++i) {
  const source = readFileSync(join(originals, i + '.xlsx'))
  const book = XLSX.read(source, { type: 'buffer' })
  const binary = XLSX.write(book, { type: 'buffer', bookType: 'xlsb', bookSST: i % 2 === 0 })
  writeFileSync(join(variants, i + '.xlsb'), binary)
}
