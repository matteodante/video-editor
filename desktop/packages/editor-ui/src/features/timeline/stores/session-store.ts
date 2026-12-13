import { create } from 'zustand'
import {
  classifySessionError,
  isRevisionConflictError,
  isTransportSessionError,
  ProjectionError,
  type EditorCommand,
  type JournalStatus,
  type SessionBridge,
  type SessionDelta,
  type SessionRecoveredEvent,
} from '@editor/host-bridge'
import type { ProjectMarker, TimelineItem, TimelineTrack } from '@/types/timeline'
import { registerSessionContextSync } from './composition-navigation-store'
import { useMarkersStore, type InOutAutoMark } from './markers-store'
import type { TimelineCommand } from './commands/types'
import { formatTimelineCommandLabel } from './commands/labels'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { emitUiSound } from '@/shared/ui/ui-sound'
import {
  buildCanonicalProjectSnapshot,
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
  type UiDisplayMeta,
} from './session-projection'
import { notifyRefusedChange, sessionRefusalReason } from './session-refusal'
import { invalidateSessionEvaluations } from '../deps/keyframes'
import { i18n } from '@/i18n'
import { seedSplitCuts } from './display-meta-seed'
import { useItemsStore } from './items-store'

const POST_COMMIT_ERROR_FLAG = Symbol('postCommitSessionError')

function markPostCommitError(error: unknown): unknown {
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

function historyContextKey(compositionId: string | null): string {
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

export interface PendingJournalRecovery {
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

export interface SubmitTypedCommandOptions<T> {
  crossScope?: boolean
  seed?: DisplayMetaSeed
  media?: Record<string, string>
  optimisticApply?: () => T
  afterCommitUi?: () => void
  onRefusal?: (error: unknown) => void
}

interface SessionStoreActions {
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
  beginTransaction: () => void
  commitTransaction: (command: TimelineCommand) => { committed: boolean; commands: TimelineCommand[] }
  rollbackTransaction: () => void
  cancelTransaction: () => void
  undo: () => Promise<void>
  redo: () => Promise<void>
  saveSession: (
    destination: string,
    uiMetadataJson?: string,
    expectedBaseRevision?: number,
  ) => Promise<number | null>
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
  setActiveContext: (compositionId: string | null) => void
  removeContext: (compositionId: string) => void
  clearHistory: () => void
  flush: () => Promise<void>
  getLastCommandType: () => string | null
  getUndoLabel: () => string | null
  getRedoLabel: () => string | null
  getHistoryEntries: () => SessionHistoryEntry[]
}

const MAX_UNDO_HISTORY = 500
let dispatchChain: Promise<void> = Promise.resolve()
let mutationEpoch = 0
let transactionStartDoc: CanonicalProjectDoc | null = null
let transactionStartMeta: UiDisplayMeta | null = null
let transactionStartUi: UiMarkerInOutSnapshot | null = null
let transactionRecordedCommands: TimelineCommand[] = []
let transactionTypedCommands: EditorCommand[] = []
let transactionTypedCrossScope = false
let transactionTypedSeed: DisplayMetaSeed = {}
let transactionTypedMedia: Record<string, string> = {}
let transactionTypedAfterUi: Array<() => void> = []
let transactionUiUndoRedo: Array<{ undo: () => void; redo: () => void }> = []

function resetTransactionBuffers(): void {
  transactionStartDoc = null
  transactionStartMeta = null
  transactionStartUi = null
  transactionRecordedCommands = []
  transactionTypedCommands = []
  transactionTypedCrossScope = false
  transactionTypedSeed = {}
  transactionTypedMedia = {}
  transactionTypedAfterUi = []
  transactionUiUndoRedo = []
}

function packTypedCommand(
  list: readonly EditorCommand[],
  activeComp: string | undefined,
  explicitCrossScope: boolean,
): EditorCommand {
  const hasForeignScope = list.some((cmd) => {
    const cmdComp = (cmd as { composition_id?: string | null }).composition_id ?? undefined
    return cmdComp !== activeComp
  })
  if (list.length === 1 && !hasForeignScope) {
    return list[0]!
  }
  return {
    op: 'batch',
    composition_id: activeComp,
    ...(explicitCrossScope || hasForeignScope ? { cross_scope: true } : {}),
    commands: [...list],
  }
}

function composeUiUndoRedo(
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
let subscribedRecoveryBridge: SessionBridge | null = null
let unsubRecoveryBridge: (() => void) | null = null
/** Bridge tasks queued or running; the task that brings it back to 0 drains the queue. */
let pendingBridgeTasks = 0
/** Non-optimistic (Rust-authoritative) commands queued or running whose projection has not yet landed. */
let pendingAuthoritativeCommands = 0
/** Monotonic count of non-optimistic commands (`!hasOptimisticMutation`, `undo`, `redo`) applied in Rust. */
let authoritativeAppliedSeq = 0
/** Latest `authoritativeAppliedSeq` whose engine state has been projected into UI stores. */
let projectedAuthoritativeSeq = 0
/**
 * True while the stores may lag the session: a command was applied but skipped its projection
 * because a newer mutation had started. The task that drains the bridge queue re-projects.
 */
let projectionStale = false
/** Where, and with which media, the project the engine refused opens again; null otherwise. */
let refusedOpen: { journalPath: string; media?: Record<string, string> } | null = null
/** Edits committed without a session; only the latest of them tries the refused open again. */
let editsWithoutSession = 0
/** Increments each time an open session refuses a command, so dependent edits queued behind it drop cleanly. */
let refusalEpoch = 0
/** Increments when the worker recovers asynchronously so pre-recovery in-flight RPCs cannot stomp recovered state. */
let recoveryEpoch = 0
/** Increments when switching or resetting projects so stale in-flight tasks cannot mutate the next session. */
let sessionGeneration = 0
/** Last canonical doc accepted by the engine (in TS snapshot shape) for validating queued dependent targets after a refusal. */
let lastAcceptedDoc: CanonicalProjectDoc | null = null
/** Last authoritative revision confirmed by Rust `Session`, sent as `baseRevision` on outgoing commands. */
let lastAcceptedRevision: number | null = null
/** Last engine revision actually projected into the UI stores (`useItemsStore` etc.). */
let lastProjectedRevision: number | null = null
/** History entries whose engine command was rejected, so an optimistic undo targeting them becomes a no-op. */
let refusedUndoEntries = new WeakSet<SessionHistoryEntry>()

type KeyedRecord = { id?: string; itemId?: string; [field: string]: unknown }

function scopeRecords(
  doc: CanonicalProjectDoc,
  collection: string,
  composition?: string,
): KeyedRecord[] {
  if (collection === 'compositions') {
    return ((doc.timeline.compositions ?? []) as unknown) as KeyedRecord[]
  }
  const scope = composition
    ? (doc.timeline.compositions?.find((c) => c.id === composition) as Record<string, unknown> | undefined)
    : (doc.timeline as Record<string, unknown>)
  return ((scope?.[collection] ?? []) as unknown) as KeyedRecord[]
}

function scopeItemIds(doc: CanonicalProjectDoc, composition?: string): Set<string> {
  const items = scopeRecords(doc, 'items', composition)
  return new Set(items.map((item) => String(item.id)))
}

/**
 * Returns true if `command` targets an item id that does not exist in `acceptedDoc` (and is not
 * created earlier within the same batch). Used when a preceding queued edit was refused by Rust so
 * dependent edits (e.g., dragging a clip whose paste was refused) are dropped cleanly instead of
 * failing a second time on the bridge.
 */
function commandReferencesMissingTarget(
  command: EditorCommand,
  acceptedDoc: CanonicalProjectDoc,
  defaultCompId: string | undefined,
  createdByScope: Map<string, Set<string>> = new Map(),
): boolean {
  const cmdRecord = command as unknown as Record<string, unknown>
  const cmdComp =
    typeof cmdRecord.composition_id === 'string'
      ? cmdRecord.composition_id
      : cmdRecord.composition_id === null
        ? undefined
        : defaultCompId
  const scopeKey = cmdComp ?? ROOT_HISTORY_CONTEXT

  const hasItem = (id: string): boolean =>
    Boolean(createdByScope.get(scopeKey)?.has(id)) || scopeItemIds(acceptedDoc, cmdComp).has(id)

  const recordCreated = (id: string) => {
    let set = createdByScope.get(scopeKey)
    if (!set) {
      set = new Set()
      createdByScope.set(scopeKey, set)
    }
    set.add(id)
  }

  switch (command.op) {
    case 'batch':
      for (const sub of command.commands) {
        if (commandReferencesMissingTarget(sub, acceptedDoc, cmdComp, createdByScope)) {
          return true
        }
      }
      return false
    case 'upsertItems': {
      try {
        const parsed = JSON.parse(command.items_json) as Array<{ id?: unknown }>
        if (Array.isArray(parsed)) {
          for (const item of parsed) {
            if (typeof item?.id === 'string') recordCreated(item.id)
          }
        }
      } catch {
        // Let Rust validate malformed payloads.
      }
      return false
    }
    case 'patchItems': {
      try {
        const parsed = JSON.parse(command.patches_json) as Array<{ id?: unknown }>
        if (Array.isArray(parsed)) {
          for (const patch of parsed) {
            if (typeof patch?.id === 'string' && !hasItem(patch.id)) {
              return true
            }
          }
        }
      } catch {
        // Let Rust validate malformed payloads.
      }
      return false
    }
    case 'moveItem':
    case 'removeItem':
    case 'setItemKeyframes':
    case 'setItemEffects':
    case 'setTransform':
    case 'setCrop':
    case 'addEffect':
    case 'removeEffect':
    case 'updateEffectParam':
    case 'setEffectEnabled':
    case 'reorderEffects':
    case 'addLayerStyle':
    case 'removeLayerStyle':
    case 'setTimeRemap':
    case 'setMotionBlur':
    case 'setSpeedCurve':
    case 'rateStretch':
    case 'insertFreezeFrame':
    case 'setKeyframe':
    case 'removeKeyframe':
    case 'clearKeyframeLane':
    case 'setPropertyLink':
    case 'setPropertyExpression':
    case 'setTransform3d':
    case 'setBlendMode':
    case 'trimItem':
    case 'splitClip': {
      const id = cmdRecord.item_id
      return typeof id === 'string' && !hasItem(id)
    }
    case 'addTransition': {
      const spec = command.transition
      return !hasItem(spec.leftClipId) || !hasItem(spec.rightClipId)
    }
    case 'updateTransition':
    case 'removeTransition': {
      const trId = cmdRecord.transition_id ?? cmdRecord.id
      if (typeof trId !== 'string') return false
      const transitions = scopeRecords(acceptedDoc, 'transitions', cmdComp)
      return !transitions.some((t) => String(t.id) === trId)
    }
    case 'moveItems':
      return command.moves.some((m) => !hasItem(m.item_id))
    case 'removeItems':
    case 'rippleDeleteItems':
      return command.item_ids.some((id) => !hasItem(id))
    case 'splitItems': {
      for (const cut of command.cuts) {
        if (!hasItem(cut.itemId)) return true
      }
      for (const cut of command.cuts) {
        if (typeof cut.newItemId === 'string') recordCreated(cut.newItemId)
      }
      return false
    }
    case 'duplicateItems': {
      for (const copy of command.copies) {
        if (!hasItem(copy.source_id)) return true
      }
      for (const copy of command.copies) {
        if (typeof copy.new_id === 'string') recordCreated(copy.new_id)
      }
      return false
    }
    case 'joinItems':
      return command.groups.some((group) => group.some((id) => !hasItem(id)))
    case 'edgeTrim':
    case 'rippleTrim':
    case 'slipTrim':
    case 'slideTrim': {
      const id = cmdRecord.item_id
      return typeof id === 'string' && !hasItem(id)
    }
    default:
      return false
  }
}

function projectSessionOrThrow(
  json: string,
  currentMeta: UiDisplayMeta | null,
): CanonicalProjectDoc {
  try {
    return projectSessionJsonToStores(json, currentMeta)
  } catch (err) {
    if (err instanceof ProjectionError) throw err
    throw new ProjectionError(
      err instanceof Error ? err.message : String(err),
      err instanceof Error ? { cause: err } : undefined,
    )
  }
}

function ensureRecoveryListener(bridge: SessionBridge | undefined): void {
  if (!bridge?.onRecovered || subscribedRecoveryBridge === bridge) return
  unsubRecoveryBridge?.()
  subscribedRecoveryBridge = bridge
  unsubRecoveryBridge = bridge.onRecovered((event) => {
    useSessionStore.getState().onSessionRecovered(event)
  })
}

function captureMarkerInOutSnapshot(): UiMarkerInOutSnapshot {
  const m = useMarkersStore.getState()
  return {
    markers: m.markers.map((marker) => ({ ...marker })),
    inPoint: m.inPoint,
    outPoint: m.outPoint,
    autoMark: m.autoMark,
  }
}

function sameMarkerInOut(a: UiMarkerInOutSnapshot, b: UiMarkerInOutSnapshot): boolean {
  return (
    a.inPoint === b.inPoint &&
    a.outPoint === b.outPoint &&
    a.autoMark === b.autoMark &&
    JSON.stringify(a.markers) === JSON.stringify(b.markers)
  )
}

function applyMarkerInOutSnapshot(snap: UiMarkerInOutSnapshot): void {
  const m = useMarkersStore.getState()
  m.setMarkers(snap.markers.map((marker) => ({ ...marker })))
  m.setInOutPoints(snap.inPoint, snap.outPoint, snap.autoMark)
}

function trimEntriesToEngineDepth(
  entries: SessionHistoryEntry[],
  engineDepth: number,
): SessionHistoryEntry[] {
  let remainingEngine = Math.max(0, engineDepth)
  const keptReversed: SessionHistoryEntry[] = []
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i]!
    if (entry.uiOnly) {
      keptReversed.push(entry)
    } else if (remainingEngine > 0) {
      keptReversed.push(entry)
      remainingEngine -= 1
    }
  }
  return keptReversed.reverse()
}

function syncEntriesToEngineDepth(
  entries: SessionHistoryEntry[],
  engineDepth: number,
  fallbackCommandType = 'RECOVERED_EDIT',
): SessionHistoryEntry[] {
  const targetEngineDepth = Math.min(MAX_UNDO_HISTORY, Math.max(0, engineDepth))
  const trimmed = trimEntriesToEngineDepth(entries, targetEngineDepth)
  const existingEngineCount = trimmed.filter((entry) => !entry.uiOnly).length
  const missing = targetEngineDepth - existingEngineCount
  if (missing <= 0) return trimmed
  const now = Date.now()
  const synthetic: SessionHistoryEntry[] = Array.from({ length: missing }, () => ({
    command: { type: fallbackCommandType },
    timestamp: now,
  }))
  return [...synthetic, ...trimmed].slice(-MAX_UNDO_HISTORY)
}

function mergeDisplayMeta(prev: UiDisplayMeta | null, next: UiDisplayMeta): UiDisplayMeta {
  if (!prev) return next
  const separatedVectorPropertiesByItemId: Record<string, string[]> = {}
  for (const [id, props] of Object.entries(prev.separatedVectorPropertiesByItemId ?? {})) {
    // Only carry forward entries for items not in the freshly captured snapshot (e.g. parked root
    // items while editing a sub-composition). Any item in `next.itemsById` has its authoritative
    // separation state in `next`, so Combine/Undo can clear it without resurrection.
    if (!(id in next.itemsById) && props.length > 0) {
      separatedVectorPropertiesByItemId[id] = props
    }
  }
  for (const [id, props] of Object.entries(next.separatedVectorPropertiesByItemId ?? {})) {
    if (props.length > 0) separatedVectorPropertiesByItemId[id] = props
  }
  return {
    ...next,
    tracksById: { ...prev.tracksById, ...next.tracksById },
    itemsById: { ...prev.itemsById, ...next.itemsById },
    compositionsById: { ...prev.compositionsById, ...next.compositionsById },
    separatedVectorPropertiesByItemId,
  }
}

function seedDisplayMeta(prev: UiDisplayMeta | null, seed: DisplayMetaSeed): UiDisplayMeta {
  const base = prev ?? captureUiDisplayMeta()
  return {
    ...base,
    tracksById: { ...base.tracksById, ...seed.tracksById },
    itemsById: { ...base.itemsById, ...seed.itemsById },
  }
}

function getSessionBridge(): SessionBridge | undefined {
  return typeof window !== 'undefined' ? window.editorHost?.session : undefined
}

function activeCompositionArg(activeContextKey: string): string | undefined {
  return activeContextKey === ROOT_HISTORY_CONTEXT ? undefined : activeContextKey
}

/** The `composition_id` a session command for the open timeline carries (`undefined` at the root). */
export function getActiveSessionCompositionId(): string | undefined {
  return activeCompositionArg(useSessionStore.getState().activeContextKey)
}

function commandContainsUpsertItems(command: EditorCommand): boolean {
  if (command.op === 'upsertItems') return true
  if (command.op === 'batch') return command.commands.some(commandContainsUpsertItems)
  return false
}

interface UpsertProjectionGuard {
  readonly queuedProjectedRev: number | null
  readonly queuedAuthSeq: number
  readonly hadUnprojectedAuthoritativeAtEnqueue: boolean
}

function captureUpsertProjectionGuard(
  command: EditorCommand,
  explicitBaseRevision?: number,
): UpsertProjectionGuard | null {
  if (explicitBaseRevision !== undefined || !commandContainsUpsertItems(command)) {
    return null
  }
  const hasUnprojectedAuthoritative = projectedAuthoritativeSeq < authoritativeAppliedSeq
  if (pendingAuthoritativeCommands === 0 && !hasUnprojectedAuthoritative) {
    return null
  }
  return {
    queuedProjectedRev: lastProjectedRevision,
    queuedAuthSeq: authoritativeAppliedSeq,
    hadUnprojectedAuthoritativeAtEnqueue: hasUnprojectedAuthoritative,
  }
}

function resolveBaseRevisionWithGuard(
  explicitBaseRevision: number | undefined,
  guard: UpsertProjectionGuard | null,
): number | undefined {
  if (explicitBaseRevision !== undefined) return explicitBaseRevision
  if (
    guard &&
    (guard.hadUnprojectedAuthoritativeAtEnqueue || authoritativeAppliedSeq !== guard.queuedAuthSeq)
  ) {
    // Keep the stale snapshot's reference revision immutable even if an earlier rejected sibling
    // already resynced `lastProjectedRevision` / `projectedAuthoritativeSeq` (0 when queued before
    // `openWithJournal` resolved, since authoritative Rust revisions are always >= 1).
    return guard.queuedProjectedRev ?? 0
  }
  return lastAcceptedRevision ?? undefined
}

function deriveConflictJournalPath(journalPath: string, baseRevision: number): string {
  const lastSlash = Math.max(journalPath.lastIndexOf('/'), journalPath.lastIndexOf('\\'))
  const dir = lastSlash >= 0 ? journalPath.slice(0, lastSlash + 1) : ''
  const fileName = lastSlash >= 0 ? journalPath.slice(lastSlash + 1) : journalPath
  const lastDot = fileName.lastIndexOf('.')
  if (lastDot > 0) {
    const stem = fileName.slice(0, lastDot)
    const ext = fileName.slice(lastDot)
    return `${dir}${stem}.conflict-r${baseRevision}${ext}`
  }
  return `${dir}${fileName}.conflict-r${baseRevision}`
}

/**
 * Runs `task` after every queued bridge task. The task that drains the queue re-projects the
 * session first when a command skipped its projection, so its promise and `flush()` settle on
 * stores that show the session.
 */
function enqueueBridgeTask<T>(task: () => Promise<T>): Promise<T> {
  pendingBridgeTasks += 1
  if (pendingBridgeTasks === 1 && !useSessionStore.getState().hasPendingBridgeTasks) {
    useSessionStore.setState({ hasPendingBridgeTasks: true })
  }
  const run = async (): Promise<T> => {
    try {
      return await task()
    } finally {
      pendingBridgeTasks -= 1
      if (pendingBridgeTasks === 0) {
        if (projectionStale) await reprojectStaleSession()
        if (pendingBridgeTasks === 0 && useSessionStore.getState().hasPendingBridgeTasks) {
          useSessionStore.setState({ hasPendingBridgeTasks: false })
        }
      }
    }
  }
  const next = dispatchChain.then(run, run)
  dispatchChain = next.then(
    () => undefined,
    (err) => {
      console.error('[useSessionStore] bridge task failed:', err)
    },
  )
  return next
}

/**
 * Projects the session into the stores when a command skipped its projection, unless a transaction
 * is open or anything mutated meanwhile. Runs inside the bridge chain; a failure is logged, never
 * thrown, so the command that drained the queue still resolves as applied.
 */
async function reprojectStaleSession(): Promise<void> {
  const bridge = getSessionBridge()
  const settled = () => {
    const state = useSessionStore.getState()
    return state.sessionOpen && state.transactionDepth === 0 && pendingBridgeTasks === 0
  }
  if (!bridge || !settled()) return
  const epoch = mutationEpoch
  const gen = sessionGeneration
  const seqBeforeFetch = authoritativeAppliedSeq
  try {
    let json: string
    let rev: number | null = lastAcceptedRevision
    let undoDepth: number | null = null
    let redoDepth: number | null = null
    if (bridge.snapshot) {
      const compId = activeCompositionArg(useSessionStore.getState().activeContextKey)
      const snap = await bridge.snapshot(compId)
      json = snap.projectJson
      rev = snap.revision
      undoDepth = snap.undoDepth
      redoDepth = snap.redoDepth
    } else {
      json = await bridge.projectJson()
      if (typeof bridge.revision === 'function') {
        try {
          rev = await bridge.revision()
        } catch {
          // Keep lastAcceptedRevision if revision() is unavailable on this bridge mock.
        }
      }
    }
    if (mutationEpoch !== epoch || sessionGeneration !== gen || !settled()) return
    const currentMeta = useSessionStore.getState().displayMeta
    const projected = projectSessionOrThrow(json, currentMeta)
    projectionStale = false
    lastAcceptedDoc = projected
    projectedAuthoritativeSeq = Math.max(projectedAuthoritativeSeq, seqBeforeFetch)
    if (rev !== null) {
      lastAcceptedRevision = rev
      lastProjectedRevision = rev
    }
    useSessionStore.setState((state) => {
      const undoEntries =
        undoDepth !== null
          ? syncEntriesToEngineDepth(state.undoEntries, undoDepth)
          : state.undoEntries
      const redoEntries =
        redoDepth !== null
          ? syncEntriesToEngineDepth(state.redoEntries, redoDepth)
          : state.redoEntries
      const topUndo = undoEntries[undoEntries.length - 1]
      const topRedo = redoEntries[redoEntries.length - 1]
      return {
        ...(lastAcceptedRevision !== null ? { revision: lastAcceptedRevision } : {}),
        lastCommittedDoc: projected,
        displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
        ...(undoDepth !== null || redoDepth !== null
          ? {
              undoEntries,
              redoEntries,
              undoDepth: undoEntries.length,
              redoDepth: redoEntries.length,
              canUndo: undoEntries.length > 0,
              canRedo: redoEntries.length > 0,
              lastCommandType: topUndo?.command.type ?? null,
              undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
              redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
            }
          : {}),
      }
    })
  } catch (err) {
    console.error('[useSessionStore] re-projection failed:', err)
  }
}

/** Re-projects a stale session once nothing is queued, e.g. when a transaction ends. */
function reprojectWhenSettled(): void {
  if (!projectionStale || pendingBridgeTasks > 0) return
  void enqueueBridgeTask(async () => {})
}

export const useSessionStore = create<SessionStoreState & SessionStoreActions>()((set, get) => {
  const pushHistoryEntry = (entry: SessionHistoryEntry) => {
    set((state) => {
      const undoEntries = [...state.undoEntries, entry].slice(-MAX_UNDO_HISTORY)
      return {
        undoEntries,
        redoEntries: [],
        undoDepth: undoEntries.length,
        redoDepth: 0,
        canUndo: undoEntries.length > 0,
        canRedo: false,
        lastCommandType: entry.command.type,
        undoLabel: formatTimelineCommandLabel(entry.command),
        redoLabel: null,
      }
    })
  }

  const pushLabelEntry = (command: TimelineCommand): SessionHistoryEntry => {
    const entry = { command, timestamp: Date.now() }
    pushHistoryEntry(entry)
    return entry
  }

  /**
   * Removes the entry of a command the session rejected. `redo` names the redo entries its push
   * cleared and the (empty) list the push left; they come back while the entry is still the latest
   * undo step and the redo list is still the one the push left, so nothing else changed history.
   */
  const dropHistoryEntry = (
    entry: SessionHistoryEntry,
    redo?: { cleared: SessionHistoryEntry[]; left: SessionHistoryEntry[] },
  ) => {
    refusedUndoEntries.add(entry)
    const matchesLeft = (list: SessionHistoryEntry[]) =>
      redo !== undefined &&
      list.length === redo.left.length &&
      redo.left.every((item, idx) => list[idx] === item)
    const matchesLeftPlusEntry = (list: SessionHistoryEntry[]) =>
      redo !== undefined &&
      list.length === redo.left.length + 1 &&
      list[list.length - 1] === entry &&
      redo.left.every((item, idx) => list[idx] === item)
    set((state) => {
      if (state.undoEntries.includes(entry)) {
        const restoresRedo =
          redo !== undefined &&
          state.undoEntries[state.undoEntries.length - 1] === entry &&
          matchesLeft(state.redoEntries)
        const undoEntries = state.undoEntries.filter((candidate) => candidate !== entry)
        const top = undoEntries[undoEntries.length - 1]
        const redoEntries = restoresRedo ? redo.cleared : state.redoEntries
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          undoEntries,
          undoDepth: undoEntries.length,
          canUndo: undoEntries.length > 0,
          lastCommandType: top?.command.type ?? null,
          undoLabel: top ? formatTimelineCommandLabel(top.command) : null,
          ...(restoresRedo
            ? {
                redoEntries,
                redoDepth: redoEntries.length,
                canRedo: redoEntries.length > 0,
                redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
              }
            : {}),
        }
      }
      if (state.redoEntries.includes(entry)) {
        const restoresRedo = redo !== undefined && matchesLeftPlusEntry(state.redoEntries)
        const redoEntries = restoresRedo
          ? redo.cleared
          : state.redoEntries.filter((candidate) => candidate !== entry)
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          redoEntries,
          redoDepth: redoEntries.length,
          canRedo: redoEntries.length > 0,
          redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
        }
      }
      for (const [ctxKey, ctx] of Object.entries(state.historyByContext)) {
        if (!ctx.undoEntries.includes(entry) && !ctx.redoEntries.includes(entry)) continue
        const restoresRedo =
          redo !== undefined &&
          ((ctx.undoEntries[ctx.undoEntries.length - 1] === entry &&
            matchesLeft(ctx.redoEntries)) ||
            matchesLeftPlusEntry(ctx.redoEntries))
        const undoEntries = ctx.undoEntries.filter((candidate) => candidate !== entry)
        const redoEntries = restoresRedo
          ? redo.cleared
          : ctx.redoEntries.filter((candidate) => candidate !== entry)
        return {
          historyByContext: {
            ...state.historyByContext,
            [ctxKey]: { undoEntries, redoEntries },
          },
        }
      }
      return state
    })
  }

  /**
   * Reconciles UI stores, revision, and undo/redo depths from the engine after a transport
   * timeout or worker exit, without marking the project refused or dropping applied undo steps.
   * Returns the engine revision when resync succeeded, or `null` if the engine is unreachable.
   */
  const tryResyncSessionFromEngine = async (
    bridge: SessionBridge,
    options?: { syncDepth?: boolean },
  ): Promise<number | null> => {
    const startGen = sessionGeneration
    const seqBeforeFetch = authoritativeAppliedSeq
    try {
      const compId = activeCompositionArg(get().activeContextKey)
      let revision: number
      let projectJson: string
      let undoDepth: number | null = null
      let redoDepth: number | null = null
      if (bridge.snapshot) {
        const snap = await bridge.snapshot(compId)
        revision = snap.revision
        projectJson = snap.projectJson
        undoDepth = snap.undoDepth
        redoDepth = snap.redoDepth
      } else {
        const [json, rev] = await Promise.all([bridge.projectJson(), bridge.revision()])
        revision = rev
        projectJson = json
      }
      if (startGen !== sessionGeneration) return null
      const currentMeta = get().displayMeta
      let projected: CanonicalProjectDoc | null = null
      try {
        projected = projectSessionOrThrow(projectJson, currentMeta)
        projectionStale = false
        lastAcceptedDoc = projected
        lastProjectedRevision = revision
        projectedAuthoritativeSeq = Math.max(projectedAuthoritativeSeq, seqBeforeFetch)
      } catch (projErr) {
        projectionStale = true
        lastAcceptedDoc = null
        console.error('[useSessionStore] projection failed during resync:', projErr)
      }
      lastAcceptedRevision = revision
      const reconcileDepth = options?.syncDepth ? syncEntriesToEngineDepth : trimEntriesToEngineDepth
      set((state) => {
        const undoEntries =
          undoDepth !== null ? reconcileDepth(state.undoEntries, undoDepth) : state.undoEntries
        const redoEntries =
          redoDepth !== null ? reconcileDepth(state.redoEntries, redoDepth) : state.redoEntries
        const topUndo = undoEntries[undoEntries.length - 1]
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          sessionOpen: true,
          sessionRefusal: null,
          revision,
          ...(projected
            ? {
                lastCommittedDoc: projected,
                displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
              }
            : {}),
          undoEntries,
          redoEntries,
          undoDepth: undoEntries.length,
          redoDepth: redoEntries.length,
          canUndo: undoEntries.length > 0,
          canRedo: redoEntries.length > 0,
          lastCommandType: topUndo?.command.type ?? null,
          undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
          redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
        }
      })
      return revision
    } catch (resyncErr) {
      projectionStale = true
      console.error('[useSessionStore] resync after transport error failed:', resyncErr)
      return null
    }
  }

  /**
   * Opens the session on `doc`. When the engine refuses, its reason is recorded for the user, with
   * where to open from so the next edit can try again, and the error is rethrown. Transport
   * timeouts and worker exits are never recorded as project refusals; instead the store resyncs
   * from the engine in case the open actually completed.
   */
  const openSession = async (
    bridge: SessionBridge,
    doc: CanonicalProjectDoc,
    journalPath: string,
    media: Record<string, string> | undefined,
  ): Promise<number> => {
    try {
      const rev = await bridge.openWithJournal(JSON.stringify(doc), journalPath, media)
      refusedOpen = null
      lastAcceptedDoc = doc
      lastAcceptedRevision = rev
      lastProjectedRevision = rev
      projectedAuthoritativeSeq = authoritativeAppliedSeq
      if (get().sessionRefusal !== null) set({ sessionRefusal: null })
      return rev
    } catch (err) {
      const classified = classifySessionError(err)
      if (isTransportSessionError(classified)) {
        const resyncedRev = await tryResyncSessionFromEngine(bridge)
        if (resyncedRev !== null) {
          refusedOpen = null
          return resyncedRev
        }
        throw classified
      }
      refusedOpen = { journalPath, media }
      lastAcceptedRevision = null
      lastProjectedRevision = null
      set({ sessionOpen: false, sessionRefusal: sessionRefusalReason(classified) })
      throw classified
    }
  }

  /**
   * Opens the refused project again on `doc`, the timeline of the latest edit made without a
   * session. Once it opens, the undo steps of the edits made without it go: the new session cannot
   * undo them. Another refusal only updates the reason.
   */
  const reopenRefusedSession = async (bridge: SessionBridge, doc: CanonicalProjectDoc) => {
    const target = refusedOpen
    if (!target) return
    const stale = new Set([...get().undoEntries, ...get().redoEntries])
    let rev: number
    try {
      rev = await openSession(bridge, doc, target.journalPath, { ...doc.media, ...target.media })
    } catch {
      return
    }
    const engineFree = (entries: SessionHistoryEntry[]) =>
      entries.filter((entry) => entry.uiOnly !== undefined || !stale.has(entry))
    set((state) => {
      const undoEntries = engineFree(state.undoEntries)
      const redoEntries = engineFree(state.redoEntries)
      const topUndo = undoEntries[undoEntries.length - 1]
      const topRedo = redoEntries[redoEntries.length - 1]
      return {
        sessionOpen: true,
        revision: rev,
        historyByContext: Object.fromEntries(
          Object.entries(state.historyByContext).map(([key, history]) => [
            key,
            {
              undoEntries: history.undoEntries.filter((entry) => entry.uiOnly !== undefined),
              redoEntries: history.redoEntries.filter((entry) => entry.uiOnly !== undefined),
            },
          ]),
        ),
        undoEntries,
        redoEntries,
        undoDepth: undoEntries.length,
        redoDepth: redoEntries.length,
        canUndo: undoEntries.length > 0,
        canRedo: redoEntries.length > 0,
        lastCommandType: topUndo?.command.type ?? null,
        undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
        redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
      }
    })
  }

  return {
    revision: 0,
    canUndo: false,
    canRedo: false,
    undoDepth: 0,
    redoDepth: 0,
    lastCommandType: null,
    undoLabel: null,
    redoLabel: null,
    activeContextKey: ROOT_HISTORY_CONTEXT,
    historyByContext: {},
    undoEntries: [],
    redoEntries: [],
    pendingRecovery: null,
    divergentJournal: null,
    activeJournalPath: null,
    hasPendingBridgeTasks: false,
    sessionOpen: false,
    sessionRefusal: null,
    transactionDepth: 0,
    lastCommittedDoc: null,
    displayMeta: null,

    markSessionOpened: (doc, revision) => {
      refusedOpen = null
      lastAcceptedDoc = doc
      lastAcceptedRevision = revision
      lastProjectedRevision = revision
      projectedAuthoritativeSeq = authoritativeAppliedSeq
      set((state) => ({
        sessionOpen: true,
        sessionRefusal: null,
        revision: state.sessionOpen ? Math.max(state.revision, revision) : revision,
        lastCommittedDoc: doc,
        displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
      }))
    },

    onSessionDelta: (delta) => {
      set((state) => ({
        revision: Math.max(state.revision, delta.revision),
      }))
    },

    onSessionRecovered: (event) => {
      const currentMeta = get().displayMeta
      const projected = projectSessionOrThrow(event.projectJson, currentMeta)
      mutationEpoch += 1
      recoveryEpoch += 1
      projectionStale = false
      lastAcceptedDoc = projected
      lastAcceptedRevision = event.revision
      lastProjectedRevision = event.revision
      projectedAuthoritativeSeq = authoritativeAppliedSeq
      set((state) => {
        const undoEntries = syncEntriesToEngineDepth(state.undoEntries, event.undoDepth)
        const redoEntries = syncEntriesToEngineDepth(state.redoEntries, event.redoDepth)
        const topUndo = undoEntries[undoEntries.length - 1]
        const topRedo = redoEntries[redoEntries.length - 1]
        return {
          sessionOpen: true,
          sessionRefusal: null,
          pendingRecovery: null,
          revision: event.revision,
          lastCommittedDoc: projected,
          displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
          undoEntries,
          redoEntries,
          undoDepth: undoEntries.length,
          redoDepth: redoEntries.length,
          canUndo: undoEntries.length > 0,
          canRedo: redoEntries.length > 0,
          lastCommandType: topUndo?.command.type ?? null,
          undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
          redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
        }
      })
    },

    recordUiHistory: <T>(
      command: TimelineCommand,
      action: () => T,
      undoRedo?: { undo: () => void; redo: () => void },
    ): T => {
      const state = get()
      if (state.transactionDepth > 0) {
        transactionRecordedCommands.push(command)
        if (undoRedo) transactionUiUndoRedo.push(undoRedo)
        return action()
      }
      const beforeUi = captureMarkerInOutSnapshot()
      const result = action()
      const afterUi = captureMarkerInOutSnapshot()
      const nextMeta = mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta())
      if (undoRedo || !sameMarkerInOut(beforeUi, afterUi)) {
        pushHistoryEntry({
          command,
          timestamp: Date.now(),
          uiOnly: {
            before: beforeUi,
            after: afterUi,
            ...(undoRedo ? { undo: undoRedo.undo, redo: undoRedo.redo } : {}),
          },
        })
      }
      set({ displayMeta: nextMeta })
      return result
    },

    submitTypedCommand: <T = void>(
      command: EditorCommand | readonly EditorCommand[],
      meta: TimelineCommand,
      options?: SubmitTypedCommandOptions<T>,
    ): T => {
      const list = Array.isArray(command) ? [...command] : [command]
      const state = get()
      if (state.transactionDepth > 0) {
        transactionRecordedCommands.push(meta)
        transactionTypedCommands.push(...list)
        if (options?.crossScope) transactionTypedCrossScope = true
        if (options?.seed) {
          transactionTypedSeed = {
            tracksById: { ...transactionTypedSeed.tracksById, ...options.seed.tracksById },
            itemsById: { ...transactionTypedSeed.itemsById, ...options.seed.itemsById },
          }
        }
        if (options?.media) {
          transactionTypedMedia = { ...transactionTypedMedia, ...options.media }
        }
        if (options?.afterCommitUi) {
          transactionTypedAfterUi.push(options.afterCommitUi)
        }
        return (options?.optimisticApply ? options.optimisticApply() : undefined) as T
      }

      const beforeUi = captureMarkerInOutSnapshot()
      const result = (options?.optimisticApply ? options.optimisticApply() : undefined) as T
      const afterUi = captureMarkerInOutSnapshot()
      const uiChanged = !sameMarkerInOut(beforeUi, afterUi)

      const capturedMeta = captureUiDisplayMeta()
      const mergedMeta = mergeDisplayMeta(get().displayMeta, capturedMeta)
      const nextMeta = options?.seed ? seedDisplayMeta(mergedMeta, options.seed) : mergedMeta
      const optimisticDoc = buildCanonicalProjectSnapshot()
      set({
        displayMeta: nextMeta,
        ...(optimisticDoc ? { lastCommittedDoc: optimisticDoc } : {}),
      })

      if (list.length === 0) {
        if (uiChanged) {
          pushHistoryEntry({
            command: meta,
            timestamp: Date.now(),
            uiOnly: { before: beforeUi, after: afterUi },
          })
        }
        return result
      }

      const activeComp = activeCompositionArg(get().activeContextKey)
      const finalCmd = packTypedCommand(list, activeComp, Boolean(options?.crossScope))

      const resolvedMedia =
        options?.media ??
        (() => {
          const snap = buildCanonicalProjectSnapshot()
          return snap?.media && Object.keys(snap.media).length > 0 ? snap.media : undefined
        })()

      const afterCommitUi =
        options?.afterCommitUi || uiChanged
          ? () => {
              if (uiChanged) applyMarkerInOutSnapshot(afterUi)
              options?.afterCommitUi?.()
            }
          : undefined

      const handleRefusal = (err: unknown) => {
        if (
          !isTransportSessionError(err) &&
          !isRevisionConflictError(err) &&
          !isPostCommitSessionError(err)
        ) {
          projectionStale = true
          reprojectWhenSettled()
          if (options?.onRefusal) {
            options.onRefusal(err)
          } else {
            notifyRefusedChange(err)
          }
        }
      }

      const bridge = getSessionBridge()
      if (bridge && !get().sessionOpen) {
        const afterDoc = buildCanonicalProjectSnapshot()
        const cmdEpoch = ++mutationEpoch
        const clearedRedo = get().redoEntries
        const entry = pushLabelEntry(meta)
        const leftRedo = get().redoEntries
        set({
          ...(afterDoc ? { lastCommittedDoc: afterDoc } : {}),
          revision: get().revision + 1,
        })
        const ticket = ++editsWithoutSession
        const queuedGen = sessionGeneration
        const queuedAtRefusalEpoch = refusalEpoch
        const tracksAuthoritative = !options?.optimisticApply
        const upsertGuard = captureUpsertProjectionGuard(finalCmd)
        if (tracksAuthoritative) pendingAuthoritativeCommands += 1
        void enqueueBridgeTask(async () => {
          try {
          if (queuedGen !== sessionGeneration) return
          if (!get().sessionOpen) {
            if (refusedOpen && afterDoc && ticket === editsWithoutSession) {
              await reopenRefusedSession(bridge, afterDoc)
            }
            return
          }
          if (
            queuedAtRefusalEpoch !== refusalEpoch &&
            lastAcceptedDoc &&
            commandReferencesMissingTarget(
              finalCmd,
              lastAcceptedDoc,
              activeCompositionArg(get().activeContextKey),
            )
          ) {
            dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
            projectionStale = true
            return
          }
          const startRecoveryEpoch = recoveryEpoch
          let delta: SessionDelta
          try {
            delta = await bridge.applyCommand(
              finalCmd,
              resolveBaseRevisionWithGuard(undefined, upsertGuard),
              resolvedMedia,
            )
          } catch (err) {
            if (queuedGen !== sessionGeneration) return
            const classified = classifySessionError(err)
            if (recoveryEpoch !== startRecoveryEpoch) {
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              projectionStale = true
              handleRefusal(classified)
              return
            }
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
              return
            }
            refusalEpoch += 1
            dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
            if (isRevisionConflictError(classified)) {
              await tryResyncSessionFromEngine(bridge, { syncDepth: true })
            } else {
              projectionStale = true
              handleRefusal(classified)
            }
            return
          }
          if (queuedGen !== sessionGeneration) return
          lastAcceptedRevision = delta.revision
          if (tracksAuthoritative) authoritativeAppliedSeq += 1
          const seqAfterApply = authoritativeAppliedSeq
          const applyDeferredSubmitUi = () => {
            if (options?.afterCommitUi) {
              const before = uiChanged ? beforeUi : captureMarkerInOutSnapshot()
              options.afterCommitUi()
              entry.uiCompanion = { before, after: captureMarkerInOutSnapshot() }
            } else if (uiChanged) {
              entry.uiCompanion = { before: beforeUi, after: afterUi }
            }
            projectionStale = true
            lastAcceptedDoc = null
            set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
          }
          if (
            mutationEpoch === cmdEpoch &&
            recoveryEpoch === startRecoveryEpoch &&
            get().transactionDepth === 0
          ) {
            let json: string
            try {
              json = await bridge.projectJson()
            } catch {
              if (queuedGen !== sessionGeneration) return
              applyDeferredSubmitUi()
              return
            }
            if (queuedGen !== sessionGeneration) return
            if (
              mutationEpoch !== cmdEpoch ||
              recoveryEpoch !== startRecoveryEpoch ||
              get().transactionDepth > 0
            ) {
              applyDeferredSubmitUi()
              return
            }
            try {
              const currentMeta = get().displayMeta
              const projected = projectSessionOrThrow(json, currentMeta)
              if (afterCommitUi) {
                const before = uiChanged ? beforeUi : captureMarkerInOutSnapshot()
                afterCommitUi()
                entry.uiCompanion = { before, after: captureMarkerInOutSnapshot() }
              }
              projectionStale = false
              lastAcceptedDoc = projected
              lastProjectedRevision = delta.revision
              projectedAuthoritativeSeq = Math.max(projectedAuthoritativeSeq, seqAfterApply)
              set({
                revision: delta.revision,
                lastCommittedDoc: projected,
                displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
              })
            } catch {
              applyDeferredSubmitUi()
            }
          } else {
            applyDeferredSubmitUi()
          }
          } finally {
            if (tracksAuthoritative) {
              pendingAuthoritativeCommands = Math.max(0, pendingAuthoritativeCommands - 1)
            }
          }
        })
        return result
      }

      void get()
        .dispatchCommand(
          finalCmd,
          meta,
          resolvedMedia,
          undefined,
          options?.seed,
          afterCommitUi,
          uiChanged ? beforeUi : undefined,
          undefined,
          Boolean(options?.optimisticApply),
        )
        .catch(handleRefusal)

      return result
    },

    dispatchCommand: async (
      command,
      meta,
      media,
      baseRevision,
      seed,
      afterCommitUi,
      uiCompanionBefore,
      uiCompanionUndoRedo,
      hasOptimisticMutation = false,
    ) => {
      const bridge = getSessionBridge()
      const entryMeta = meta ?? { type: command.op.toUpperCase() }
      const cmdEpoch = ++mutationEpoch
      const clearedRedo = get().redoEntries
      const entry = pushLabelEntry(entryMeta)
      const leftRedo = get().redoEntries
      if (seed) set((state) => ({ displayMeta: seedDisplayMeta(state.displayMeta, seed) }))
      if (!bridge) {
        if (afterCommitUi || uiCompanionUndoRedo) {
          const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
          afterCommitUi?.()
          entry.uiCompanion = {
            before,
            after: captureMarkerInOutSnapshot(),
            ...(uiCompanionUndoRedo ?? {}),
          }
        }
        set((state) => ({ revision: state.revision + 1 }))
        return null
      }
      const queuedGen = sessionGeneration
      const queuedAtRefusalEpoch = refusalEpoch
      const tracksAuthoritative = !hasOptimisticMutation
      const upsertGuard = captureUpsertProjectionGuard(command, baseRevision)
      if (tracksAuthoritative) pendingAuthoritativeCommands += 1
      return enqueueBridgeTask(async () => {
        try {
        if (queuedGen !== sessionGeneration) return null
        if (
          queuedAtRefusalEpoch !== refusalEpoch &&
          lastAcceptedDoc &&
          commandReferencesMissingTarget(
            command,
            lastAcceptedDoc,
            activeCompositionArg(get().activeContextKey),
          )
        ) {
          dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
          projectionStale = true
          return null
        }
        const startRecoveryEpoch = recoveryEpoch
        let delta: SessionDelta
        try {
          const effectiveBaseRevision = resolveBaseRevisionWithGuard(baseRevision, upsertGuard)
          delta = await bridge.applyCommand(command, effectiveBaseRevision, media)
        } catch (err) {
          if (queuedGen !== sessionGeneration) return null
          const classified = classifySessionError(err)
          if (recoveryEpoch !== startRecoveryEpoch) {
            dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
            projectionStale = true
            throw classified
          }
          if (isTransportSessionError(classified)) {
            await tryResyncSessionFromEngine(bridge)
            throw classified
          }
          refusalEpoch += 1
          dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
          if (isRevisionConflictError(classified)) {
            await tryResyncSessionFromEngine(bridge, { syncDepth: true })
          } else if (hasOptimisticMutation) {
            projectionStale = true
          }
          throw classified
        }
        if (queuedGen !== sessionGeneration) return null
        if (recoveryEpoch !== startRecoveryEpoch) {
          lastAcceptedRevision = delta.revision
          if (tracksAuthoritative) authoritativeAppliedSeq += 1
          lastAcceptedDoc = null
          projectionStale = true
          if (delta.splitOrigins && delta.splitOrigins.length > 0) {
            const autoSeed = {
              itemsById: seedSplitCuts(
                useItemsStore.getState().items,
                delta.splitOrigins.map(([itemId, newItemId]) => ({ itemId, newItemId })),
              ),
            }
            set((state) => ({
              revision: Math.max(state.revision, delta.revision),
              displayMeta: seedDisplayMeta(state.displayMeta, autoSeed),
            }))
          } else {
            set((state) => ({ revision: Math.max(state.revision, delta.revision) }))
          }
          if (afterCommitUi || uiCompanionUndoRedo) {
            const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
            afterCommitUi?.()
            entry.uiCompanion = {
              before,
              after: captureMarkerInOutSnapshot(),
              ...(uiCompanionUndoRedo ?? {}),
            }
            set((state) => ({
              displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
            }))
          }
          return delta
        }
        lastAcceptedRevision = delta.revision
        if (tracksAuthoritative) authoritativeAppliedSeq += 1
        const seqAfterApply = authoritativeAppliedSeq
        if (delta.splitOrigins && delta.splitOrigins.length > 0) {
          const autoSeed = {
            itemsById: seedSplitCuts(
              useItemsStore.getState().items,
              delta.splitOrigins.map(([itemId, newItemId]) => ({ itemId, newItemId })),
            ),
          }
          set((state) => ({
            revision: Math.max(state.revision, delta.revision),
            displayMeta: seedDisplayMeta(state.displayMeta, autoSeed),
          }))
        } else {
          set((state) => ({ revision: Math.max(state.revision, delta.revision) }))
        }
        if (mutationEpoch === cmdEpoch && get().transactionDepth === 0) {
          let json: string
          try {
            json = await bridge.projectJson()
          } catch (fetchErr) {
            if (queuedGen !== sessionGeneration) return null
            const classified = classifySessionError(fetchErr)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
            } else {
              projectionStale = true
              lastAcceptedDoc = null
            }
            throw markPostCommitError(classified)
          }
          if (queuedGen !== sessionGeneration) return null
          if (
            mutationEpoch !== cmdEpoch ||
            recoveryEpoch !== startRecoveryEpoch ||
            get().transactionDepth > 0
          ) {
            if (afterCommitUi || uiCompanionUndoRedo) {
              const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
              afterCommitUi?.()
              entry.uiCompanion = {
                before,
                after: captureMarkerInOutSnapshot(),
                ...(uiCompanionUndoRedo ?? {}),
              }
              set((state) => ({
                displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
              }))
            }
            projectionStale = true
            try {
              lastAcceptedDoc = JSON.parse(json) as CanonicalProjectDoc
            } catch {
              lastAcceptedDoc = null
            }
            return delta
          }
          try {
            const currentMeta = get().displayMeta
            const projected = projectSessionOrThrow(json, currentMeta)
            if (afterCommitUi || uiCompanionUndoRedo) {
              const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
              afterCommitUi?.()
              entry.uiCompanion = {
                before,
                after: captureMarkerInOutSnapshot(),
                ...(uiCompanionUndoRedo ?? {}),
              }
            }
            projectionStale = false
            lastAcceptedDoc = projected
            lastProjectedRevision = delta.revision
            projectedAuthoritativeSeq = Math.max(projectedAuthoritativeSeq, seqAfterApply)
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (projErr) {
            // The command applied in the engine; keep the undo step and mark projection stale.
            projectionStale = true
            lastAcceptedDoc = null
            throw markPostCommitError(projErr)
          }
        } else {
          if (afterCommitUi || uiCompanionUndoRedo) {
            const before = uiCompanionBefore ?? captureMarkerInOutSnapshot()
            afterCommitUi?.()
            entry.uiCompanion = {
              before,
              after: captureMarkerInOutSnapshot(),
              ...(uiCompanionUndoRedo ?? {}),
            }
            set((state) => ({
              displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
            }))
          }
          // A newer mutation started while the session applied this command; snapshot the engine
          // doc and mark projection stale so the queue tail re-projects.
          projectionStale = true
          try {
            lastAcceptedDoc = JSON.parse(await bridge.projectJson()) as CanonicalProjectDoc
          } catch {
            lastAcceptedDoc = null
          }
        }
        return delta
        } finally {
          if (tracksAuthoritative) {
            pendingAuthoritativeCommands = Math.max(0, pendingAuthoritativeCommands - 1)
          }
        }
      })
    },

    beginTransaction: () => {
      const current = get().transactionDepth
      if (current === 0) {
        mutationEpoch += 1
        resetTransactionBuffers()
        transactionStartDoc = get().lastCommittedDoc ?? buildCanonicalProjectSnapshot()
        transactionStartMeta = captureUiDisplayMeta()
        transactionStartUi = captureMarkerInOutSnapshot()
      }
      set({ transactionDepth: current + 1 })
    },

    commitTransaction: (command) => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth > 0) {
        return { committed: false, commands: [] }
      }
      const beforeUi = transactionStartUi ?? undefined
      const commands = [...transactionRecordedCommands]
      const typedCommands = [...transactionTypedCommands]
      const crossScope = transactionTypedCrossScope
      const seed = transactionTypedSeed
      const media = transactionTypedMedia
      const afterUis = [...transactionTypedAfterUi]
      const uiUndoRedoPairs = [...transactionUiUndoRedo]
      resetTransactionBuffers()

      const composedUiUndoRedo = composeUiUndoRedo(uiUndoRedoPairs)

      if (typedCommands.length > 0) {
        const afterUi = captureMarkerInOutSnapshot()
        const uiChanged = beforeUi !== undefined && !sameMarkerInOut(beforeUi, afterUi)
        const hasSeed =
          Object.keys(seed.tracksById ?? {}).length > 0 ||
          Object.keys(seed.itemsById ?? {}).length > 0
        const hasMedia = Object.keys(media).length > 0
        const combinedAfterUi =
          afterUis.length > 0 || uiChanged
            ? () => {
                if (uiChanged) applyMarkerInOutSnapshot(afterUi)
                for (const fn of afterUis) fn()
              }
            : undefined
        const mergedMeta = mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta())
        const optimisticDoc = buildCanonicalProjectSnapshot()
        set({
          displayMeta: hasSeed ? seedDisplayMeta(mergedMeta, seed) : mergedMeta,
          ...(optimisticDoc ? { lastCommittedDoc: optimisticDoc } : {}),
        })
        const activeComp = activeCompositionArg(get().activeContextKey)
        const finalCmd = packTypedCommand(typedCommands, activeComp, crossScope)
        const resolvedMedia =
          hasMedia
            ? media
            : (() => {
                const snap = buildCanonicalProjectSnapshot()
                return snap?.media && Object.keys(snap.media).length > 0 ? snap.media : undefined
              })()
        const handleTxRefusal = (err: unknown) => {
          if (
            !isTransportSessionError(err) &&
            !isRevisionConflictError(err) &&
            !isPostCommitSessionError(err)
          ) {
            projectionStale = true
            reprojectWhenSettled()
            notifyRefusedChange(err)
          }
        }
        const bridge = getSessionBridge()
        if (bridge && !get().sessionOpen) {
          const afterDoc = buildCanonicalProjectSnapshot()
          const cmdEpoch = ++mutationEpoch
          const clearedRedo = get().redoEntries
          const entry = pushLabelEntry(command)
          const leftRedo = get().redoEntries
          set({
            ...(afterDoc ? { lastCommittedDoc: afterDoc } : {}),
            revision: get().revision + 1,
          })
          const ticket = ++editsWithoutSession
          const queuedGen = sessionGeneration
          const queuedAtRefusalEpoch = refusalEpoch
          const upsertGuard = captureUpsertProjectionGuard(finalCmd)
          void enqueueBridgeTask(async () => {
            if (queuedGen !== sessionGeneration) return
            if (!get().sessionOpen) {
              if (refusedOpen && afterDoc && ticket === editsWithoutSession) {
                await reopenRefusedSession(bridge, afterDoc)
              }
              return
            }
            if (
              queuedAtRefusalEpoch !== refusalEpoch &&
              lastAcceptedDoc &&
              commandReferencesMissingTarget(
                finalCmd,
                lastAcceptedDoc,
                activeCompositionArg(get().activeContextKey),
              )
            ) {
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              projectionStale = true
              return
            }
            const startRecoveryEpoch = recoveryEpoch
            let delta: SessionDelta
            try {
              delta = await bridge.applyCommand(
                finalCmd,
                resolveBaseRevisionWithGuard(undefined, upsertGuard),
                resolvedMedia,
              )
            } catch (err) {
              if (queuedGen !== sessionGeneration) return
              const classified = classifySessionError(err)
              if (recoveryEpoch !== startRecoveryEpoch) {
                dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
                projectionStale = true
                handleTxRefusal(classified)
                return
              }
              if (isTransportSessionError(classified)) {
                await tryResyncSessionFromEngine(bridge)
                return
              }
              refusalEpoch += 1
              dropHistoryEntry(entry, { cleared: clearedRedo, left: leftRedo })
              if (isRevisionConflictError(classified)) {
                await tryResyncSessionFromEngine(bridge, { syncDepth: true })
              } else {
                projectionStale = true
                handleTxRefusal(classified)
              }
              return
            }
            if (queuedGen !== sessionGeneration) return
            lastAcceptedRevision = delta.revision
            const applyDeferredCommitUi = () => {
              if (afterUis.length > 0 || composedUiUndoRedo || uiChanged) {
                const before = uiChanged && beforeUi ? beforeUi : captureMarkerInOutSnapshot()
                for (const fn of afterUis) fn()
                entry.uiCompanion = {
                  before,
                  after: uiChanged ? afterUi : captureMarkerInOutSnapshot(),
                  ...(composedUiUndoRedo ?? {}),
                }
              }
              projectionStale = true
              lastAcceptedDoc = null
              set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
            }
            if (
              mutationEpoch === cmdEpoch &&
              recoveryEpoch === startRecoveryEpoch &&
              get().transactionDepth === 0
            ) {
              let json: string
              try {
                json = await bridge.projectJson()
              } catch {
                if (queuedGen !== sessionGeneration) return
                applyDeferredCommitUi()
                return
              }
              if (queuedGen !== sessionGeneration) return
              if (
                mutationEpoch !== cmdEpoch ||
                recoveryEpoch !== startRecoveryEpoch ||
                get().transactionDepth > 0
              ) {
                applyDeferredCommitUi()
                return
              }
              try {
                const currentMeta = get().displayMeta
                const projected = projectSessionOrThrow(json, currentMeta)
                if (combinedAfterUi || composedUiUndoRedo) {
                  const before = uiChanged && beforeUi ? beforeUi : captureMarkerInOutSnapshot()
                  combinedAfterUi?.()
                  entry.uiCompanion = {
                    before,
                    after: captureMarkerInOutSnapshot(),
                    ...(composedUiUndoRedo ?? {}),
                  }
                }
                projectionStale = false
                lastAcceptedDoc = projected
                lastProjectedRevision = delta.revision
                projectedAuthoritativeSeq = authoritativeAppliedSeq
                set({
                  revision: delta.revision,
                  lastCommittedDoc: projected,
                  displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
                })
              } catch {
                applyDeferredCommitUi()
              }
            } else {
              applyDeferredCommitUi()
            }
          })
          reprojectWhenSettled()
          return { committed: true, commands }
        }
        void get()
          .dispatchCommand(
            finalCmd,
            command,
            resolvedMedia,
            undefined,
            hasSeed ? seed : undefined,
            combinedAfterUi,
            uiChanged ? beforeUi : undefined,
            composedUiUndoRedo,
            true,
          )
          .catch(handleTxRefusal)
        reprojectWhenSettled()
        return { committed: true, commands }
      }

      if (beforeUi) {
        const afterUi = captureMarkerInOutSnapshot()
        const markersChanged = !sameMarkerInOut(beforeUi, afterUi)
        if (markersChanged || composedUiUndoRedo) {
          pushHistoryEntry({
            command,
            timestamp: Date.now(),
            uiOnly: {
              before: beforeUi,
              after: afterUi,
              ...(composedUiUndoRedo
                ? {
                    undo: () => {
                      if (markersChanged) applyMarkerInOutSnapshot(beforeUi)
                      composedUiUndoRedo.undo()
                    },
                    redo: () => {
                      if (markersChanged) applyMarkerInOutSnapshot(afterUi)
                      composedUiUndoRedo.redo()
                    },
                  }
                : {}),
            },
          })
          set({ displayMeta: mergeDisplayMeta(get().displayMeta, captureUiDisplayMeta()) })
          reprojectWhenSettled()
          return { committed: true, commands }
        }
      }
      reprojectWhenSettled()
      return { committed: false, commands }
    },

    rollbackTransaction: () => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) {
        const startDoc = transactionStartDoc
        const startMeta = transactionStartMeta
        const uiUndoRedoPairs = [...transactionUiUndoRedo]
        resetTransactionBuffers()
        for (let i = uiUndoRedoPairs.length - 1; i >= 0; i -= 1) {
          uiUndoRedoPairs[i]!.undo()
        }
        if (startDoc) {
          projectSessionJsonToStores(JSON.stringify(startDoc), startMeta ?? get().displayMeta)
        }
        reprojectWhenSettled()
      }
    },

    cancelTransaction: () => {
      const nextDepth = Math.max(0, get().transactionDepth - 1)
      set({ transactionDepth: nextDepth })
      if (nextDepth === 0) {
        resetTransactionBuffers()
        reprojectWhenSettled()
      }
    },

    undo: async () => {
      const state = get()
      if (state.undoEntries.length === 0) return

      const popped = state.undoEntries[state.undoEntries.length - 1]!
      const bridge = getSessionBridge()
      if (!popped.uiOnly && bridge && !state.sessionOpen) {
        // No engine session is open (e.g. refused project): resolve cleanly with no rejection.
        return
      }

      const prevStack = {
        undoEntries: state.undoEntries,
        redoEntries: state.redoEntries,
        undoDepth: state.undoDepth,
        redoDepth: state.redoDepth,
        canUndo: state.canUndo,
        canRedo: state.canRedo,
        lastCommandType: state.lastCommandType,
        undoLabel: state.undoLabel,
        redoLabel: state.redoLabel,
      }
      const nextUndo = state.undoEntries.slice(0, -1)
      const nextRedo = [...state.redoEntries, popped]
      set({
        undoEntries: nextUndo,
        redoEntries: nextRedo,
        undoDepth: nextUndo.length,
        redoDepth: nextRedo.length,
        canUndo: nextUndo.length > 0,
        canRedo: nextRedo.length > 0,
        lastCommandType: nextUndo[nextUndo.length - 1]?.command.type ?? null,
        undoLabel: nextUndo.length > 0 ? formatTimelineCommandLabel(nextUndo[nextUndo.length - 1]!.command) : null,
        redoLabel: formatTimelineCommandLabel(popped.command),
      })
      useTimelineSettingsStore.getState().markDirty()
      emitUiSound('select')

      if (popped.uiOnly) {
        if (popped.uiOnly.undo) {
          popped.uiOnly.undo()
        } else {
          applyMarkerInOutSnapshot(popped.uiOnly.before)
        }
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
        return
      }

      if (bridge) {
        const startedContextKey = state.activeContextKey
        const compId = activeCompositionArg(startedContextKey)
        const myEpoch = ++mutationEpoch
        const queuedGen = sessionGeneration
        const rollbackUndoStack = () => {
          if (queuedGen !== sessionGeneration) return
          const cur = get()
          if (mutationEpoch === myEpoch && cur.activeContextKey === startedContextKey) {
            set(prevStack)
            return
          }
          if (cur.activeContextKey !== startedContextKey) {
            const parked = cur.historyByContext[startedContextKey]
            if (parked && parked.undoEntries === nextUndo && parked.redoEntries === nextRedo) {
              set({
                historyByContext: {
                  ...cur.historyByContext,
                  [startedContextKey]: {
                    undoEntries: prevStack.undoEntries,
                    redoEntries: prevStack.redoEntries,
                  },
                },
              })
            }
          }
        }
        pendingAuthoritativeCommands += 1
        await enqueueBridgeTask(async () => {
          try {
          if (queuedGen !== sessionGeneration) return
          if (refusedUndoEntries.has(popped)) {
            // The command this undo targeted was rejected by the engine before undo ran;
            // dropHistoryEntry already evicted it, so do not undo the earlier committed step.
            return
          }
          if (!get().sessionOpen) {
            rollbackUndoStack()
            return
          }
          let delta: SessionDelta
          try {
            delta = await bridge.undo(compId)
          } catch (err) {
            if (queuedGen !== sessionGeneration) return
            const classified = classifySessionError(err)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
              throw classified
            }
            rollbackUndoStack()
            throw classified
          }
          if (queuedGen !== sessionGeneration) return
          lastAcceptedRevision = delta.revision
          authoritativeAppliedSeq += 1
          const seqAfterUndo = authoritativeAppliedSeq
          set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
          if (mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            projectionStale = true
            lastAcceptedDoc = null
            return
          }
          let json: string
          try {
            json = await bridge.projectJson()
          } catch (fetchErr) {
            if (queuedGen !== sessionGeneration) return
            const classified = classifySessionError(fetchErr)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
            } else {
              projectionStale = true
              lastAcceptedDoc = null
            }
            throw classified
          }
          if (queuedGen !== sessionGeneration) return
          if (mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            projectionStale = true
            lastAcceptedDoc = null
            return
          }
          try {
            const currentMeta = get().displayMeta
            const projected = projectSessionOrThrow(json, currentMeta)
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.before)
              popped.uiCompanion.undo?.()
            }
            projectionStale = false
            lastAcceptedDoc = projected
            lastProjectedRevision = delta.revision
            projectedAuthoritativeSeq = Math.max(projectedAuthoritativeSeq, seqAfterUndo)
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (projErr) {
            projectionStale = true
            lastAcceptedDoc = null
            throw projErr
          }
          } finally {
            pendingAuthoritativeCommands = Math.max(0, pendingAuthoritativeCommands - 1)
          }
        })
      } else if (popped.uiCompanion) {
        applyMarkerInOutSnapshot(popped.uiCompanion.before)
        popped.uiCompanion.undo?.()
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
      }
    },

    redo: async () => {
      const state = get()
      if (state.redoEntries.length === 0) return

      const popped = state.redoEntries[state.redoEntries.length - 1]!
      const bridge = getSessionBridge()
      if (!popped.uiOnly && bridge && !state.sessionOpen) {
        // No engine session is open (e.g. refused project): resolve cleanly with no rejection.
        return
      }

      const prevStack = {
        undoEntries: state.undoEntries,
        redoEntries: state.redoEntries,
        undoDepth: state.undoDepth,
        redoDepth: state.redoDepth,
        canUndo: state.canUndo,
        canRedo: state.canRedo,
        lastCommandType: state.lastCommandType,
        undoLabel: state.undoLabel,
        redoLabel: state.redoLabel,
      }
      const nextRedo = state.redoEntries.slice(0, -1)
      const nextUndo = [...state.undoEntries, popped].slice(-MAX_UNDO_HISTORY)
      set({
        undoEntries: nextUndo,
        redoEntries: nextRedo,
        undoDepth: nextUndo.length,
        redoDepth: nextRedo.length,
        canUndo: nextUndo.length > 0,
        canRedo: nextRedo.length > 0,
        lastCommandType: popped.command.type,
        undoLabel: formatTimelineCommandLabel(popped.command),
        redoLabel: nextRedo.length > 0 ? formatTimelineCommandLabel(nextRedo[nextRedo.length - 1]!.command) : null,
      })
      useTimelineSettingsStore.getState().markDirty()
      emitUiSound('select')

      if (popped.uiOnly) {
        if (popped.uiOnly.redo) {
          popped.uiOnly.redo()
        } else {
          applyMarkerInOutSnapshot(popped.uiOnly.after)
        }
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
        return
      }

      if (bridge) {
        const startedContextKey = state.activeContextKey
        const compId = activeCompositionArg(startedContextKey)
        const myEpoch = ++mutationEpoch
        const queuedGen = sessionGeneration
        const rollbackRedoStack = () => {
          if (queuedGen !== sessionGeneration) return
          const cur = get()
          if (mutationEpoch === myEpoch && cur.activeContextKey === startedContextKey) {
            set(prevStack)
            return
          }
          if (cur.activeContextKey !== startedContextKey) {
            const parked = cur.historyByContext[startedContextKey]
            if (parked && parked.undoEntries === nextUndo && parked.redoEntries === nextRedo) {
              set({
                historyByContext: {
                  ...cur.historyByContext,
                  [startedContextKey]: {
                    undoEntries: prevStack.undoEntries,
                    redoEntries: prevStack.redoEntries,
                  },
                },
              })
            }
          }
        }
        pendingAuthoritativeCommands += 1
        await enqueueBridgeTask(async () => {
          try {
          if (queuedGen !== sessionGeneration) return
          if (refusedUndoEntries.has(popped)) {
            // The command this redo targeted was rejected by the engine; do not call bridge.redo.
            return
          }
          if (!get().sessionOpen) {
            rollbackRedoStack()
            return
          }
          let delta: SessionDelta
          try {
            delta = await bridge.redo(compId)
          } catch (err) {
            if (queuedGen !== sessionGeneration) return
            const classified = classifySessionError(err)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
              throw classified
            }
            rollbackRedoStack()
            throw classified
          }
          if (queuedGen !== sessionGeneration) return
          lastAcceptedRevision = delta.revision
          authoritativeAppliedSeq += 1
          const seqAfterRedo = authoritativeAppliedSeq
          set((cur) => ({ revision: Math.max(cur.revision, delta.revision) }))
          if (mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            projectionStale = true
            lastAcceptedDoc = null
            return
          }
          let json: string
          try {
            json = await bridge.projectJson()
          } catch (fetchErr) {
            if (queuedGen !== sessionGeneration) return
            const classified = classifySessionError(fetchErr)
            if (isTransportSessionError(classified)) {
              await tryResyncSessionFromEngine(bridge)
            } else {
              projectionStale = true
              lastAcceptedDoc = null
            }
            throw classified
          }
          if (queuedGen !== sessionGeneration) return
          if (mutationEpoch !== myEpoch || get().transactionDepth > 0) {
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
              set((cur) => ({
                displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()),
              }))
            }
            projectionStale = true
            lastAcceptedDoc = null
            return
          }
          try {
            const currentMeta = get().displayMeta
            const projected = projectSessionOrThrow(json, currentMeta)
            if (popped.uiCompanion) {
              applyMarkerInOutSnapshot(popped.uiCompanion.after)
              popped.uiCompanion.redo?.()
            }
            projectionStale = false
            lastAcceptedDoc = projected
            lastProjectedRevision = delta.revision
            projectedAuthoritativeSeq = Math.max(projectedAuthoritativeSeq, seqAfterRedo)
            set({
              revision: delta.revision,
              lastCommittedDoc: projected,
              displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            })
          } catch (projErr) {
            projectionStale = true
            lastAcceptedDoc = null
            throw projErr
          }
          } finally {
            pendingAuthoritativeCommands = Math.max(0, pendingAuthoritativeCommands - 1)
          }
        })
      } else if (popped.uiCompanion) {
        applyMarkerInOutSnapshot(popped.uiCompanion.after)
        popped.uiCompanion.redo?.()
        set((cur) => ({ displayMeta: mergeDisplayMeta(cur.displayMeta, captureUiDisplayMeta()) }))
      }
    },

    saveSession: async (destination, uiMetadataJson, expectedBaseRevision) => {
      const bridge = getSessionBridge()
      if (!bridge) return null
      return enqueueBridgeTask(async () => {
        if (!get().sessionOpen) return null
        let rev: number
        try {
          rev =
            expectedBaseRevision !== undefined
              ? await bridge.saveProject(destination, uiMetadataJson, expectedBaseRevision)
              : await bridge.saveProject(destination, uiMetadataJson)
        } catch (err) {
          throw classifySessionError(err)
        }
        lastAcceptedRevision = rev
        if (!projectionStale) lastProjectedRevision = rev
        set({ revision: rev })
        return rev
      })
    },

    setJournalPath: (journalPath) => {
      set({ activeJournalPath: journalPath })
    },

    openSessionForProject: async (projectId, doc, journalPath, media, options) => {
      const openGen = ++sessionGeneration
      const bridge = getSessionBridge()
      ensureRecoveryListener(bridge)
      const currentMeta = captureUiDisplayMeta()
      if (!bridge) {
        lastAcceptedDoc = null
        lastAcceptedRevision = null
        lastProjectedRevision = null
        projectionStale = false
        invalidateSessionEvaluations()
        set({
          activeJournalPath: journalPath,
          pendingRecovery: null,
          sessionOpen: false,
          revision: doc.revision ?? 1,
          lastCommittedDoc: doc,
          displayMeta: mergeDisplayMeta(get().displayMeta, currentMeta),
        })
        return null
      }
      const skipJournalRecovery = options?.skipJournalRecovery === true
      const status = skipJournalRecovery ? null : await bridge.checkJournal(journalPath)
      if (openGen !== sessionGeneration) return null
      const docRevision = doc.revision ?? 1
      const journalIsStale = Boolean(
        status && status.exists && status.baseRevision > 0 && docRevision > status.baseRevision,
      )
      const hasPending = Boolean(
        status &&
          status.exists &&
          status.recoverable &&
          status.entryCount > 0 &&
          !journalIsStale,
      )
      const divergentJournal: DivergentJournalRecovery | null =
        journalIsStale && status && status.recoverable && status.entryCount > 0
          ? {
              projectId,
              backupPath: deriveConflictJournalPath(journalPath, status.baseRevision),
              baseRevision: status.baseRevision,
              diskRevision: docRevision,
              entryCount: status.entryCount,
              dismissed: false,
              media,
            }
          : !hasPending && status?.divergentBackupPath && (status.divergentEntryCount ?? 0) > 0
            ? {
                projectId,
                backupPath: status.divergentBackupPath,
                baseRevision: status.divergentBaseRevision ?? 0,
                diskRevision: docRevision,
                entryCount: status.divergentEntryCount ?? 0,
                dismissed: false,
                media,
              }
            : null
      refusedOpen = null
      projectionStale = false
      editsWithoutSession = 0
      invalidateSessionEvaluations()
      set({
        activeJournalPath: journalPath,
        pendingRecovery: hasPending && status ? { projectId, journalPath, status, media } : null,
        divergentJournal,
        sessionOpen: false,
        sessionRefusal: null,
        lastCommittedDoc: doc,
        displayMeta: mergeDisplayMeta(get().displayMeta, currentMeta),
      })
      if (hasPending) {
        await enqueueBridgeTask(async () => {
          if (openGen !== sessionGeneration) return
          lastAcceptedDoc = null
          lastAcceptedRevision = null
          lastProjectedRevision = null
        })
      } else {
        await enqueueBridgeTask(async () => {
          if (openGen !== sessionGeneration || get().pendingRecovery) return
          lastAcceptedDoc = null
          lastAcceptedRevision = null
          lastProjectedRevision = null
          const rev = await openSession(bridge, doc, journalPath, media ?? doc.media)
          if (openGen !== sessionGeneration) return
          invalidateSessionEvaluations()
          set((state) => ({
            sessionOpen: true,
            revision: rev,
            lastCommittedDoc: state.sessionOpen && state.lastCommittedDoc ? state.lastCommittedDoc : doc,
            displayMeta: mergeDisplayMeta(state.displayMeta, captureUiDisplayMeta()),
          }))
        })
      }
      return status
    },

    checkJournalForProject: async (projectId, journalPath, media) => {
      const checkGen = sessionGeneration
      const bridge = getSessionBridge()
      if (!bridge) {
        lastAcceptedDoc = null
        lastAcceptedRevision = null
        lastProjectedRevision = null
        invalidateSessionEvaluations()
        set({ activeJournalPath: journalPath, pendingRecovery: null })
        return null
      }
      const status = await bridge.checkJournal(journalPath)
      if (checkGen !== sessionGeneration) return null
      const hasPending = status.exists && status.recoverable && status.entryCount > 0
      set({
        activeJournalPath: journalPath,
        pendingRecovery: hasPending ? { projectId, journalPath, status, media } : null,
      })
      if (!hasPending && get().sessionOpen && get().lastCommittedDoc) {
        await enqueueBridgeTask(async () => {
          if (checkGen !== sessionGeneration) return
          const doc = get().lastCommittedDoc
          if (!doc || !get().sessionOpen || get().pendingRecovery) return
          const rev = await bridge.openWithJournal(
            JSON.stringify(doc),
            journalPath,
            media ?? doc.media,
          )
          if (checkGen !== sessionGeneration) return
          lastAcceptedDoc = doc
          lastAcceptedRevision = rev
          lastProjectedRevision = rev
          set({ revision: rev })
        })
      }
      return status
    },

    recoverPendingJournal: async () => {
      const pending = get().pendingRecovery
      const bridge = getSessionBridge()
      ensureRecoveryListener(bridge)
      if (!pending || !bridge) return null
      return enqueueBridgeTask(async () => {
        const mergedMedia = {
          ...(get().lastCommittedDoc?.media ?? {}),
          ...(pending.media ?? {}),
        }
        const rev = await bridge.recoverJournal(
          pending.journalPath,
          Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
        )
        const compId = activeCompositionArg(get().activeContextKey)
        let json: string
        let recoveredRevision = rev
        let recoveredUndoDepth = Math.max(0, pending.status.entryCount)
        let recoveredRedoDepth = 0
        if (bridge.snapshot) {
          const snap = await bridge.snapshot(compId)
          json = snap.projectJson
          recoveredRevision = Math.max(rev, snap.revision)
          recoveredUndoDepth = snap.undoDepth
          recoveredRedoDepth = snap.redoDepth
        } else {
          json = await bridge.projectJson()
        }
        const currentMeta = get().displayMeta
        const projected = projectSessionOrThrow(json, currentMeta)
        projectionStale = false
        lastAcceptedDoc = projected
        lastAcceptedRevision = recoveredRevision
        lastProjectedRevision = recoveredRevision
        projectedAuthoritativeSeq = authoritativeAppliedSeq
        invalidateSessionEvaluations()
        useTimelineSettingsStore.getState().markDirty()
        set((state) => {
          const undoEntries = syncEntriesToEngineDepth(state.undoEntries, recoveredUndoDepth)
          const redoEntries = syncEntriesToEngineDepth(state.redoEntries, recoveredRedoDepth)
          const topUndo = undoEntries[undoEntries.length - 1]
          const topRedo = redoEntries[redoEntries.length - 1]
          return {
            pendingRecovery: null,
            sessionOpen: true,
            revision: recoveredRevision,
            lastCommittedDoc: projected,
            displayMeta: mergeDisplayMeta(currentMeta, captureUiDisplayMeta()),
            undoEntries,
            redoEntries,
            undoDepth: undoEntries.length,
            redoDepth: redoEntries.length,
            canUndo: undoEntries.length > 0,
            canRedo: redoEntries.length > 0,
            lastCommandType: topUndo?.command.type ?? null,
            undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
            redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
          }
        })
        return recoveredRevision
      })
    },

    discardPendingJournal: async () => {
      const pending = get().pendingRecovery
      const bridge = getSessionBridge()
      if (!pending || !bridge) {
        set({ pendingRecovery: null })
        return
      }
      const discardGen = sessionGeneration
      await enqueueBridgeTask(async () => {
        if (discardGen !== sessionGeneration) return
        await bridge.discardJournal(pending.journalPath)
        if (discardGen !== sessionGeneration) return
        const doc = get().lastCommittedDoc
        if (doc) {
          try {
            const rev = await openSession(bridge, doc, pending.journalPath, pending.media ?? doc.media)
            if (discardGen !== sessionGeneration) return
            invalidateSessionEvaluations()
            set({ pendingRecovery: null, sessionOpen: true, revision: rev })
          } catch (err) {
            if (discardGen === sessionGeneration) {
              set({ pendingRecovery: null })
            }
            throw err
          }
          return
        }
        set({ pendingRecovery: null })
      })
    },

    extractDivergentJournalSnapshot: async (expectedProjectId) => {
      const divergent = get().divergentJournal
      const bridge = getSessionBridge()
      if (!divergent || !bridge) return null
      if (expectedProjectId !== undefined && divergent.projectId !== expectedProjectId) {
        return null
      }
      const startGen = sessionGeneration
      return enqueueBridgeTask(async () => {
        if (startGen !== sessionGeneration) return null
        const activeJournalPath = get().activeJournalPath
        let backupPath = divergent.backupPath
        if (activeJournalPath) {
          try {
            const latest = await bridge.checkJournal(activeJournalPath)
            if (latest.divergentBackupPath) {
              backupPath = latest.divergentBackupPath
            }
          } catch {
            // Fall back to the recorded backupPath if checkJournal fails.
          }
        }
        if (typeof bridge.recoverJournalSnapshot === 'function') {
          const projectJson = await bridge.recoverJournalSnapshot(backupPath)
          return { projectJson, backupPath }
        }
        // Fallback for mock bridges without stateless recoverJournalSnapshot:
        // capture current live JSON, replay backup, then restore current live session.
        const currentDoc = get().lastCommittedDoc
        const currentJson = get().sessionOpen
          ? await bridge.projectJson()
          : currentDoc
            ? JSON.stringify(currentDoc)
            : null
        const mergedMedia = {
          ...(currentDoc?.media ?? {}),
          ...(divergent.media ?? {}),
        }
        try {
          await bridge.recoverJournal(
            backupPath,
            Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
          )
          const projectJson = await bridge.projectJson()
          return { projectJson, backupPath }
        } finally {
          if (startGen === sessionGeneration && currentJson && activeJournalPath) {
            const rev = await bridge.openWithJournal(
              currentJson,
              activeJournalPath,
              Object.keys(mergedMedia).length > 0 ? mergedMedia : undefined,
            )
            lastAcceptedRevision = rev
            lastProjectedRevision = rev
          }
        }
      })
    },

    discardDivergentJournal: async (target) => {
      const bridge = getSessionBridge()
      if (target) {
        if (bridge) {
          await enqueueBridgeTask(async () => {
            await bridge.discardJournal(target.backupPath)
          })
        }
        set((state) =>
          state.divergentJournal && state.divergentJournal.projectId === target.projectId
            ? { divergentJournal: null }
            : state,
        )
        return
      }
      const divergent = get().divergentJournal
      if (!divergent || !bridge) {
        set({ divergentJournal: null })
        return
      }
      const targetProjectId = divergent.projectId
      const startGen = sessionGeneration
      await enqueueBridgeTask(async () => {
        if (startGen !== sessionGeneration) return
        const activeJournalPath = get().activeJournalPath
        let backupPath = divergent.backupPath
        if (activeJournalPath) {
          try {
            const latest = await bridge.checkJournal(activeJournalPath)
            if (latest.divergentBackupPath) {
              backupPath = latest.divergentBackupPath
            }
          } catch {
            // Fall back to recorded backupPath.
          }
        }
        await bridge.discardJournal(backupPath)
        set((state) =>
          state.divergentJournal?.projectId === targetProjectId
            ? { divergentJournal: null }
            : state,
        )
      })
    },

    dismissDivergentJournal: () => {
      set((state) =>
        state.divergentJournal
          ? { divergentJournal: { ...state.divergentJournal, dismissed: true } }
          : state,
      )
    },

    resetSession: () => {
      sessionGeneration += 1
      const bridge = getSessionBridge()
      if (bridge?.closeSession && get().sessionOpen) {
        void enqueueBridgeTask(async () => {
          await bridge.closeSession!()
        })
      }
      resetTransactionBuffers()
      projectionStale = false
      pendingAuthoritativeCommands = 0
      projectedAuthoritativeSeq = authoritativeAppliedSeq
      refusedOpen = null
      editsWithoutSession = 0
      refusalEpoch = 0
      recoveryEpoch = 0
      lastAcceptedDoc = null
      lastAcceptedRevision = null
      lastProjectedRevision = null
      invalidateSessionEvaluations()
      set({
        revision: 0,
        canUndo: false,
        canRedo: false,
        undoDepth: 0,
        redoDepth: 0,
        lastCommandType: null,
        undoLabel: null,
        redoLabel: null,
        activeContextKey: ROOT_HISTORY_CONTEXT,
        historyByContext: {},
        undoEntries: [],
        redoEntries: [],
        pendingRecovery: null,
        divergentJournal: null,
        activeJournalPath: null,
        hasPendingBridgeTasks: pendingBridgeTasks > 0,
        sessionOpen: false,
        sessionRefusal: null,
        transactionDepth: 0,
        lastCommittedDoc: null,
        displayMeta: null,
      })
    },

    setActiveContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) return
      mutationEpoch += 1
      invalidateSessionEvaluations()
      const incoming = state.historyByContext[key] ?? { undoEntries: [], redoEntries: [] }
      const { [key]: _ignored, ...others } = state.historyByContext
      const topUndo = incoming.undoEntries[incoming.undoEntries.length - 1]
      const topRedo = incoming.redoEntries[incoming.redoEntries.length - 1]
      set({
        historyByContext: {
          ...others,
          [state.activeContextKey]: { undoEntries: state.undoEntries, redoEntries: state.redoEntries },
        },
        activeContextKey: key,
        undoEntries: incoming.undoEntries,
        redoEntries: incoming.redoEntries,
        undoDepth: incoming.undoEntries.length,
        redoDepth: incoming.redoEntries.length,
        canUndo: incoming.undoEntries.length > 0,
        canRedo: incoming.redoEntries.length > 0,
        lastCommandType: topUndo?.command.type ?? null,
        undoLabel: topUndo ? formatTimelineCommandLabel(topUndo.command) : null,
        redoLabel: topRedo ? formatTimelineCommandLabel(topRedo.command) : null,
      })
    },

    removeContext: (compositionId) => {
      const key = historyContextKey(compositionId)
      const state = get()
      if (key === state.activeContextKey) {
        set({
          undoEntries: [],
          redoEntries: [],
          undoDepth: 0,
          redoDepth: 0,
          canUndo: false,
          canRedo: false,
          lastCommandType: null,
          undoLabel: null,
          redoLabel: null,
        })
        return
      }
      if (!(key in state.historyByContext)) return
      const { [key]: _removed, ...others } = state.historyByContext
      set({ historyByContext: others })
    },

    clearHistory: () => {
      resetTransactionBuffers()
      set({
        undoEntries: [],
        redoEntries: [],
        undoDepth: 0,
        redoDepth: 0,
        canUndo: false,
        canRedo: false,
        lastCommandType: null,
        undoLabel: null,
        redoLabel: null,
        historyByContext: {},
      })
    },

    flush: async () => {
      let pending: Promise<void>
      do {
        pending = dispatchChain
        await pending
      } while (dispatchChain !== pending)
    },

    getLastCommandType: () => get().lastCommandType,
    getUndoLabel: () => get().undoLabel,
    getRedoLabel: () => get().redoLabel,
    getHistoryEntries: () => {
      const state = get()
      const parked = Object.values(state.historyByContext).flatMap((ctx) => ctx.undoEntries)
      return [...state.undoEntries, ...parked]
    },
  }
})

registerSessionContextSync((compositionId) => {
  useSessionStore.getState().setActiveContext(compositionId)
})

/** Monotonic counter bumped whenever any session mutation, undo, redo, or recovery begins. */
export function getSessionMutationEpoch(): number {
  return mutationEpoch
}

/** True when the UI stores have not yet re-projected the latest authoritative Rust session state. */
export function isTimelineProjectionStale(): boolean {
  return projectionStale
}

/**
 * Waits for every queued session command and stale re-projection to settle before saving or
 * exporting. Rejects with `TimelineTransactionActiveError` while an interactive transaction is
 * open, or `TimelineSessionUnsettledError` if the engine projection could not be reconciled.
 */
export async function settleTimelineSnapshot(): Promise<void> {
  const finishMessage = () =>
    i18n.t('editor.autoSave.finishCurrentEdit', {
      defaultValue: 'Finish the current edit before saving or exporting.',
    })
  const store = useSessionStore.getState()
  if (store.transactionDepth > 0) {
    throw new TimelineTransactionActiveError(finishMessage())
  }
  await store.flush()
  if (useSessionStore.getState().transactionDepth > 0) {
    throw new TimelineTransactionActiveError(finishMessage())
  }
  if (projectionStale) {
    await reprojectStaleSession()
  }
  if (projectionStale) {
    throw new TimelineSessionUnsettledError(
      i18n.t('editor.autoSave.timelineOutOfSync', {
        defaultValue: 'The timeline is still syncing with the engine. Try again in a moment.',
      }),
    )
  }
}
