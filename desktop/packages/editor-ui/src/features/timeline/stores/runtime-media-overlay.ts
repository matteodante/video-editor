import type { TimelineItem, VideoItem } from '@/types/timeline'
import type { ShadowPendingClean, ShadowPiece, ShadowRemoval } from '@/types/extensions-data'
import { useItemsStore } from './items-store'
import { useCompositionsStore } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useProjectStore } from '@/features/timeline/deps/projects'

interface PendingFallbackEntry {
  keptByAttemptId: Map<string, ShadowPendingClean>
  clearedAttemptIds: Set<string>
}

interface RuntimeMediaOverlay {
  projectId: string | null
  pieceSrcByPath: Map<string, string>
  fallbackPendingByItemId: Map<string, PendingFallbackEntry>
}

const runtimeMediaOverlay: RuntimeMediaOverlay = {
  projectId: null,
  pieceSrcByPath: new Map(),
  fallbackPendingByItemId: new Map(),
}

export function resetRuntimeMediaOverlay(): void {
  runtimeMediaOverlay.projectId = null
  runtimeMediaOverlay.pieceSrcByPath.clear()
  runtimeMediaOverlay.fallbackPendingByItemId.clear()
}

export function clearRuntimeMediaOverlayForItem(itemId: string): void {
  runtimeMediaOverlay.fallbackPendingByItemId.delete(itemId)
}

function syncRuntimeMediaProject(projectId: string | null): boolean {
  if (
    runtimeMediaOverlay.projectId !== null &&
    projectId !== null &&
    runtimeMediaOverlay.projectId !== projectId
  ) {
    resetRuntimeMediaOverlay()
  }
  return (
    runtimeMediaOverlay.projectId === null ||
    projectId === null ||
    runtimeMediaOverlay.projectId === projectId
  )
}

function syncCurrentProject(): void {
  const currentProjectId = useProjectStore.getState().currentProject?.id ?? null
  syncRuntimeMediaProject(currentProjectId)
  if (currentProjectId !== null) runtimeMediaOverlay.projectId = currentProjectId
}

function pendingFallbackFor(itemId: string): PendingFallbackEntry {
  let entry = runtimeMediaOverlay.fallbackPendingByItemId.get(itemId)
  if (!entry) {
    entry = { keptByAttemptId: new Map(), clearedAttemptIds: new Set() }
    runtimeMediaOverlay.fallbackPendingByItemId.set(itemId, entry)
  }
  return entry
}

export function recordShadowPieceSource(path: string, src: string): void {
  if (!path || !src) return
  syncCurrentProject()
  runtimeMediaOverlay.pieceSrcByPath.set(path, src)
}

export function applyShadowPieceSource(path: string, src: string): void {
  if (!path || !src) return
  recordShadowPieceSource(path, src)
  const patchList = (items: TimelineItem[]): { items: TimelineItem[]; changed: boolean } => {
    let changed = false
    const next = items.map((item) => {
      if (item.type !== 'video' || !item.shadowRemoval?.pieces?.length) return item
      if (!item.shadowRemoval.pieces.some((p) => p.path === path && p.src !== src)) return item
      changed = true
      const pieces = item.shadowRemoval.pieces.map((p) => (p.path === path ? { ...p, src } : p))
      return { ...item, shadowRemoval: { ...item.shadowRemoval, pieces } } as VideoItem
    })
    return { items: next, changed }
  }
  const live = patchList(useItemsStore.getState().items)
  if (live.changed) useItemsStore.getState().setItems(live.items)
  const comps = useCompositionsStore.getState().compositions
  let compsChanged = false
  const nextComps = comps.map((c) => {
    const res = patchList(c.items)
    if (!res.changed) return c
    compsChanged = true
    return { ...c, items: res.items }
  })
  if (compsChanged) useCompositionsStore.getState().setCompositions(nextComps)
}

export function applyItemExtensionOverlayToStore(
  itemId: string,
  key: string,
  value: unknown,
): void {
  const segments = key.split('.').filter(Boolean)
  if (segments.length === 0) return
  const patchRecord = (
    target: Record<string, unknown>,
    path: readonly string[],
    val: unknown,
  ): Record<string, unknown> => {
    const [head, ...rest] = path
    if (!head) return target
    if (rest.length === 0) {
      const next = { ...target }
      if (val === null || val === undefined) delete next[head]
      else next[head] = val
      return next
    }
    const existing =
      target[head] && typeof target[head] === 'object' && !Array.isArray(target[head])
        ? (target[head] as Record<string, unknown>)
        : {}
    const updatedChild = patchRecord(existing, rest, val)
    const next = { ...target }
    if (Object.keys(updatedChild).length === 0 && (val === null || val === undefined)) {
      delete next[head]
    } else {
      next[head] = updatedChild
    }
    return next
  }
  const items = useItemsStore.getState().items
  let changed = false
  const nextItems = items.map((item) => {
    if (item.id !== itemId) return item
    changed = true
    return patchRecord(
      item as unknown as Record<string, unknown>,
      segments,
      value,
    ) as unknown as TimelineItem
  })
  if (changed) useItemsStore.getState().setItems(nextItems)
}

export function recordShadowPendingKeep(itemId: string, pending: ShadowPendingClean): void {
  syncCurrentProject()
  const entry = pendingFallbackFor(itemId)
  entry.clearedAttemptIds.delete(pending.attemptId)
  entry.keptByAttemptId.set(pending.attemptId, pending)
}

export function recordShadowPendingDrop(itemId: string, attemptId: string): void {
  syncCurrentProject()
  const entry = pendingFallbackFor(itemId)
  entry.keptByAttemptId.delete(attemptId)
  entry.clearedAttemptIds.add(attemptId)
}

useProjectStore.subscribe((state, prev) => {
  if (state.currentProject?.id !== prev.currentProject?.id) {
    resetRuntimeMediaOverlay()
  }
})

function collectLiveShadowItems(): TimelineItem[] {
  const nav = useCompositionNavigationStore.getState()
  const compositions = useCompositionsStore.getState().compositions
  const activeItems = useItemsStore.getState().items
  const items: TimelineItem[] = []
  for (const comp of compositions) {
    for (const item of comp.items) items.push(item)
  }
  if (nav.activeCompositionId !== null) {
    const activeTabId = nav.breadcrumbs[0]?.compositionId ?? null
    const rootHolder =
      activeTabId !== null
        ? (nav.mainHolder ?? nav.stashStack[0])
        : (nav.stashStack[0] ?? nav.mainHolder)
    for (const item of rootHolder?.items ?? []) items.push(item)
  }
  for (const item of activeItems) items.push(item)
  return items
}

export function captureShadowMediaOverlay(projectId: string | null): {
  shadowPieceSrcByPath?: Record<string, string>
  shadowPendingByItemId?: Record<string, ShadowPendingClean[]>
} {
  const matchesProject = syncRuntimeMediaProject(projectId)
  const pieceSrcByPath: Record<string, string> = {}
  if (matchesProject) {
    for (const [path, src] of runtimeMediaOverlay.pieceSrcByPath) {
      pieceSrcByPath[path] = src
    }
  }
  const pendingByItemId: Record<string, ShadowPendingClean[]> = {}
  for (const item of collectLiveShadowItems()) {
    if (item.type !== 'video' || !item.shadowRemoval) continue
    for (const piece of item.shadowRemoval.pieces ?? []) {
      if (piece.path && piece.src) pieceSrcByPath[piece.path] = piece.src
    }
    const pending = item.shadowRemoval.pending
    if (pending && pending.length > 0) {
      const cleared = matchesProject
        ? runtimeMediaOverlay.fallbackPendingByItemId.get(item.id)?.clearedAttemptIds
        : undefined
      const active = cleared ? pending.filter((e) => !cleared.has(e.attemptId)) : [...pending]
      if (active.length > 0) pendingByItemId[item.id] = active
    }
  }
  if (matchesProject) {
    for (const [itemId, entry] of runtimeMediaOverlay.fallbackPendingByItemId) {
      if (entry.keptByAttemptId.size === 0) continue
      const merged = new Map<string, ShadowPendingClean>()
      for (const p of pendingByItemId[itemId] ?? []) {
        if (!entry.clearedAttemptIds.has(p.attemptId)) merged.set(p.attemptId, p)
      }
      for (const p of entry.keptByAttemptId.values()) {
        if (!entry.clearedAttemptIds.has(p.attemptId)) merged.set(p.attemptId, p)
      }
      if (merged.size > 0) pendingByItemId[itemId] = Array.from(merged.values())
    }
  }
  return {
    ...(Object.keys(pieceSrcByPath).length > 0 ? { shadowPieceSrcByPath: pieceSrcByPath } : {}),
    ...(Object.keys(pendingByItemId).length > 0 ? { shadowPendingByItemId: pendingByItemId } : {}),
  }
}

export function createShadowOverlayProjector(
  projectId: string | null,
  displayPieceSrc?: Record<string, string>,
): (item: TimelineItem) => TimelineItem {
  const matchesProject = syncRuntimeMediaProject(projectId)
  const pieceSrcByPath = new Map<string, string>()
  if (displayPieceSrc) {
    for (const [path, src] of Object.entries(displayPieceSrc)) {
      if (path && src) pieceSrcByPath.set(path, src)
    }
  }
  for (const liveItem of collectLiveShadowItems()) {
    if (liveItem.type !== 'video' || !liveItem.shadowRemoval) continue
    for (const piece of liveItem.shadowRemoval.pieces ?? []) {
      if (piece.path && piece.src) pieceSrcByPath.set(piece.path, piece.src)
    }
  }
  if (matchesProject) {
    for (const [path, src] of runtimeMediaOverlay.pieceSrcByPath) {
      pieceSrcByPath.set(path, src)
    }
  }

  return (item: TimelineItem): TimelineItem => {
    if (item.type !== 'video' || !item.shadowRemoval) return item
    const sr = item.shadowRemoval
    const fallback = matchesProject
      ? runtimeMediaOverlay.fallbackPendingByItemId.get(item.id)
      : undefined
    let piecesChanged = false
    const rustPieces = Array.isArray(sr.pieces) ? sr.pieces : []
    const mergedPieces: ShadowPiece[] = rustPieces.map((piece) => {
      const runtimeSrc = piece.path ? pieceSrcByPath.get(piece.path) : undefined
      if (runtimeSrc && piece.src !== runtimeSrc) {
        piecesChanged = true
        return { ...piece, src: runtimeSrc }
      }
      return piece
    })
    const settledJobIds = new Set<string>()
    for (const piece of mergedPieces) {
      if (piece.jobId) settledJobIds.add(piece.jobId)
    }
    const isCleared = (entry: ShadowPendingClean): boolean =>
      Boolean(fallback?.clearedAttemptIds.has(entry.attemptId)) ||
      (entry.jobId !== undefined && settledJobIds.has(entry.jobId))
    const rustPending = Array.isArray(sr.pending) ? sr.pending : []
    const pendingByAttempt = new Map<string, ShadowPendingClean>()
    for (const entry of rustPending) {
      if (!isCleared(entry)) pendingByAttempt.set(entry.attemptId, entry)
    }
    if (fallback) {
      for (const entry of fallback.keptByAttemptId.values()) {
        if (!isCleared(entry)) pendingByAttempt.set(entry.attemptId, entry)
      }
    }
    const mergedPending = Array.from(pendingByAttempt.values())
    const pendingChanged =
      mergedPending.length !== rustPending.length ||
      mergedPending.some((entry, idx) => entry !== rustPending[idx])
    if (!piecesChanged && !pendingChanged) return item
    const nextSr: ShadowRemoval = { ...sr, pieces: mergedPieces }
    if (mergedPending.length > 0) nextSr.pending = mergedPending
    else delete nextSr.pending
    return { ...item, shadowRemoval: nextSr }
  }
}
