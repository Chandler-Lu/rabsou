// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { mcpConfig, mcpPatch } from './mcp'

test('按集合提交多项目授权，顺序变化和读取失败时保留已有权限', () => {
  const off = { command: 'rabsou-mcp', projectIds: [] }
  const on = { ...off, projectIds: [1, 3] }
  expect(mcpPatch(undefined, [])).toEqual({})
  expect(mcpPatch(off, [])).toEqual({})
  expect(mcpPatch(off, [1, 3, 1])).toEqual({ mcp: { projectIds: [1, 3] } })
  expect(mcpPatch(on, [3, 1])).toEqual({})
  expect(mcpPatch(on, [3])).toEqual({ mcp: { projectIds: [3] } })
  expect(mcpPatch(on, [])).toEqual({ mcp: { projectIds: [] } })
})

test('接入配置使用全部获准项目，程序路径保留空格、引号和变量符号', () => {
  const command = "Rab Sou/O'Brien $A/rabsou-mcp"
  expect(mcpConfig(command, false, false)).toBe("codex mcp add rabsou -- 'Rab Sou/O'\\''Brien $A/rabsou-mcp'")
  expect(mcpConfig(command, false, true)).toBe("codex mcp add rabsou -- 'Rab Sou/O''Brien $A/rabsou-mcp'")
  const path = 'C:\\Rab Sou\\rabsou-mcp.exe'
  expect(JSON.parse(mcpConfig(path, true, true))).toEqual({
    mcpServers: { rabsou: { command: path, args: [] } },
  })
})
