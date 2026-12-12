import type { EditorCommand, HostBridge, SessionBridge, SessionDelta } from '@editor/host-bridge'
import type { AudioItem, TimelineTrack, VideoItem } from '@/types/timeline'
import type { TimelineState } from './types'
import { useItemsStore } from './stores/items-store'
import { useTimelineSettingsStore } from './stores/timeline-settings-store'
import { useTransitionsStore } from './stores/transitions-store'
import { useKeyframesStore } from './stores/keyframes-store'
import { useCompositionsStore } from './stores/compositions-store'
import { useMarkersStore } from './stores/markers-store'
import { useSequencesStore } from './stores/sequences-store'
import { useCompositionNavigationStore } from './stores/composition-navigation-store'
import { useSessionStore } from './stores/session-store'
import { buildCanonicalProjectSnapshot, type CanonicalProjectDoc } from './stores/session-projection'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { setActiveCompositionId } from './stores/composition-navigation-active'
import { getActiveInOutMaxFrame } from './stores/in-out-bound'
import { sanitizeInOutPoints } from './utils/in-out-points'
import { createLayerStyle, isLayerStyleKind } from '@/types/layer-style'

type TimelineTrackOverrides = Partial<TimelineTrack> & Pick<TimelineTrack, 'id' | 'name' | 'order'>

export function makeTimelineTrack(overrides: TimelineTrackOverrides): TimelineTrack {
  return {
    height: 80,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    volume: 0,
    items: [],
    ...overrides,
  }
}

export function makeTimelineVideoItem(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    id: 'video-1',
    type: 'video',
    trackId: 'track-v1',
    from: 0,
    durationInFrames: 60,
    label: 'clip.mp4',
    src: 'blob:video',
    mediaId: 'media-1',
    sourceStart: 0,
    sourceEnd: 60,
    sourceDuration: 120,
    sourceFps: 30,
    ...overrides,
  }
}

export function makeTimelineAudioItem(overrides: Partial<AudioItem> = {}): AudioItem {
  return {
    id: 'audio-1',
    type: 'audio',
    trackId: 'track-a1',
    from: 0,
    durationInFrames: 60,
    label: 'clip.wav',
    src: 'blob:audio',
    mediaId: 'media-1',
    sourceStart: 0,
    sourceEnd: 60,
    sourceDuration: 120,
    sourceFps: 30,
    ...overrides,
  }
}

export function setDefaultRootTimelineTracks() {
  useItemsStore
    .getState()
    .setTracks([
      makeTimelineTrack({ id: 'track-v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'track-a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
}

export function seedTimelineWithVideoAndAudioTracks(itemIds: {
  firstVideoId: string
  secondVideoId: string
  audioId: string
}): void {
  setDefaultRootTimelineTracks()
  useItemsStore
    .getState()
    .setItems([
      makeTimelineVideoItem({ id: itemIds.firstVideoId }),
      makeTimelineVideoItem({ id: itemIds.secondVideoId, from: 60 }),
      makeTimelineAudioItem({ id: itemIds.audioId }),
    ])
}

export function makeTwoVideoTwoAudioTimelineTracks(height = 80): TimelineTrack[] {
  return [
    makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0, height }),
    makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: 1, height }),
    makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 2, height }),
    makeTimelineTrack({ id: 'a2', name: 'A2', kind: 'audio', order: 3, height }),
  ]
}

export function setTimelineState(partial: Partial<TimelineState>): void {
  if (partial.items !== undefined) useItemsStore.getState().setItems(partial.items)
  if (partial.tracks !== undefined) useItemsStore.getState().setTracks(partial.tracks)
  if (partial.transitions !== undefined) {
    useTransitionsStore.getState().setTransitions(partial.transitions)
  }
  if (partial.keyframes !== undefined) useKeyframesStore.getState().setKeyframes(partial.keyframes)
  if (partial.markers !== undefined) useMarkersStore.getState().setMarkers(partial.markers)
  if (partial.fps !== undefined) useTimelineSettingsStore.getState().setFps(partial.fps)
  if (partial.scrollPosition !== undefined) {
    useTimelineSettingsStore.getState().setScrollPosition(partial.scrollPosition)
  }
  if (partial.snapEnabled !== undefined) {
    useTimelineSettingsStore.getState().setSnapEnabled(partial.snapEnabled)
  }
  if (partial.audioSkimmingEnabled !== undefined) {
    useTimelineSettingsStore.getState().setAudioSkimmingEnabled(partial.audioSkimmingEnabled)
  }
  if (partial.isDirty !== undefined) useTimelineSettingsStore.getState().setIsDirty(partial.isDirty)

  const touchesInOutOrBounds =
    partial.inPoint !== undefined ||
    partial.outPoint !== undefined ||
    partial.items !== undefined ||
    partial.fps !== undefined
  if (!touchesInOutOrBounds) return

  const markersState = useMarkersStore.getState()
  const sanitizedInOutPoints = sanitizeInOutPoints({
    inPoint: partial.inPoint !== undefined ? (partial.inPoint ?? null) : markersState.inPoint,
    outPoint: partial.outPoint !== undefined ? (partial.outPoint ?? null) : markersState.outPoint,
    maxFrame: getActiveInOutMaxFrame(
      useItemsStore.getState().items,
      useTimelineSettingsStore.getState().fps,
    ),
  })

  useMarkersStore.getState().setInPoint(sanitizedInOutPoints.inPoint)
  useMarkersStore.getState().setOutPoint(sanitizedInOutPoints.outPoint)
}

export function resetTimelineItemsTestState() {
  useTimelineSettingsStore.setState({ fps: 30 })
  useItemsStore.getState().setItems([])
  useItemsStore.getState().setTracks([])
}

export function resetTimelineCompositionTestState() {
  useItemsStore.getState().setTracks([])
  useItemsStore.getState().setItems([])
  useTransitionsStore.getState().setTransitions([])
  useKeyframesStore.getState().setKeyframes([])
  useCompositionsStore.getState().setCompositions([])
  useMarkersStore.getState().setMarkers([])
  useMarkersStore.getState().setInOutPoints(null, null)
  useSequencesStore.getState().reset()
  useCompositionNavigationStore.setState({
    breadcrumbs: [{ compositionId: null, label: 'Main Timeline' }],
    activeCompositionId: null,
    stashStack: [],
    mainHolder: null,
  })
  setActiveCompositionId(null)
  useSessionStore.getState().clearHistory()
}

type TestSessionOp =
  | { op: 'upsert'; in: string; value: Record<string, unknown>; composition?: string }
  | { op: 'remove'; in: string; id: string; composition?: string }
  | { op: 'set'; key: 'metadata' | 'tracks' | 'masterBusDb' | 'busAudioEq'; value: unknown }

function applyTestPatch(doc: CanonicalProjectDoc, patchJson: string): CanonicalProjectDoc {
  const next = structuredClone(doc)
  const parsed = JSON.parse(patchJson) as { ops: TestSessionOp[] }
  for (const op of parsed.ops) {
    if (op.op === 'set') {
      if (op.key === 'metadata') next.metadata = op.value as CanonicalProjectDoc['metadata']
      else if (op.key === 'tracks') next.timeline.tracks = op.value as TimelineTrack[]
      else if (op.key === 'masterBusDb') next.timeline.masterBusDb = op.value as number
      else if (op.key === 'busAudioEq') next.timeline.busAudioEq = op.value as CanonicalProjectDoc['timeline']['busAudioEq']
      continue
    }
    const targetTimeline = op.composition
      ? next.timeline.compositions?.find((c) => c.id === op.composition)
      : next.timeline
    if (!targetTimeline) continue
    const list = ((targetTimeline as Record<string, unknown>)[op.in] ??= []) as Array<Record<string, unknown>>
    const idKey = op.in === 'keyframes' ? 'itemId' : 'id'
    if (op.op === 'upsert') {
      const id = String(op.value[idKey])
      const idx = list.findIndex((entry) => String(entry[idKey]) === id)
      if (idx >= 0) list[idx] = op.value
      else list.push(op.value)
    } else if (op.op === 'remove') {
      const idx = list.findIndex((entry) => String(entry[idKey]) === op.id)
      if (idx >= 0) list.splice(idx, 1)
    }
  }
  return next
}

/**
 * Install an in-memory test `SessionBridge` on `window.editorHost` so Vitest specs can verify
 * `useSessionStore` command dispatch, undo, redo, and projection without Electron IPC.
 */
export function installTestSessionBridge(): { syncCurrentDoc: () => void } {
  if (!useProjectStore.getState().currentProject) {
    useProjectStore.getState().setCurrentProject({
      id: 'test-project',
      name: 'Test Project',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30 },
    })
  }
  let currentDoc: CanonicalProjectDoc = buildCanonicalProjectSnapshot() ?? {
    schemaVersion: '2.1',
    id: 'test-project',
    name: 'Test Project',
    metadata: { width: 1920, height: 1080, fps: 30 },
    timeline: { tracks: [], items: [] },
  }
  let rev = 1
  const undoPairs: Array<{ comp: string; before: CanonicalProjectDoc; after: CanonicalProjectDoc }> = []
  const redoPairs: Array<{ comp: string; before: CanonicalProjectDoc; after: CanonicalProjectDoc }> = []
  const listeners = new Set<(delta: SessionDelta) => void>()

  const bridge: SessionBridge = {
    applyCommand: async (command) => {
      const cmd: EditorCommand = typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command
      const before = structuredClone(currentDoc)
      let after = structuredClone(currentDoc)
      const compKey = 'composition_id' in cmd ? (cmd.composition_id ?? '__root__') : '__root__'
      if (cmd.op === 'applyJsonPatch') {
        after = applyTestPatch(currentDoc, cmd.patch_json)
      } else if (cmd.op === 'setTransform') {
        const list = (compKey === '__root__'
          ? after.timeline.items
          : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as Array<Record<string, unknown>> | undefined
        const target = list?.find((item) => item.id === cmd.item_id)
        if (target) {
          target.transform = { ...(target.transform as Record<string, unknown> | undefined), ...cmd.transform }
        }
      } else if (cmd.op === 'addLayerStyle' || cmd.op === 'removeLayerStyle') {
        // Mirrors Rust `commands/effects.rs`: append at `with_defaults`, or drop by id.
        const list = (compKey === '__root__'
          ? after.timeline.items
          : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as Array<Record<string, unknown>> | undefined
        const target = list?.find((item) => item.id === cmd.item_id)
        if (target) {
          const styles = (target.layerStyles as Array<{ id: string }> | undefined) ?? []
          const next =
            cmd.op === 'addLayerStyle' && isLayerStyleKind(cmd.kind)
              ? [...styles, createLayerStyle(cmd.style_id, cmd.kind)]
              : styles.filter((style) => style.id !== cmd.style_id)
          target.layerStyles = next.length > 0 ? next : undefined
        }
      } else if (cmd.op === 'setSpeedCurve') {
        const list = (compKey === '__root__'
          ? after.timeline.items
          : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as
          | Array<Record<string, unknown>>
          | undefined
        const target = list?.find((item) => item.id === cmd.item_id)
        if (target && target.type === 'video') {
          if (cmd.keys === null || cmd.keys === undefined) {
            delete target.speedCurve
            delete target.sourceFrameOffset
          } else {
            target.speedCurve = { keys: cmd.keys }
            target.embeddedAudioMuted = true
          }
        }
      } else if (cmd.op === 'setTimeRemap') {
        // Mirrors Rust `commands/composition.rs` + `timeline/precomp.rs::natural_time_seconds`.
        const targetTimeline =
          compKey === '__root__'
            ? after.timeline
            : after.timeline.compositions?.find((c) => c.id === compKey)
        const list = targetTimeline?.items as Array<Record<string, unknown>> | undefined
        const target = list?.find((item) => item.id === cmd.item_id)
        if (target && target.type === 'composition') {
          const nestedComp = after.timeline.compositions?.find((c) => c.id === target.compositionId)
          if (cmd.enabled) {
            const compFps = nestedComp?.fps ?? 0
            const compDur = nestedComp?.durationInFrames ?? 0
            const maxSec =
              compDur > 1 && Number.isFinite(compFps) && compFps > 0 ? (compDur - 1) / compFps : Number.POSITIVE_INFINITY
            if (cmd.seconds != null) {
              target.timeRemap = Math.min(maxSec, Math.max(0, cmd.seconds))
            } else if (nestedComp && compDur > 0 && Number.isFinite(compFps) && compFps > 0) {
              const sceneFps =
                compKey === '__root__'
                  ? after.metadata.fps
                  : (after.timeline.compositions?.find((c) => c.id === compKey)?.fps ?? after.metadata.fps)
              const from = Number(target.from ?? 0)
              const duration = Number(target.durationInFrames ?? 0)
              const lastLayerFrame = from + Math.max(0, duration - 1)
              const clampedFrame = Math.min(lastLayerFrame, Math.max(from, cmd.frame ?? from))
              const relative = clampedFrame - from
              const sourceStart = Number(target.sourceStart ?? 0)
              const speed = Number(target.speed ?? 1)
              const sourceFps = typeof target.sourceFps === 'number' ? target.sourceFps : compFps
              const natural = sourceStart + Math.round((relative * speed * sourceFps) / sceneFps)
              const lastNested = Math.max(0, compDur - 1)
              target.timeRemap = Math.min(lastNested, Math.max(0, natural)) / compFps
            } else {
              target.timeRemap = 0
            }
          } else {
            delete target.timeRemap
            const kfs = (targetTimeline as Record<string, unknown> | undefined)?.keyframes as
              | Array<Record<string, unknown>>
              | undefined
            if (kfs) {
              const idx = kfs.findIndex((entry) => entry.itemId === cmd.item_id)
              if (idx >= 0) {
                const entry = kfs[idx]!
                const lanes = ((entry.lanes as Array<{ property: string }> | undefined) ?? []).filter(
                  (l) => l.property !== 'timeRemap',
                )
                entry.lanes = lanes
                const links = (entry.links as unknown[] | undefined) ?? []
                const expressions = (entry.expressions as unknown[] | undefined) ?? []
                if (lanes.length === 0 && links.length === 0 && expressions.length === 0) {
                  kfs.splice(idx, 1)
                }
              }
            }
          }
        }
      } else if (cmd.op === 'setProjectMetadata') {
        after.metadata = {
          ...after.metadata,
          ...(cmd.width != null ? { width: cmd.width } : {}),
          ...(cmd.height != null ? { height: cmd.height } : {}),
          ...(cmd.fps != null ? { fps: cmd.fps } : {}),
        }
      }
      currentDoc = after
      undoPairs.push({ comp: compKey, before, after })
      redoPairs.length = 0
      rev += 1
      const delta: SessionDelta = {
        revision: rev,
        command: cmd.op,
        compositionId: compKey === '__root__' ? null : compKey,
        changes: ['items'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
      for (const l of listeners) l(delta)
      return delta
    },
    undo: async (compositionId) => {
      const key = compositionId ?? '__root__'
      const idx = undoPairs.findLastIndex((p) => p.comp === key)
      if (idx < 0) throw new Error('nothing to undo')
      const [pair] = undoPairs.splice(idx, 1)
      currentDoc = structuredClone(pair!.before)
      redoPairs.push(pair!)
      rev += 1
      return {
        revision: rev,
        command: 'undo',
        compositionId: compositionId ?? null,
        changes: ['items'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    },
    redo: async (compositionId) => {
      const key = compositionId ?? '__root__'
      const idx = redoPairs.findLastIndex((p) => p.comp === key)
      if (idx < 0) throw new Error('nothing to redo')
      const [pair] = redoPairs.splice(idx, 1)
      currentDoc = structuredClone(pair!.after)
      undoPairs.push(pair!)
      rev += 1
      return {
        revision: rev,
        command: 'redo',
        compositionId: compositionId ?? null,
        changes: ['items'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    },
    revision: async () => rev,
    projectJson: async () => JSON.stringify(currentDoc),
    snapshot: async (compositionId) => {
      const key = compositionId ?? '__root__'
      return {
        revision: rev,
        projectJson: JSON.stringify(currentDoc),
        undoDepth: undoPairs.filter((p) => p.comp === key).length,
        redoDepth: redoPairs.filter((p) => p.comp === key).length,
      }
    },
    saveProject: async () => rev,
    openWithJournal: async (projectJson) => {
      currentDoc = JSON.parse(projectJson) as CanonicalProjectDoc
      return rev
    },
    checkJournal: async () => ({
      exists: false,
      recoverable: false,
      baseRevision: rev,
      entryCount: 0,
      ignoredTruncatedTail: false,
    }),
    recoverJournal: async () => rev,
    discardJournal: async () => true,
    closeSession: async () => undefined,
    onDelta: (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
  }

  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge }

  const syncCurrentDoc = () => {
    const snap = buildCanonicalProjectSnapshot()
    if (snap) {
      currentDoc = structuredClone(snap)
      useSessionStore.getState().markSessionOpened(currentDoc, rev)
    }
  }
  syncCurrentDoc()
  return { syncCurrentDoc }
}
