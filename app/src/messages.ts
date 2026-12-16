// SPDX-License-Identifier: AGPL-3.0-only
import { app, productName } from '../src-tauri/tauri.conf.json'

export const appName = app.windows[0].title
export const product = productName

export const regexHelp = {
  hint: '正则中的 . 默认不匹配换行。在开头加 (?s) 可以跨行匹配。',
  sameLine: '默认情况下，.* 不跨行，两个词需要按输入顺序出现在同一行。',
  ordered: '按原顺序跨行搜',
  either: '不限顺序跨行搜',
  noMatch: '文件名和正文分别匹配。请检查词序、空格和换行。',
}
