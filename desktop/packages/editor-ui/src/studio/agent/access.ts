import type { AgentLogLine } from './protocol'

export type { AgentLogLine }

type AgentAccessStatus = 'off' | 'on' | 'conflict' | 'error'

export interface AgentAccessInfo {
  enabled: boolean
  status: AgentAccessStatus
  socketPath: string
  launcherPath: string
  error?: string
}

interface AgentAccessBridge {
  readonly version: 1
  status(): Promise<AgentAccessInfo>
  enable(): Promise<AgentAccessInfo>
  disable(): Promise<AgentAccessInfo>
  log(): Promise<AgentLogLine[]>
}

declare global {
  interface Window {
    dronecleanAgentAccess?: AgentAccessBridge
  }
}

export function getAgentAccess(): AgentAccessBridge | undefined {
  if (typeof window === 'undefined') return undefined
  const bridge = window.dronecleanAgentAccess
  return bridge?.version === 1 ? bridge : undefined
}

export function hasAgentAccess(): boolean {
  return getAgentAccess() !== undefined
}
