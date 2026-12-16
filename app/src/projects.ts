// SPDX-License-Identifier: AGPL-3.0-only
// 路径中可能有逗号、分号和空格，只有换行能分隔两个目录。
export function folderPaths(text: string) {
  return [...new Set(text.split(/\r\n?|\n/).map(line => {
    const value = line.trim()
    return value.startsWith('"') && value.endsWith('"') ? value.slice(1, -1) : value
  }).filter(Boolean))]
}
