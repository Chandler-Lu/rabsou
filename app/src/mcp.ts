// SPDX-License-Identifier: AGPL-3.0-only
import type { McpSettings } from './backend'

export function mcpPatch(saved: McpSettings | undefined, projectIds: number[]) {
  if (!saved) return {}
  const ids = new Set(projectIds)
  if (saved.projectIds.length === ids.size && saved.projectIds.every(id => ids.has(id))) return {}
  return { mcp: { projectIds: [...ids] } }
}

export function mcpConfig(command: string, json: boolean, windows: boolean) {
  if (json) return JSON.stringify({ mcpServers: { rabsou: { command, args: [] } } }, null, 2)
  // 保留程序路径中的空格、引号、变量符号。PowerShell 同时识别弯引号。
  const quote = (value: string) => windows
    ? "'" + value.replace(/['‘’‚‛]/g, "'$&") + "'"
    : "'" + value.replaceAll("'", "'\\''") + "'"
  return `codex mcp add rabsou -- ${quote(command)}`
}
