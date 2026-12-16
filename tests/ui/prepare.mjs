// SPDX-License-Identifier: AGPL-3.0-only
// 把测试用的本地消息接口装在独立临时页里，发布包不包含测试代码。
import { cpSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const dir = process.argv[2]
mkdirSync(dir)
cpSync('app/dist', dir, { recursive: true })
cpSync('tests/ui/search.js', join(dir, 'search.js'))
const index = join(dir, 'index.html')
writeFileSync(index, readFileSync(index, 'utf8')
  .replaceAll('"/assets/', '"./assets/')
  .replace('<title>', '<script src="./search.js"></script><title>'))
for (const name of readdirSync(join(dir, 'assets')).filter(n => n.endsWith('.js'))) {
  const script = join(dir, 'assets', name)
  writeFileSync(script, readFileSync(script, 'utf8').replace(/([`'"])\/assets\//g, '$1./assets/'))
}
// 可选的三页样本只来自 check_pages 临时目录。
if (process.argv[3]) {
  const pages = [0, 1, 2].map(i => ({
    bytes: readFileSync(join(process.argv[3], i + '.webp')).toString('base64'),
    marks: JSON.parse(readFileSync(join(process.argv[3], i + '.json'), 'utf8')),
  }))
  const script = join(dir, 'search.js')
  writeFileSync(script, readFileSync(script, 'utf8') + '\nwindow.samplePages = ' + JSON.stringify(pages))
}
