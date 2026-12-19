// SPDX-License-Identifier: AGPL-3.0-only
import type { McpSettings, Project } from './backend'

export function mcpPatch(saved: McpSettings | undefined, projectId: number | null) {
  return saved && saved.projectId !== projectId ? { mcp: { projectId } } : {}
}

export function mcpConfig(command: string, name: Project['name'], json: boolean, windows: boolean) {
  const args = ['--project', name]
  if (json) return JSON.stringify({ mcpServers: { rabsou: { command, args } } }, null, 2)
  // 保留程序路径和项目名中的空格、引号、变量符号。PowerShell 同时识别弯引号。
  const quote = (value: string) => windows
    ? "'" + value.replace(/['‘’‚‛]/g, "'$&") + "'"
    : "'" + value.replaceAll("'", "'\\''") + "'"
  return `codex mcp add rabsou -- ${quote(command)} --project ${quote(name)}`
}
