import type { TimelineCommand } from '@/features/timeline/stores/commands/types'

const AGENT_LABEL_PREFIX = 'agent: '

const DEFAULT_QUIET_MS = 1500

const NOTICE_ID = 'agent-activity'

export type NoticePhase = 'start' | 'end'

export interface NoticeToast {
  show(id: string, message: string, phase: NoticePhase): void
  dismiss(id: string): void
}

export interface CommandHistoryEntry {
  command: TimelineCommand
  timestamp: number
}

export interface CommandHistorySource {
  getState(): {
    undoEntries: CommandHistoryEntry[]
    historyByContext: Record<string, { undoEntries: CommandHistoryEntry[] }>
  }
  subscribe(listener: () => void): () => void
}

export interface AgentActivityNoticeOptions {
  store: CommandHistorySource
  toast: NoticeToast
  message(count: number): string
  quietMs?: number
}

export interface AgentActivityNotice {
  start(): () => void
  userAction(): void
}

function entryKey(entry: CommandHistoryEntry): string {
  return `${entry.timestamp}|${entry.command.type}`
}

function allEntries(state: ReturnType<CommandHistorySource['getState']>): CommandHistoryEntry[] {
  const parked = Object.values(state.historyByContext).flatMap((ctx) => ctx.undoEntries)
  return [...state.undoEntries, ...parked]
}

export function createAgentActivityNotice(
  options: AgentActivityNoticeOptions,
): AgentActivityNotice {
  const { store, toast, message } = options
  const quietMs = options.quietMs ?? DEFAULT_QUIET_MS
  const seen = new Set<string>()
  let editCount = 0
  let showing = false
  let quietTimer: ReturnType<typeof setTimeout> | undefined

  function clearTimer(): void {
    if (quietTimer !== undefined) clearTimeout(quietTimer)
    quietTimer = undefined
  }

  function endRun(): void {
    quietTimer = undefined
    toast.show(NOTICE_ID, message(editCount), 'end')
  }

  function onStoreChange(): void {
    let added = 0
    for (const entry of allEntries(store.getState())) {
      const key = entryKey(entry)
      if (seen.has(key)) continue
      seen.add(key)
      if (entry.command.type.startsWith(AGENT_LABEL_PREFIX)) added += 1
    }
    if (added === 0) return
    editCount += added
    showing = true
    toast.show(NOTICE_ID, message(editCount), 'start')
    clearTimer()
    quietTimer = setTimeout(endRun, quietMs)
  }

  return {
    start() {
      for (const entry of allEntries(store.getState())) seen.add(entryKey(entry))
      const unsubscribe = store.subscribe(onStoreChange)
      return () => {
        unsubscribe()
        clearTimer()
      }
    },
    userAction() {
      clearTimer()
      editCount = 0
      if (!showing) return
      showing = false
      toast.dismiss(NOTICE_ID)
    },
  }
}
