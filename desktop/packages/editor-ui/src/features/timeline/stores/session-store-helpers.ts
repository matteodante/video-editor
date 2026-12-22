import {
  ProjectionError,
  type EditorCommand,
  type SessionBridge,
  type SessionRecoveredEvent,
} from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { useMarkersStore } from './markers-store'
import {
  captureUiDisplayMeta,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
  type UiDisplayMeta,
} from './session-projection'
import {
  MAX_UNDO_HISTORY,
  ROOT_HISTORY_CONTEXT,
  type DisplayMetaSeed,
  type SessionHistoryEntry,
  type SessionRuntime,
  type UiMarkerInOutSnapshot,
  type InsertProjectionGuard,
} from './session-store-types'

export function packTypedCommand(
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

export function markProjectionCurrent(runtime: SessionRuntime): void {
  runtime.projectionStale = false
  runtime.rollbackPending = false
}

/** Snapshot replacements and inserts cannot be rebased across a refused edit.
 * The old UI can still be visible while the rollback snapshot IPC is in flight.
 */
export function shouldDropAfterRefusal(
  runtime: SessionRuntime,
  queuedEpoch: number | null,
  command: EditorCommand,
  context: string,
): boolean {
  if (queuedEpoch === runtime.refusalEpoch) return false
  // Inserts queued before the refusal already carry their original revision
  // guard. Only suppress inserts captured inside the rollback window itself.
  if (commandNeedsProjectedSnapshot(command, queuedEpoch === null)) return true
  return runtime.lastAcceptedDoc !== null &&
    commandReferencesMissingTarget(command, runtime.lastAcceptedDoc, activeCompositionArg(context))
}

/**
 * Returns true for a missing item id (unless created earlier
 * within the same batch). Used when a preceding queued edit was refused by Rust so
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
    case 'insertItems': {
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
    case 'setFit':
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

export function projectSessionOrThrow(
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

export function captureMarkerInOutSnapshot(): UiMarkerInOutSnapshot {
  const m = useMarkersStore.getState()
  return {
    markers: m.markers.map((marker) => ({ ...marker })),
    inPoint: m.inPoint,
    outPoint: m.outPoint,
    autoMark: m.autoMark,
  }
}

export function sameMarkerInOut(a: UiMarkerInOutSnapshot, b: UiMarkerInOutSnapshot): boolean {
  return (
    a.inPoint === b.inPoint &&
    a.outPoint === b.outPoint &&
    a.autoMark === b.autoMark &&
    JSON.stringify(a.markers) === JSON.stringify(b.markers)
  )
}

function commandContainsOp(command: EditorCommand, op: 'setMarkers' | 'setTimelineInOut'): boolean {
  if (command.op === op) return true
  if (command.op === 'batch') return command.commands.some((sub) => commandContainsOp(sub, op))
  return false
}

export function needsUiCompanionForCommand(
  command: EditorCommand,
  before: UiMarkerInOutSnapshot,
  after: UiMarkerInOutSnapshot,
  rustSessionOpen: boolean,
): boolean {
  const markersChanged = JSON.stringify(before.markers) !== JSON.stringify(after.markers)
  const inOutChanged =
    before.inPoint !== after.inPoint ||
    before.outPoint !== after.outPoint ||
    before.autoMark !== after.autoMark
  if (!markersChanged && !inOutChanged) return false
  if (!rustSessionOpen) return true
  if (markersChanged && !commandContainsOp(command, 'setMarkers')) return true
  if (inOutChanged && !commandContainsOp(command, 'setTimelineInOut')) return true
  return false
}

export function applyMarkerInOutSnapshot(snap: UiMarkerInOutSnapshot): void {
  const m = useMarkersStore.getState()
  m.setMarkers(snap.markers.map((marker) => ({ ...marker })))
  m.setInOutPoints(snap.inPoint, snap.outPoint, snap.autoMark)
}

export function trimEntriesToEngineDepth(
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

export function syncEntriesToEngineDepth(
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

export interface ContextHistorySnapshot {
  undoEntries: SessionHistoryEntry[]
  redoEntries: SessionHistoryEntry[]
}

export function reconcileContextHistories(
  activeContextKey: string,
  activeUndoEntries: SessionHistoryEntry[],
  activeRedoEntries: SessionHistoryEntry[],
  historyByContext: Record<string, ContextHistorySnapshot>,
  rootUndoDepth: number,
  rootRedoDepth: number,
  compositionDepths?: Readonly<
    Record<string, { readonly undoDepth: number; readonly redoDepth: number }>
  >,
): {
  undoEntries: SessionHistoryEntry[]
  redoEntries: SessionHistoryEntry[]
  historyByContext: Record<string, ContextHistorySnapshot>
} {
  const depthFor = (key: string): { undoDepth: number; redoDepth: number } | null => {
    if (key === ROOT_HISTORY_CONTEXT) {
      return { undoDepth: rootUndoDepth, redoDepth: rootRedoDepth }
    }
    if (compositionDepths !== undefined) {
      const entry = compositionDepths[key]
      return entry
        ? { undoDepth: entry.undoDepth, redoDepth: entry.redoDepth }
        : { undoDepth: 0, redoDepth: 0 }
    }
    if (key === activeContextKey) {
      return { undoDepth: rootUndoDepth, redoDepth: rootRedoDepth }
    }
    return null
  }

  const activeTarget = depthFor(activeContextKey)
  const undoEntries = activeTarget
    ? syncEntriesToEngineDepth(activeUndoEntries, activeTarget.undoDepth)
    : activeUndoEntries
  const redoEntries = activeTarget
    ? syncEntriesToEngineDepth(activeRedoEntries, activeTarget.redoDepth)
    : activeRedoEntries

  const nextParked: Record<string, ContextHistorySnapshot> = {}
  const parkedKeys = new Set<string>(Object.keys(historyByContext))
  if (activeContextKey !== ROOT_HISTORY_CONTEXT && (rootUndoDepth > 0 || rootRedoDepth > 0)) {
    parkedKeys.add(ROOT_HISTORY_CONTEXT)
  }
  if (compositionDepths) {
    for (const [cid, depth] of Object.entries(compositionDepths)) {
      if (cid !== activeContextKey && (depth.undoDepth > 0 || depth.redoDepth > 0)) {
        parkedKeys.add(cid)
      }
    }
  }
  parkedKeys.delete(activeContextKey)

  for (const key of parkedKeys) {
    const existing = historyByContext[key] ?? { undoEntries: [], redoEntries: [] }
    const target = depthFor(key)
    if (!target) {
      nextParked[key] = existing
      continue
    }
    nextParked[key] = {
      undoEntries: syncEntriesToEngineDepth(existing.undoEntries, target.undoDepth),
      redoEntries: syncEntriesToEngineDepth(existing.redoEntries, target.redoDepth),
    }
  }

  return { undoEntries, redoEntries, historyByContext: nextParked }
}

export function mergeDisplayMeta(prev: UiDisplayMeta | null, next: UiDisplayMeta): UiDisplayMeta {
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

export function seedDisplayMeta(prev: UiDisplayMeta | null, seed: DisplayMetaSeed): UiDisplayMeta {
  const base = prev ?? captureUiDisplayMeta()
  return {
    ...base,
    tracksById: { ...base.tracksById, ...seed.tracksById },
    itemsById: { ...base.itemsById, ...seed.itemsById },
  }
}

export function getSessionBridge(): SessionBridge | undefined {
  return typeof window !== 'undefined' ? window.editorHost?.session : undefined
}

export function activeCompositionArg(activeContextKey: string): string | undefined {
  return activeContextKey === ROOT_HISTORY_CONTEXT ? undefined : activeContextKey
}

function commandNeedsProjectedSnapshot(command: EditorCommand, includeInserts = true): boolean {
  // setTracks replaces the complete list. Rebasing it onto an unseen undo
  // can prune the just-restored track and all its clips as "orphans".
  if ((includeInserts && command.op === 'insertItems') || command.op === 'setTracks') return true
  if (command.op === 'batch') return command.commands.some((sub) => commandNeedsProjectedSnapshot(sub, includeInserts))
  return false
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
  if (lastDot > 0) {
    return {
      dir,
      stem: fileName.slice(0, lastDot),
      ext: fileName.slice(lastDot),
    }
  }
  return { dir, stem: fileName, ext: '' }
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
  const mid =
    ext.length > 0 ? fileName.slice(prefix.length, -ext.length) : fileName.slice(prefix.length)
  return /^[0-9]+(?:-[0-9]+)?$/.test(mid)
}

export function joinJournalSiblingPath(journalPath: string, fileName: string): string {
  const { dir } = splitJournalPath(journalPath)
  return `${dir}${fileName}`
}

export type ConflictBackupSnapshot =
  | { readonly kind: 'names'; readonly names: Set<string> }
  | { readonly kind: 'status'; readonly backupPath: string | null }

export async function captureConflictBackupState(
  projectId: string,
  journalPath: string,
): Promise<ConflictBackupSnapshot> {
  try {
    const entries = await window.editorHost?.workspace?.list(`projects/${projectId}`)
    if (Array.isArray(entries)) {
      const names = new Set<string>()
      for (const entry of entries) {
        if (entry.kind === 'file' && isConflictJournalFileName(entry.name, journalPath)) {
          names.add(entry.name)
        }
      }
      return { kind: 'names', names }
    }
  } catch {}
  try {
    const status = await window.editorHost?.session?.checkJournal(journalPath)
    return { kind: 'status', backupPath: status?.divergentBackupPath ?? null }
  } catch {
    return { kind: 'status', backupPath: null }
  }
}

export async function detectNewConflictBackups(
  projectId: string,
  journalPath: string,
  before: ConflictBackupSnapshot,
): Promise<string[]> {
  if (before.kind === 'names') {
    try {
      const entries = await window.editorHost?.workspace?.list(`projects/${projectId}`)
      if (Array.isArray(entries)) {
        const created: string[] = []
        for (const entry of entries) {
          if (
            entry.kind === 'file' &&
            isConflictJournalFileName(entry.name, journalPath) &&
            !before.names.has(entry.name)
          ) {
            created.push(joinJournalSiblingPath(journalPath, entry.name))
          }
        }
        return created
      }
    } catch {}
    return []
  }
  try {
    const status = await window.editorHost?.session?.checkJournal(journalPath)
    const afterBackup = status?.divergentBackupPath ?? null
    if (afterBackup && afterBackup !== before.backupPath) {
      return [afterBackup]
    }
  } catch {}
  return []
}

export function notifyJournalQuarantined(reason: string | null | undefined, journalPath: string): void {
  console.warn('[useSessionStore] session journal damaged and quarantined:', reason ?? 'truncated', journalPath)
  toast.warning(i18n.t('editor.recovery.journalQuarantined'))
}

export function notifyPartialJournalRecovered(reason: string | null | undefined): void {
  console.warn('[useSessionStore] recovered valid prefix from damaged journal:', reason ?? 'truncated tail')
  toast.warning(i18n.t('editor.recovery.partialRecovered'))
}

export function notifySessionRecoveryEvent(event: SessionRecoveredEvent): void {
  if (event.recoveryTimedOut) {
    console.warn(
      '[useSessionStore] worker recovery timed out; journal preserved on disk:',
      event.recoveryWarning ?? 'recovery timeout',
    )
    toast.warning(i18n.t('editor.recovery.workerFallback'))
    return
  }
  if (event.fallback) {
    console.warn(
      '[useSessionStore] worker recovery fell back to saved project:',
      event.recoveryWarning ?? 'journal replay failed',
      event.quarantinedJournalPath ?? '',
    )
    toast.warning(i18n.t('editor.recovery.workerFallback'))
  } else if (event.partialRecovery) {
    notifyPartialJournalRecovered(event.recoveryWarning)
  }
}


export function captureInsertProjectionGuard(
  runtime: SessionRuntime,
  command: EditorCommand,
  explicitBaseRevision?: number,
): InsertProjectionGuard | null {
  if (explicitBaseRevision !== undefined || !commandNeedsProjectedSnapshot(command)) {
    return null
  }
  const hasUnprojectedAuthoritative =
    runtime.projectedAuthoritativeSeq < runtime.authoritativeAppliedSeq
  if (runtime.pendingAuthoritativeCommands === 0 && !hasUnprojectedAuthoritative) {
    return null
  }
  return {
    queuedProjectedRev: runtime.lastProjectedRevision,
    queuedAuthSeq: runtime.authoritativeAppliedSeq,
    hadUnprojectedAuthoritativeAtEnqueue: hasUnprojectedAuthoritative,
  }
}

export function resolveBaseRevisionWithGuard(
  runtime: SessionRuntime,
  explicitBaseRevision: number | undefined,
  guard: InsertProjectionGuard | null,
): number | undefined {
  if (explicitBaseRevision !== undefined) return explicitBaseRevision
  if (
    guard &&
    (guard.hadUnprojectedAuthoritativeAtEnqueue ||
      runtime.authoritativeAppliedSeq !== guard.queuedAuthSeq)
  ) {
    // Keep the stale snapshot's reference revision immutable even if an earlier rejected sibling
    // already resynced `lastProjectedRevision` / `projectedAuthoritativeSeq` (0 when queued before
    // `openWithJournal` resolved, since authoritative Rust revisions are always >= 1).
    return guard.queuedProjectedRev ?? 0
  }
  return runtime.lastAcceptedRevision ?? undefined
}
