// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { mcpConfig, mcpPatch } from './mcp'

test('只提交用户更改的授权，读取失败时保留已有权限', () => {
  const off = { command: 'rabsou-mcp', projectId: null }
  const on = { ...off, projectId: 3 }
  expect(mcpPatch(undefined, null)).toEqual({})
  expect(mcpPatch(off, null)).toEqual({})
  expect(mcpPatch(off, 3)).toEqual({ mcp: { projectId: 3 } })
  expect(mcpPatch(on, 3)).toEqual({})
  expect(mcpPatch(on, 4)).toEqual({ mcp: { projectId: 4 } })
  expect(mcpPatch(on, null)).toEqual({ mcp: { projectId: null } })
})

test('配置中的项目名和程序路径是独立参数，保留空格、引号和变量符号', () => {
  const command = 'Rab Sou/rabsou-mcp'
  const project = "O'Brien $A"
  expect(mcpConfig(command, project, false, false))
    .toBe("codex mcp add rabsou -- 'Rab Sou/rabsou-mcp' --project 'O'\\''Brien $A'")
  expect(mcpConfig(command, project, false, true))
    .toBe("codex mcp add rabsou -- 'Rab Sou/rabsou-mcp' --project 'O''Brien $A'")
  const path = 'C:\\Rab Sou\\rabsou-mcp.exe'
  expect(JSON.parse(mcpConfig(path, project, true, true))).toEqual({
    mcpServers: { rabsou: { command: path, args: ['--project', project] } },
  })
})
