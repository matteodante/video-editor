export type AgentSnippetShell = 'posix' | 'powershell'

export interface AgentAccessSnippet {
  readonly id: 'claude-code' | 'codex' | 'generic'
  readonly titleKey: string
  readonly descriptionKey: string
  readonly text: string
}

function isWindowsPath(path: string): boolean {
  if (path.startsWith('/')) return false
  return /^[A-Za-z]:[\\/]/.test(path) || path.startsWith('\\\\') || path.includes('\\')
}

function shellWord(path: string, shell: AgentSnippetShell = isWindowsPath(path) ? 'powershell' : 'posix'): string {
  if (shell === 'powershell') {
    return `'${path.replace(/'/g, "''")}'`
  }
  return `"${path.replace(/(["$`\\])/g, '\\$1')}"`
}

export function agentAccessSnippets(
  launcherPath: string,
  shell?: AgentSnippetShell,
  serverName = 'video-editor',
): AgentAccessSnippet[] {
  const quoted = JSON.stringify(launcherPath)
  return [
    {
      id: 'claude-code',
      titleKey: 'settings.agentAccess.snippets.claudeCodeTitle',
      descriptionKey: 'settings.agentAccess.snippets.claudeCode',
      text: `claude mcp add ${serverName} -- ${shellWord(launcherPath, shell)}`,
    },
    {
      id: 'codex',
      titleKey: 'settings.agentAccess.snippets.codexTitle',
      descriptionKey: 'settings.agentAccess.snippets.codex',
      text: `[mcp_servers.${serverName}]\ncommand = ${quoted}`,
    },
    {
      id: 'generic',
      titleKey: 'settings.agentAccess.snippets.genericTitle',
      descriptionKey: 'settings.agentAccess.snippets.generic',
      text: `{\n  "mcpServers": {\n    ${JSON.stringify(serverName)}: {\n      "command": ${quoted}\n    }\n  }\n}`,
    },
  ]
}
