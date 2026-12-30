import {
  ProjectionError,
  type EditorCommand,
  type SessionBridge,
  type SessionDelta,
  type SessionRecoveredEvent,
} from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import type { TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { useMarkersStore } from './markers-store'
import { useItemsStore } from './items-store'
import { withItemIndexes } from './items-store-indexes'
import { useKeyframesStore } from './keyframes-store'
import { useCompositionsStore } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { createShadowOverlayProjector } from './runtime-media-overlay'
import { seedSplitCuts } from './display-meta-seed'
import { sanitizeInOutPoints } from '../utils/in-out-points'
import { getActiveInOutMaxFrame } from './in-out-bound'
import {
  captureUiDisplayMeta,
  hydrateKeyframesWithSeparated,
  hydrateProjectedItem,
  projectSessionJsonToStores,
  reconcileTimelineSelection,
  uiKeyframesToCanonical21,
  type CanonicalProjectDoc,
  type UiDisplayMeta,
} from './session-projection'
import {
  MAX_UNDO_HISTORY,
  ROOT_HISTORY_CONTEXT,
  composeUiUndoRedo,
  deriveConflictJournalPath,
  isConflictJournalFileName,
  joinJournalSiblingPath,
  packTypedCommand,
  sameJsonValue,
  type DisplayMetaSeed,
  type SessionHistoryEntry,
  type SessionRuntime,
  type UiMarkerInOutSnapshot,
  type InsertProjectionGuard,
} from './session-store-types'

export {
  composeUiUndoRedo,
  deriveConflictJournalPath,
  isConflictJournalFileName,
  joinJournalSiblingPath,
  packTypedCommand,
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
const SINGLE_ITEM_TARGET_OPS = new Set<string>([
  'moveItem', 'removeItem', 'setItemKeyframes', 'setItemEffects', 'setTransform', 'setCrop',
  'setFit', 'addEffect', 'removeEffect', 'updateEffectParam', 'setEffectEnabled', 'reorderEffects',
  'addLayerStyle', 'removeLayerStyle', 'setTimeRemap', 'setMotionBlur', 'setSpeedCurve',
  'rateStretch', 'insertFreezeFrame', 'setKeyframe', 'removeKeyframe', 'clearKeyframeLane',
  'setPropertyLink', 'setPropertyExpression', 'setTransform3d', 'setBlendMode', 'trimItem',
  'splitClip', 'edgeTrim', 'rippleTrim', 'slipTrim', 'slideTrim',
])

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

  if (SINGLE_ITEM_TARGET_OPS.has(command.op)) {
    const id = cmdRecord.item_id
    return typeof id === 'string' && !hasItem(id)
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

export function buildSplitOriginSeed(delta: SessionDelta): DisplayMetaSeed | null {
  if (!delta.splitOrigins || delta.splitOrigins.length === 0) return null
  return {
    itemsById: seedSplitCuts(
      useItemsStore.getState().items,
      delta.splitOrigins.map(([itemId, newItemId]) => ({ itemId, newItemId })),
    ),
  }
}

/**
 * Applies a single-scope, in-place incremental [`SessionDeltaPatch`] directly to Zustand stores
 * without fetching `projectJson()`, preserving `===` object identity for all unchanged clips,
 * tracks, transitions, keyframes, and compositions. Returns `null` when full snapshot projection
 * is required.
 */
function patchSeparatedVectorMap(
  prev: Record<string, string[]> | undefined,
  patchSep: Readonly<Record<string, readonly string[] | null>> | undefined,
): Record<string, string[]> | undefined {
  if (!patchSep || Object.keys(patchSep).length === 0) return prev
  const next: Record<string, string[]> = { ...(prev ?? {}) }
  for (const [id, props] of Object.entries(patchSep)) {
    if (props && props.length > 0) next[id] = [...props]
    else delete next[id]
  }
  return Object.keys(next).length > 0 ? next : undefined
}

export function tryProjectDeltaPatchToStores(
  delta: SessionDelta,
  currentMeta: UiDisplayMeta | null,
  lastAcceptedDoc: CanonicalProjectDoc | null,
): { readonly doc: CanonicalProjectDoc; readonly displayMeta: UiDisplayMeta } | null {
  const patch = delta.patch
  if (!patch || patch.kind !== 'items' || !lastAcceptedDoc) return null
  const activeCompId = useCompositionNavigationStore.getState().activeCompositionId
  if ((patch.compositionId ?? null) !== activeCompId) return null

  const itemsState = useItemsStore.getState()
  if (itemsState.items.length !== patch.expectedItemCount) return null
  const patchEntries = Object.entries(patch.items)
  if (patchEntries.length === 0) return null
  for (const [id, rawItem] of patchEntries) {
    if (!rawItem || !Object.hasOwn(itemsState.itemById, id)) return null
  }

  const targetProjectId =
    lastAcceptedDoc.id ?? currentMeta?.projectId ?? useProjectStore.getState().currentProject?.id ?? null
  const mergeShadowRemoval = createShadowOverlayProjector(
    targetProjectId,
    currentMeta?.shadowPieceSrcByPath,
  )
  const fps = useTimelineSettingsStore.getState().fps
  let nextItems: TimelineItem[] | null = null
  let timingChanged = patch.compositionDurationInFrames !== undefined
  const updatedById = new Map<string, TimelineItem>()
  for (const [id, rawItem] of patchEntries) {
    const candidate = hydrateProjectedItem(
      rawItem as unknown as TimelineItem,
      fps,
      currentMeta,
      mergeShadowRemoval,
    )
    const prev = itemsState.itemById[id]!
    if (!sameJsonValue(prev, candidate)) {
      if (prev.from !== candidate.from || prev.durationInFrames !== candidate.durationInFrames) {
        timingChanged = true
      }
      if (!nextItems) nextItems = itemsState.items.slice()
      const idx = nextItems.findIndex((it) => it.id === id)
      if (idx < 0) return null
      nextItems[idx] = candidate
      updatedById.set(id, candidate)
    }
  }
  const finalItems = nextItems ?? itemsState.items
  if (nextItems) {
    useItemsStore.setState((state) => withItemIndexes(nextItems!, state))
  }

  const kfState = useKeyframesStore.getState()
  let nextKeyframes: ItemKeyframes[] | null = null
  if (patch.keyframes || patch.separatedVectorProperties) {
    const kfIds = new Set<string>([
      ...Object.keys(patch.keyframes ?? {}),
      ...Object.keys(patch.separatedVectorProperties ?? {}),
    ])
    for (const id of kfIds) {
      const rawKf = patch.keyframes?.[id] ?? null
      const sep = patch.separatedVectorProperties?.[id] ?? null
      const hydrated =
        rawKf || (sep && sep.length > 0)
          ? hydrateKeyframesWithSeparated(
              rawKf ? [rawKf] : [],
              new Set([id]),
              sep && sep.length > 0 ? { [id]: [...sep] } : undefined,
            )[0] ?? null
          : null
      const prevKf = kfState.keyframesByItemId[id] ?? null
      if (!sameJsonValue(prevKf, hydrated)) {
        if (!nextKeyframes) nextKeyframes = kfState.keyframes.slice()
        const idx = nextKeyframes.findIndex((k) => k.itemId === id)
        if (hydrated) {
          if (idx >= 0) nextKeyframes[idx] = hydrated
          else nextKeyframes.push(hydrated)
        } else if (idx >= 0) {
          nextKeyframes.splice(idx, 1)
        }
      }
    }
    if (nextKeyframes) {
      useKeyframesStore.getState().setKeyframes(nextKeyframes)
      reconcileTimelineSelection()
    }
  }
  const finalKeyframes = nextKeyframes ?? kfState.keyframes

  const updateActiveComp = (extra?: { inPoint?: number | null; outPoint?: number | null }): boolean => {
    if (activeCompId === null) return true
    const comps = useCompositionsStore.getState().compositions
    const compIdx = comps.findIndex((c) => c.id === activeCompId)
    if (compIdx < 0) return false
    const prevComp = comps[compIdx]!
    const nextComp = {
      ...prevComp,
      items: finalItems,
      keyframes: finalKeyframes,
      ...(patch.compositionDurationInFrames !== undefined
        ? { durationInFrames: patch.compositionDurationInFrames }
        : {}),
      ...(extra ?? {}),
    }
    const nextComps = comps.slice()
    nextComps[compIdx] = nextComp
    useCompositionsStore.setState({
      compositions: nextComps,
      compositionById: { ...useCompositionsStore.getState().compositionById, [activeCompId]: nextComp },
    })
    return true
  }

  if (activeCompId !== null && (nextItems || nextKeyframes || patch.compositionDurationInFrames !== undefined)) {
    if (!updateActiveComp()) return null
  }

  let sanitizedInOut: { inPoint: number | null; outPoint: number | null } | null = null
  if (timingChanged) {
    const m = useMarkersStore.getState()
    if (m.inPoint !== null || m.outPoint !== null) {
      const sanitized = sanitizeInOutPoints({
        inPoint: m.inPoint,
        outPoint: m.outPoint,
        maxFrame: getActiveInOutMaxFrame(finalItems, fps),
      })
      if (sanitized.inPoint !== m.inPoint || sanitized.outPoint !== m.outPoint) {
        m.setInOutPoints(sanitized.inPoint, sanitized.outPoint, m.autoMark)
      }
      sanitizedInOut = sanitized
      if (activeCompId !== null) updateActiveComp(sanitized)
    }
  }

  // The optimistic drag may already match the accepted patch in the UI.
  // Refresh the rollback snapshot even when no store row needed replacing.
  const canonicalKf = nextKeyframes || (patch.keyframes && delta.changes.includes('keyframes'))
    ? (uiKeyframesToCanonical21(finalKeyframes) as unknown as ItemKeyframes[])
    : undefined
  let nextDoc: CanonicalProjectDoc
  if (activeCompId === null) {
    const nextSep = patchSeparatedVectorMap(
      lastAcceptedDoc.timeline.separatedVectorProperties,
      patch.separatedVectorProperties,
    )
    const nextTimeline = {
      ...lastAcceptedDoc.timeline,
      items: finalItems,
      ...(canonicalKf ? { keyframes: canonicalKf } : {}),
    }
    if (nextSep) nextTimeline.separatedVectorProperties = nextSep
    else delete nextTimeline.separatedVectorProperties
    if (sanitizedInOut) {
      if (sanitizedInOut.inPoint !== null) nextTimeline.inPoint = sanitizedInOut.inPoint
      else delete nextTimeline.inPoint
      if (sanitizedInOut.outPoint !== null) nextTimeline.outPoint = sanitizedInOut.outPoint
      else delete nextTimeline.outPoint
    }
    nextDoc = { ...lastAcceptedDoc, revision: delta.revision, timeline: nextTimeline }
  } else {
    const prevCompsDoc = lastAcceptedDoc.timeline.compositions ?? []
    nextDoc = {
      ...lastAcceptedDoc,
      revision: delta.revision,
      timeline: {
        ...lastAcceptedDoc.timeline,
        compositions: prevCompsDoc.map((c) => {
          if (c.id !== activeCompId) return c
          const nextSep = patchSeparatedVectorMap(c.separatedVectorProperties, patch.separatedVectorProperties)
          const updated = {
            ...c,
            items: finalItems,
            ...(canonicalKf ? { keyframes: canonicalKf } : {}),
            ...(patch.compositionDurationInFrames !== undefined
              ? { durationInFrames: patch.compositionDurationInFrames }
              : {}),
            ...(sanitizedInOut ?? {}),
          }
          if (nextSep) updated.separatedVectorProperties = nextSep
          else delete updated.separatedVectorProperties
          return updated
        }),
      },
    }
  }

  let nextMeta: UiDisplayMeta
  if (currentMeta) {
    const nextItemsById = updatedById.size > 0 ? { ...currentMeta.itemsById } : currentMeta.itemsById
    for (const [id, item] of updatedById) {
      const entry: Record<string, unknown> = { ...(nextItemsById[id] ?? {}), label: item.label }
      if ('transcriptCaptions' in item && item.transcriptCaptions) {
        entry.transcriptCaptions = item.transcriptCaptions
      } else {
        delete entry.transcriptCaptions
      }
      if (item.type === 'audio') {
        if (item.sourceDuration !== undefined) entry.sourceDuration = item.sourceDuration
        else delete entry.sourceDuration
      }
      nextItemsById[id] = entry as Partial<TimelineItem>
    }
    const nextSep = patchSeparatedVectorMap(
      currentMeta.separatedVectorPropertiesByItemId,
      patch.separatedVectorProperties,
    )
    nextMeta = {
      ...currentMeta,
      itemsById: nextItemsById,
      separatedVectorPropertiesByItemId: nextSep ?? {},
      ...(sanitizedInOut ? { inPoint: sanitizedInOut.inPoint, outPoint: sanitizedInOut.outPoint } : {}),
    }
  } else {
    nextMeta = captureUiDisplayMeta()
  }

  return { doc: nextDoc, displayMeta: nextMeta }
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
      const names = new Set(
        entries
          .filter((e) => e.kind === 'file' && isConflictJournalFileName(e.name, journalPath))
          .map((e) => e.name),
      )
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
        return entries
          .filter((e) => e.kind === 'file' && isConflictJournalFileName(e.name, journalPath) && !before.names.has(e.name))
          .map((e) => joinJournalSiblingPath(journalPath, e.name))
      }
    } catch {}
    return []
  }
  try {
    const afterBackup = (await window.editorHost?.session?.checkJournal(journalPath))?.divergentBackupPath ?? null
    if (afterBackup && afterBackup !== before.backupPath) return [afterBackup]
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
    console.warn('[useSessionStore] worker recovery timed out; journal preserved on disk:', event.recoveryWarning ?? 'recovery timeout')
    toast.warning(i18n.t('editor.recovery.workerFallback'))
    return
  }
  if (event.fallback) {
    console.warn('[useSessionStore] worker recovery fell back to saved project:', event.recoveryWarning ?? 'journal replay failed', event.quarantinedJournalPath ?? '')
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
  if (explicitBaseRevision !== undefined || !commandNeedsProjectedSnapshot(command)) return null
  const hasUnprojectedAuthoritative = runtime.projectedAuthoritativeSeq < runtime.authoritativeAppliedSeq
  if (runtime.pendingAuthoritativeCommands === 0 && !hasUnprojectedAuthoritative) return null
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
  if (guard && (guard.hadUnprojectedAuthoritativeAtEnqueue || runtime.authoritativeAppliedSeq !== guard.queuedAuthSeq)) {
    // Keep the stale snapshot's reference revision immutable even if an earlier rejected sibling
    // already resynced `lastProjectedRevision` / `projectedAuthoritativeSeq` (0 when queued before
    // `openWithJournal` resolved, since authoritative Rust revisions are always >= 1).
    return guard.queuedProjectedRev ?? 0
  }
  return runtime.lastAcceptedRevision ?? undefined
}
