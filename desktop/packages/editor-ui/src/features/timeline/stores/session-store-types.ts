import type { StoreApi } from 'zustand'
import type {
  EditorCommand,
  JournalStatus,
  SessionBridge,
  SessionDelta,
  SessionRecoveredEvent,
} from '@editor/host-bridge'
import type { ProjectMarker, TimelineItem, TimelineTrack } from '@/types/timeline'
import type { InOutAutoMark } from './markers-store'
import type { TimelineCommand } from './commands/types'
import type { CanonicalProjectDoc, UiDisplayMeta } from './session-projection'
import type { PlayheadShorteningBaseline } from './playhead-clamp'

const POST_COMMIT_ERROR_FLAG = Symbol('postCommitSessionError')

export function markPostCommitError(error: unknown): unknown {
  if (error !== null && (typeof error === 'object' || typeof error === 'function')) {
    ;(error as Record<PropertyKey, unknown>)[POST_COMMIT_ERROR_FLAG] = true
  }
  return error
}

/** True when `dispatchCommand` already committed in Rust and failed only while reading/projecting. */
export function isPostCommitSessionError(error: unknown): boolean {
  return (
    error !== null &&
    (typeof error === 'object' || typeof error === 'function') &&
    (error as Record<PropertyKey, unknown>)[POST_COMMIT_ERROR_FLAG] === true
  )
}

export class TimelineTransactionActiveError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'TimelineTransactionActiveError'
  }
}

export class TimelineSessionUnsettledError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'TimelineSessionUnsettledError'
  }
}

export const ROOT_HISTORY_CONTEXT = '__root__'

export function historyContextKey(compositionId: string | null): string {
  return compositionId ?? ROOT_HISTORY_CONTEXT
}

export interface UiMarkerInOutSnapshot {
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
  autoMark: InOutAutoMark
}

export interface SessionHistoryEntry {
  command: TimelineCommand
  timestamp: number
  editSeq?: number
  uiOnly?: {
    before: UiMarkerInOutSnapshot
    after: UiMarkerInOutSnapshot
    undo?: () => void
    redo?: () => void
  }
  uiCompanion?: {
    before: UiMarkerInOutSnapshot
    after: UiMarkerInOutSnapshot
    undo?: () => void
    redo?: () => void
  }
}

/**
 * Display metadata for ids a session command is about to create (new items, split halves, new
 * tracks). The session JSON carries no labels, blob URLs, thumbnails, link groups or track kinds,
 * so `dispatchCommand` merges this into `displayMeta` before it projects the command's result.
 */
export interface DisplayMetaSeed {
  tracksById?: Record<string, Partial<TimelineTrack>>
  itemsById?: Record<string, Partial<TimelineItem>>
}

interface PendingJournalRecovery {
  projectId: string
  journalPath: string
  status: JournalStatus
  media?: Record<string, string>
}

export interface DivergentJournalRecovery {
  projectId: string
  backupPath: string
  baseRevision: number
  diskRevision: number
  entryCount: number
  dismissed: boolean
  media?: Record<string, string>
}

interface ContextHistoryLabels {
  undoEntries: SessionHistoryEntry[]
  redoEntries: SessionHistoryEntry[]
}

interface SessionStoreState {
  revision: number
  canUndo: boolean
  canRedo: boolean
  undoDepth: number
  redoDepth: number
  lastCommandType: string | null
  undoLabel: string | null
  redoLabel: string | null
  activeContextKey: string
  historyByContext: Record<string, ContextHistoryLabels>
  undoEntries: SessionHistoryEntry[]
  redoEntries: SessionHistoryEntry[]
  pendingRecovery: PendingJournalRecovery | null
  divergentJournal: DivergentJournalRecovery | null
  activeJournalPath: string | null
  hasPendingBridgeTasks: boolean
  sessionOpen: boolean
  /**
   * The engine's own reason for refusing to open the project, or null. While it is set there is
   * no session, and the latest edit the stores commit tries the open again with its timeline.
   */
  sessionRefusal: string | null
  transactionDepth: number
  lastCommittedDoc: CanonicalProjectDoc | null
  displayMeta: UiDisplayMeta | null
}

export type SessionTransactionKind = 'sync' | 'interactive'

export interface SessionTransactionHandle {
  readonly id: number
  readonly owner: string
  readonly kind: SessionTransactionKind
  readonly isActive: () => boolean
  readonly commit: (command: TimelineCommand) => { committed: boolean; commands: TimelineCommand[] }
  readonly rollback: () => void
  readonly cancel: () => void
}

export interface SubmitTypedCommandOptions<T> {
  crossScope?: boolean
  seed?: DisplayMetaSeed
  media?: Record<string, string>
  optimisticApply?: () => T
  afterCommitUi?: () => void
  onRefusal?: (error: unknown) => void
}

export interface SessionStoreActions {
  markSessionOpened: (doc: CanonicalProjectDoc, revision: number) => void
  onSessionDelta: (delta: SessionDelta) => void
  onSessionRecovered: (event: SessionRecoveredEvent) => void
  /**
   * Records a UI-only metadata edit (markers, in/out points, or UI display labels) without
   * mutating the Rust session.
   */
  recordUiHistory: <T>(
    command: TimelineCommand,
    action: () => T,
    undoRedo?: { undo: () => void; redo: () => void },
  ) => T
  /**
   * Dispatches one or more typed Rust `EditorCommand`s (or accumulates them into the open
   * transaction so it commits as a single `Command::Batch`), running an optional synchronous
   * optimistic UI projection and rolling back on engine refusal.
   */
  submitTypedCommand: <T = void>(
    command: EditorCommand | readonly EditorCommand[],
    meta: TimelineCommand,
    options?: SubmitTypedCommandOptions<T>,
  ) => T
  /**
   * Applies one session command as one undo step and re-projects the session JSON. A command the
   * session rejects removes its history entry again and rejects the returned promise.
   */
  dispatchCommand: (
    command: EditorCommand,
    meta?: TimelineCommand,
    media?: Record<string, string>,
    baseRevision?: number,
    seed?: DisplayMetaSeed,
    afterCommitUi?: () => void,
    uiCompanionBefore?: UiMarkerInOutSnapshot,
    uiCompanionUndoRedo?: { undo: () => void; redo: () => void },
    hasOptimisticMutation?: boolean,
  ) => Promise<SessionDelta | null>
  openTransaction: (
    owner: string,
    options?: { kind?: SessionTransactionKind },
  ) => SessionTransactionHandle
  runInTransaction: <T>(owner: string, command: TimelineCommand, fn: () => T) => T
  abortInteractiveTransactions: (reason: string) => number
  undo: () => Promise<void>
  redo: () => Promise<void>
  saveSession: (
    destination: string,
    uiMetadataJson?: string,
    expectedBaseRevision?: number,
  ) => Promise<number | null>
  setItemExtensionOverlay: (
    compositionId: string | null | undefined,
    itemId: string,
    key: string,
    valueJson: string | null,
  ) => Promise<void>
  setJournalPath: (journalPath: string | null) => void
  openSessionForProject: (
    projectId: string,
    doc: CanonicalProjectDoc,
    journalPath: string,
    media?: Record<string, string>,
    options?: { skipJournalRecovery?: boolean },
  ) => Promise<JournalStatus | null>
  checkJournalForProject: (
    projectId: string,
    journalPath: string,
    media?: Record<string, string>,
  ) => Promise<JournalStatus | null>
  recoverPendingJournal: () => Promise<number | null>
  discardPendingJournal: () => Promise<void>
  extractDivergentJournalSnapshot: (
    expectedProjectId?: string,
  ) => Promise<{ projectJson: string; backupPath: string } | null>
  discardDivergentJournal: (target?: { projectId: string; backupPath: string }) => Promise<void>
  dismissDivergentJournal: () => void
  resetSession: () => void
  /** The person gave up their edits: the next reset also drops the journal that would offer them back. */
  discardJournalOnReset: () => void
  setActiveContext: (compositionId: string | null) => void
  removeContext: (compositionId: string) => void
  clearHistory: () => void
  flush: () => Promise<void>
  getLastCommandType: () => string | null
  getUndoLabel: () => string | null
  getRedoLabel: () => string | null
  getHistoryEntries: () => SessionHistoryEntry[]
}

export const MAX_UNDO_HISTORY = 500

export type SessionStore = SessionStoreState & SessionStoreActions

export interface InsertProjectionGuard {
  readonly queuedProjectedRev: number | null
  readonly queuedAuthSeq: number
  readonly hadUnprojectedAuthoritativeAtEnqueue: boolean
}

export interface ActiveSessionTransaction {
  readonly id: number
  readonly owner: string
  readonly kind: SessionTransactionKind
}

export interface SessionRuntime {
  dispatchChain: Promise<void>
  mutationEpoch: number
  nextTransactionId: number
  activeTransactions: Map<number, ActiveSessionTransaction>
  transactionStartDoc: CanonicalProjectDoc | null
  transactionStartMeta: UiDisplayMeta | null
  transactionStartUi: UiMarkerInOutSnapshot | null
  transactionStartPlayhead: PlayheadShorteningBaseline | null
  transactionRecordedCommands: TimelineCommand[]
  transactionTypedCommands: EditorCommand[]
  transactionTypedCrossScope: boolean
  transactionTypedSeed: DisplayMetaSeed
  transactionTypedMedia: Record<string, string>
  transactionTypedAfterUi: Array<() => void>
  transactionUiUndoRedo: Array<{ undo: () => void; redo: () => void }>
  nextEditSeq: number
  subscribedRecoveryBridge: SessionBridge | null
  unsubRecoveryBridge: (() => void) | null
  pendingBridgeTasks: number
  pendingAuthoritativeCommands: number
  authoritativeAppliedSeq: number
  projectedAuthoritativeSeq: number
  projectionStale: boolean
  refusedOpen: { journalPath: string; media?: Record<string, string> } | null
  editsWithoutSession: number
  discardJournalOnReset: boolean
  refusalEpoch: number
  rollbackPending: boolean
  recoveryEpoch: number
  sessionGeneration: number
  lastAcceptedDoc: CanonicalProjectDoc | null
  lastAcceptedRevision: number | null
  lastProjectedRevision: number | null
  refusedUndoEntries: WeakSet<SessionHistoryEntry>
}

export function createSessionRuntime(): SessionRuntime {
  return {
    dispatchChain: Promise.resolve(),
    mutationEpoch: 0,
    nextTransactionId: 1,
    activeTransactions: new Map<number, ActiveSessionTransaction>(),
    transactionStartDoc: null,
    transactionStartMeta: null,
    transactionStartUi: null,
    transactionStartPlayhead: null,
    transactionRecordedCommands: [],
    transactionTypedCommands: [],
    transactionTypedCrossScope: false,
    transactionTypedSeed: {},
    transactionTypedMedia: {},
    transactionTypedAfterUi: [],
    transactionUiUndoRedo: [],
    nextEditSeq: 0,
    subscribedRecoveryBridge: null,
    unsubRecoveryBridge: null,
    pendingBridgeTasks: 0,
    pendingAuthoritativeCommands: 0,
    authoritativeAppliedSeq: 0,
    projectedAuthoritativeSeq: 0,
    projectionStale: false,
    refusedOpen: null,
    editsWithoutSession: 0,
    discardJournalOnReset: false,
    refusalEpoch: 0,
    rollbackPending: false,
    recoveryEpoch: 0,
    sessionGeneration: 0,
    lastAcceptedDoc: null,
    lastAcceptedRevision: null,
    lastProjectedRevision: null,
    refusedUndoEntries: new WeakSet<SessionHistoryEntry>(),
  }
}

export function resetRuntimeTransactionBuffers(runtime: SessionRuntime): void {
  runtime.transactionStartDoc = null
  runtime.transactionStartMeta = null
  runtime.transactionStartUi = null
  runtime.transactionStartPlayhead = null
  runtime.transactionRecordedCommands = []
  runtime.transactionTypedCommands = []
  runtime.transactionTypedCrossScope = false
  runtime.transactionTypedSeed = {}
  runtime.transactionTypedMedia = {}
  runtime.transactionTypedAfterUi = []
  runtime.transactionUiUndoRedo = []
}

export interface SessionActionContext {
  readonly runtime: SessionRuntime
  readonly set: StoreApi<SessionStore>['setState']
  readonly get: StoreApi<SessionStore>['getState']
  readonly enqueueBridgeTask: <T>(task: () => Promise<T>) => Promise<T>
  readonly ensureRecoveryListener: (bridge: SessionBridge | undefined) => void
}

export function sameJsonValue(a: unknown, b: unknown): boolean {
  if (a === b) return true
  if (typeof a === 'number' && typeof b === 'number' && Number.isNaN(a) && Number.isNaN(b)) return true
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') return false
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false
    for (let i = 0; i < a.length; i += 1) if (!sameJsonValue(a[i], b[i])) return false
    return true
  }
  if (Array.isArray(b)) return false
  const recA = a as Record<string, unknown>
  const recB = b as Record<string, unknown>
  const keysA = Object.keys(recA)
  let definedA = 0
  for (let i = 0; i < keysA.length; i += 1) {
    const k = keysA[i]!
    const va = recA[k]
    if (va === undefined) continue
    definedA += 1
    if (!Object.prototype.hasOwnProperty.call(recB, k) || !sameJsonValue(va, recB[k])) return false
  }
  let definedB = 0
  for (const k of Object.keys(recB)) if (recB[k] !== undefined) definedB += 1
  return definedA === definedB
}

export function sameRefArray<T>(a: readonly T[], b: readonly T[]): boolean {
  if (a === b) return true
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i += 1) if (a[i] !== b[i]) return false
  return true
}

function splitJournalPath(journalPath: string): {
  readonly dir: string
  readonly stem: string
  readonly ext: string
} {
  const lastSlash = Math.max(journalPath.lastIndexOf('/'), journalPath.lastIndexOf('\\'))
  const dir = lastSlash >= 0 ? journalPath.slice(0, lastSlash + 1) : ''
  const fileName = lastSlash >= 0 ? journalPath.slice(lastSlash + 1) : journalPath
  const lastDot = fileName.lastIndexOf('.')
  return lastDot > 0
    ? { dir, stem: fileName.slice(0, lastDot), ext: fileName.slice(lastDot) }
    : { dir, stem: fileName, ext: '' }
}

export function deriveConflictJournalPath(journalPath: string, baseRevision: number): string {
  const { dir, stem, ext } = splitJournalPath(journalPath)
  return `${dir}${stem}.conflict-r${baseRevision}${ext}`
}

export function isConflictJournalFileName(fileName: string, journalPath: string): boolean {
  const { stem, ext } = splitJournalPath(journalPath)
  const prefix = `${stem}.conflict-r`
  if (
    fileName.length <= prefix.length + ext.length ||
    !fileName.startsWith(prefix) ||
    (ext.length > 0 && !fileName.endsWith(ext))
  ) {
    return false
  }
  const mid = ext.length > 0 ? fileName.slice(prefix.length, -ext.length) : fileName.slice(prefix.length)
  return /^[0-9]+(?:-[0-9]+)?$/.test(mid)
}

export function joinJournalSiblingPath(journalPath: string, fileName: string): string {
  return `${splitJournalPath(journalPath).dir}${fileName}`
}

export function rescaleFrameForFpsChange(
  frame: number,
  prevFps: number,
  nextFps: number,
  maxFrame?: number,
): number {
  if (!Number.isFinite(frame) || prevFps <= 0 || nextFps <= 0) {
    return Math.max(0, Math.round(frame || 0))
  }
  const scaled = Math.max(0, Math.round((frame * nextFps) / prevFps))
  return maxFrame !== undefined && Number.isFinite(maxFrame) && maxFrame >= 0
    ? Math.min(scaled, Math.round(maxFrame))
    : scaled
}

export function packTypedCommand(
  list: readonly EditorCommand[],
  activeComp: string | undefined,
  explicitCrossScope: boolean,
): EditorCommand {
  const hasForeignScope = list.some((cmd) => {
    const cmdComp = (cmd as { composition_id?: string | null }).composition_id ?? undefined
    return cmdComp !== activeComp
  })
  if (list.length === 1 && !hasForeignScope) return list[0]!
  return {
    op: 'batch',
    composition_id: activeComp,
    ...(explicitCrossScope || hasForeignScope ? { cross_scope: true } : {}),
    commands: [...list],
  }
}

export function composeUiUndoRedo(
  pairs: readonly { undo: () => void; redo: () => void }[],
): { undo: () => void; redo: () => void } | undefined {
  if (pairs.length === 0) return undefined
  const copy = [...pairs]
  return {
    undo: () => {
      for (let i = copy.length - 1; i >= 0; i -= 1) copy[i]!.undo()
    },
    redo: () => {
      for (const pair of copy) pair.redo()
    },
  }
}
