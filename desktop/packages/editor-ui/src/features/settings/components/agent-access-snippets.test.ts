import { describe, expect, it } from 'vitest'
import { agentAccessSnippets } from './agent-access-snippets'

describe('agentAccessSnippets', () => {
  it('escapes POSIX shell metacharacters in double quotes', () => {
    const [claude] = agentAccessSnippets('/Applications/App "Test"/$HOME/`bin`\\mcp')
    expect(claude?.id).toBe('claude-code')
    expect(claude?.text).toBe(
      'claude mcp add video-editor -- "/Applications/App \\"Test\\"/\\$HOME/\\`bin\\`\\\\mcp"',
    )
  })

  it('quotes Windows paths with PowerShell literal single quotes and doubled apostrophes', () => {
    const path = "C:\\Users\\you\\O'Brien\\App Data\\$mcp`tool\\mcp.cmd"
    const [claude, codex, generic] = agentAccessSnippets(path)
    expect(claude?.text).toBe(
      `claude mcp add video-editor -- 'C:\\Users\\you\\O''Brien\\App Data\\$mcp\`tool\\mcp.cmd'`,
    )
    expect(codex?.text).toContain('[mcp_servers.video-editor]')
    expect(codex?.text).toContain(JSON.stringify(path))
    expect(generic?.text).toContain(JSON.stringify(path))
  })

  it('supports explicit shell and serverName overrides', () => {
    const [claude, codex, generic] = agentAccessSnippets('/usr/local/bin/mcp', 'powershell', 'my-studio')
    expect(claude?.text).toBe("claude mcp add my-studio -- '/usr/local/bin/mcp'")
    expect(codex?.text).toBe('[mcp_servers.my-studio]\ncommand = "/usr/local/bin/mcp"')
    expect(generic?.text).toContain('"my-studio"')
  })
})
