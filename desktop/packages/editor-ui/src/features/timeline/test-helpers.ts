import type { EditorCommand, HostBridge, SessionBridge, SessionDelta } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { MediaMetadata } from '@/types/storage'
import type { AudioItem, TextItem, TimelineItem, TimelineTrack, VideoItem } from '@/types/timeline'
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

type TimelineTrackOverrides = Partial<TimelineTrack>

export function makeTimelineTrack(overrides: TimelineTrackOverrides = {}): TimelineTrack {
  const order = overrides.order ?? 0
  const name = overrides.name ?? (overrides.kind === 'audio' ? `A${order + 1}` : `V${order + 1}`)
  return {
    id: 'track-v1',
    name,
    order,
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

export function makeTimelineTextItem(overrides: Partial<TextItem> = {}): TextItem {
  return {
    id: 'text-1',
    type: 'text',
    trackId: 'track-v1',
    from: 0,
    durationInFrames: 60,
    label: 'Title',
    text: 'Hello',
    color: '#ffffff',
    ...overrides,
  }
}

export function makeTimelineMedia(overrides: Partial<MediaMetadata> = {}): MediaMetadata {
  const id = overrides.id ?? 'media-1'
  return {
    id,
    storageType: 'workspace',
    fileName: `${id}.mp4`,
    fileSize: 1024,
    mimeType: 'video/mp4',
    duration: 10,
    width: 1920,
    height: 1080,
    fps: 30,
    codec: 'h264',
    bitrate: 5_000_000,
    tags: [],
    createdAt: 1,
    updatedAt: 1,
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

  const applySingleCommand = (doc: CanonicalProjectDoc, cmd: EditorCommand): CanonicalProjectDoc => {
    let after = doc
    const compKey = 'composition_id' in cmd ? (cmd.composition_id ?? '__root__') : '__root__'
    const getScope = () =>
      (compKey === '__root__'
        ? after.timeline
        : after.timeline.compositions?.find((c) => c.id === compKey)) as
        | Record<string, unknown>
        | undefined

    if (cmd.op === 'batch') {
      for (const sub of cmd.commands) {
        after = applySingleCommand(after, sub)
      }
      return after
    }
    if (cmd.op === 'setTracks') {
      const scope = getScope()
      if (scope) {
        const parsed = JSON.parse(cmd.tracks_json) as Array<Record<string, unknown>>
        scope.tracks = parsed
        if (cmd.prune_orphans) {
          const surviving = new Set(parsed.map((t) => String(t.id)))
          const items = (scope.items as Array<Record<string, unknown>> | undefined) ?? []
          const removedIds = new Set(
            items.filter((i) => !surviving.has(String(i.trackId))).map((i) => String(i.id)),
          )
          scope.items = items.filter((i) => surviving.has(String(i.trackId)))
          if (removedIds.size > 0) {
            scope.transitions = ((scope.transitions as Array<Record<string, unknown>> | undefined) ?? []).filter(
              (tr) => !removedIds.has(String(tr.leftClipId)) && !removedIds.has(String(tr.rightClipId)),
            )
            scope.keyframes = ((scope.keyframes as Array<Record<string, unknown>> | undefined) ?? []).filter(
              (kf) => !removedIds.has(String(kf.itemId)),
            )
          }
        }
      }
    } else if (cmd.op === 'updateTrack') {
      const scope = getScope()
      const tracks = (scope?.tracks as Array<Record<string, unknown>> | undefined) ?? []
      const tr = tracks.find((t) => t.id === cmd.id)
      if (tr) {
        if (cmd.order != null) tr.order = cmd.order
        if (cmd.visible != null) tr.visible = cmd.visible
        if (cmd.solo != null) tr.solo = cmd.solo
        if (cmd.muted != null) tr.muted = cmd.muted
        if (cmd.volume != null) tr.volume = cmd.volume
        if (cmd.locked != null) tr.locked = cmd.locked
        if (cmd.sync_locked != null) tr.syncLock = cmd.sync_locked
      }
    } else if (cmd.op === 'insertItems') {
      const scope = getScope()
      if (scope) {
        const incoming = JSON.parse(cmd.items_json) as Array<Record<string, unknown>>
        const items = ((scope.items as Array<Record<string, unknown>> | undefined) ??= [])
        const seen = new Set<string>()
        for (const item of incoming) {
          const id = String(item.id)
          if (!id || seen.has(id) || items.some((existing) => String(existing.id) === id)) {
            throw new Error(`insertItems refused duplicate or existing item id ${id}`)
          }
          seen.add(id)
        }
        for (const item of incoming) {
          items.push(item)
        }
      }
    } else if (cmd.op === 'setMarkers') {
      const scope = getScope()
      if (scope) {
        const sorted = [...cmd.markers].sort(
          (a, b) => a.frame - b.frame || a.id.localeCompare(b.id),
        )
        if (sorted.length > 0) {
          scope.markers = sorted
        } else {
          delete scope.markers
        }
      }
    } else if (cmd.op === 'patchItems') {
      const scope = getScope()
      if (scope) {
        const patches = JSON.parse(cmd.patches_json) as Array<Record<string, unknown>>
        const items = ((scope.items as Array<Record<string, unknown>> | undefined) ??= [])
        for (const patch of patches) {
          const id = String(patch.id)
          const idx = items.findIndex((existing) => String(existing.id) === id)
          if (idx < 0) continue
          const merged: Record<string, unknown> = { ...items[idx] }
          if (
            patch.metadataPatch &&
            typeof patch.metadataPatch === 'object' &&
            !Array.isArray(patch.metadataPatch)
          ) {
            const existingMeta =
              merged.metadata && typeof merged.metadata === 'object' && !Array.isArray(merged.metadata)
                ? { ...(merged.metadata as Record<string, unknown>) }
                : {}
            for (const [mk, mv] of Object.entries(patch.metadataPatch as Record<string, unknown>)) {
              if (mv === null || mv === undefined) {
                delete existingMeta[mk]
              } else {
                existingMeta[mk] = mv
              }
            }
            if (Object.keys(existingMeta).length > 0) {
              merged.metadata = existingMeta
            } else {
              delete merged.metadata
            }
          }
          for (const [key, value] of Object.entries(patch)) {
            if (key === 'id' || key === 'type' || key === 'metadataPatch' || key === 'extrusion') {
              continue
            }
            if (value === null || value === undefined) {
              delete merged[key]
            } else {
              merged[key] = value
            }
          }
          items[idx] = merged
        }
      }
    } else if (cmd.op === 'removeItems' || cmd.op === 'removeItem') {
      const scope = getScope()
      if (scope) {
        const dropSet = new Set(cmd.op === 'removeItems' ? cmd.item_ids : [cmd.item_id])
        scope.items = ((scope.items as Array<Record<string, unknown>> | undefined) ?? []).filter(
          (i) => !dropSet.has(String(i.id)),
        )
        scope.transitions = ((scope.transitions as Array<Record<string, unknown>> | undefined) ?? []).filter(
          (tr) => !dropSet.has(String(tr.leftClipId)) && !dropSet.has(String(tr.rightClipId)),
        )
        scope.keyframes = ((scope.keyframes as Array<Record<string, unknown>> | undefined) ?? []).filter(
          (kf) => !dropSet.has(String(kf.itemId)),
        )
      }
    } else if (cmd.op === 'moveItem' || cmd.op === 'moveItems') {
      const scope = getScope()
      if (scope) {
        const items = (scope.items as Array<Record<string, unknown>> | undefined) ?? []
        const moves =
          cmd.op === 'moveItem'
            ? [{ item_id: cmd.item_id, new_from: cmd.new_from, new_track_id: cmd.new_track_id }]
            : cmd.moves
        const movedIds = new Set<string>()
        for (const m of moves) {
          const item = items.find((i) => i.id === m.item_id)
          if (item) {
            item.from = m.new_from
            if (m.new_track_id != null) item.trackId = m.new_track_id
            movedIds.add(m.item_id)
          }
        }
        const transitions = (scope.transitions as Array<Record<string, unknown>> | undefined) ?? []
        for (const tr of transitions) {
          if (movedIds.has(String(tr.leftClipId)) && movedIds.has(String(tr.rightClipId))) {
            const left = items.find((i) => i.id === tr.leftClipId)
            const right = items.find((i) => i.id === tr.rightClipId)
            if (left && right && left.trackId === right.trackId) {
              tr.trackId = left.trackId
            }
          }
        }
      }
    } else if (cmd.op === 'duplicateItems') {
      const scope = getScope()
      if (scope) {
        const items = ((scope.items as Array<Record<string, unknown>> | undefined) ??= [])
        const oldToNew = new Map(cmd.copies.map((c) => [c.source_id, c.new_id]))
        const newTrackByOld = new Map(cmd.copies.map((c) => [c.source_id, c.new_track_id]))
        for (const copy of cmd.copies) {
          const src = items.find((i) => i.id === copy.source_id)
          if (!src) continue
          const cloned = structuredClone(src)
          cloned.id = copy.new_id
          cloned.from = copy.new_from
          cloned.trackId = copy.new_track_id
          cloned.originId = copy.new_origin_id ?? copy.new_id
          if (copy.new_linked_group_id != null) cloned.linkedGroupId = copy.new_linked_group_id
          else delete cloned.linkedGroupId
          const parent = cloned.transformParent as { parentItemId?: string } | undefined
          if (parent?.parentItemId && oldToNew.has(parent.parentItemId)) {
            cloned.transformParent = { ...parent, parentItemId: oldToNew.get(parent.parentItemId) }
          }
          items.push(cloned)
        }
        if (cmd.copy_transitions !== false) {
          const transitions = ((scope.transitions as Array<Record<string, unknown>> | undefined) ??= [])
          const added: Array<Record<string, unknown>> = []
          for (const tr of transitions) {
            const nl = oldToNew.get(String(tr.leftClipId))
            const nr = oldToNew.get(String(tr.rightClipId))
            const lt = newTrackByOld.get(String(tr.leftClipId))
            const rt = newTrackByOld.get(String(tr.rightClipId))
            if (nl && nr && lt && lt === rt) {
              added.push({ ...structuredClone(tr), id: `${String(tr.id)}-dup-${nl}`, leftClipId: nl, rightClipId: nr, trackId: lt })
            }
          }
          transitions.push(...added)
        }
        if (cmd.copy_keyframes !== false) {
          const kfs = ((scope.keyframes as Array<Record<string, unknown>> | undefined) ??= [])
          for (const copy of cmd.copies) {
            const srcKf = kfs.find((k) => k.itemId === copy.source_id)
            if (srcKf) {
              kfs.push({ ...structuredClone(srcKf), itemId: copy.new_id })
            }
          }
        }
      }
    } else if (cmd.op === 'addTransition') {
      const scope = getScope()
      if (scope) {
        const transitions = ((scope.transitions as Array<Record<string, unknown>> | undefined) ??= [])
        transitions.push({
          ...cmd.transition,
          ...(cmd.transition.bezierPoints
            ? {
                bezierPoints: {
                  x1: cmd.transition.bezierPoints[0],
                  y1: cmd.transition.bezierPoints[1],
                  x2: cmd.transition.bezierPoints[2],
                  y2: cmd.transition.bezierPoints[3],
                },
              }
            : {}),
        })
      }
    } else if (cmd.op === 'updateTransition') {
      const scope = getScope()
      const transitions = (scope?.transitions as Array<Record<string, unknown>> | undefined) ?? []
      const tr = transitions.find((t) => t.id === cmd.transition_id)
      if (tr) {
        if (cmd.duration_in_frames != null) tr.durationInFrames = cmd.duration_in_frames
        if (cmd.presentation != null) tr.presentation = cmd.presentation
        if (cmd.direction !== undefined) tr.direction = cmd.direction ?? undefined
        if (cmd.timing != null) tr.timing = cmd.timing
        if (cmd.alignment != null) tr.alignment = cmd.alignment
        if (cmd.bezier_points !== undefined) {
          tr.bezierPoints = cmd.bezier_points
            ? {
                x1: cmd.bezier_points[0],
                y1: cmd.bezier_points[1],
                x2: cmd.bezier_points[2],
                y2: cmd.bezier_points[3],
              }
            : undefined
        }
        if (cmd.properties != null) tr.properties = cmd.properties
      }
    } else if (cmd.op === 'removeTransition') {
      const scope = getScope()
      if (scope) {
        scope.transitions = ((scope.transitions as Array<Record<string, unknown>> | undefined) ?? []).filter(
          (t) => t.id !== cmd.transition_id,
        )
      }
    } else if (cmd.op === 'upsertComposition') {
      const parsed = JSON.parse(cmd.composition_json) as Record<string, unknown>
      const comps = ((after.timeline.compositions as unknown as Array<Record<string, unknown>> | undefined) ??= [])
      const idx = comps.findIndex((c) => c.id === parsed.id)
      if (idx >= 0) comps[idx] = parsed
      else comps.push(parsed)
    } else if (cmd.op === 'updateComposition') {
      const comp = after.timeline.compositions?.find((c) => c.id === cmd.id) as
        | Record<string, unknown>
        | undefined
      if (comp) {
        if (cmd.fps != null) {
          const prevCompFps = typeof comp.fps === 'number' && comp.fps > 0 ? comp.fps : undefined
          if (
            cmd.duration_in_frames == null &&
            prevCompFps !== undefined &&
            typeof comp.durationInFrames === 'number' &&
            Math.abs(cmd.fps - prevCompFps) > 1e-6
          ) {
            comp.durationInFrames = Math.max(
              1,
              Math.round((comp.durationInFrames * cmd.fps) / prevCompFps),
            )
          }
          comp.fps = cmd.fps
        }
        if (cmd.duration_in_frames != null) comp.durationInFrames = cmd.duration_in_frames
        if (cmd.width != null) comp.width = cmd.width
        if (cmd.height != null) comp.height = cmd.height
        if (cmd.background !== undefined) {
          comp.backgroundColor = cmd.background
            ? `#${cmd.background.map((v) => v.toString(16).padStart(2, '0')).join('')}`
            : undefined
        }
      }
    } else if (cmd.op === 'setItemEnabled') {
      const scope = getScope()
      const items = (scope?.items as Array<Record<string, unknown>> | undefined) ?? []
      const item = items.find((i) => i.id === cmd.item_id)
      if (item) {
        if (cmd.enabled) delete item.enabled
        else item.enabled = false
      }
    } else if (cmd.op === 'deleteComposition') {
      after.timeline.compositions = (after.timeline.compositions ?? []).filter(
        (c) => c.id !== cmd.id,
      )
    } else if (cmd.op === 'setAudioBusState') {
      if (cmd.master_bus_db != null) after.timeline.masterBusDb = cmd.master_bus_db
      if (cmd.bus_audio_eq_json !== undefined) {
        const parsedEq = cmd.bus_audio_eq_json ? JSON.parse(cmd.bus_audio_eq_json) : null
        const scope = getScope()
        if (scope) scope.busAudioEq = parsedEq
      }
    } else if (cmd.op === 'setItemKeyframes') {
      const scope = getScope()
      if (scope) {
        const kfs = ((scope.keyframes as Array<Record<string, unknown>> | undefined) ??= [])
        const idx = kfs.findIndex((k) => k.itemId === cmd.item_id)
        if (cmd.keyframes_json == null) {
          if (idx >= 0) kfs.splice(idx, 1)
        } else {
          const parsed = JSON.parse(cmd.keyframes_json) as Record<string, unknown>
          if (idx >= 0) kfs[idx] = parsed
          else kfs.push(parsed)
        }
      }
    } else if (cmd.op === 'setItemEffects') {
      const list = (compKey === '__root__'
        ? after.timeline.items
        : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as
        | Array<Record<string, unknown>>
        | undefined
      const target = list?.find((item) => item.id === cmd.item_id)
      if (target) {
        const parsed = JSON.parse(cmd.effects_json) as unknown[]
        target.effects = parsed.length > 0 ? parsed : undefined
      }
    } else if (cmd.op === 'removeEffect') {
      const list = (compKey === '__root__'
        ? after.timeline.items
        : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as
        | Array<Record<string, unknown>>
        | undefined
      const target = list?.find((item) => item.id === cmd.item_id)
      if (target) {
        const prev = (target.effects as Array<{ id: string }> | undefined) ?? []
        const next = prev.filter((e) => e.id !== cmd.effect_id)
        target.effects = next.length > 0 ? next : undefined
      }
    } else if (cmd.op === 'setEffectEnabled') {
      const list = (compKey === '__root__'
        ? after.timeline.items
        : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as
        | Array<Record<string, unknown>>
        | undefined
      const target = list?.find((item) => item.id === cmd.item_id)
      if (target) {
        const prev = (target.effects as Array<{ id: string; enabled: boolean }> | undefined) ?? []
        target.effects = prev.map((e) =>
          e.id === cmd.effect_id ? { ...e, enabled: cmd.enabled } : e,
        )
      }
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
    } else if (cmd.op === 'setMotionBlur') {
      const list = (compKey === '__root__'
        ? after.timeline.items
        : after.timeline.compositions?.find((c) => c.id === compKey)?.items) as
        | Array<Record<string, unknown>>
        | undefined
      const target = list?.find((item) => item.id === cmd.item_id)
      if (target && target.type === 'video') {
        if (cmd.motion_blur === null || cmd.motion_blur === undefined) {
          delete target.motionBlur
        } else {
          target.motionBlur = { ...cmd.motion_blur }
        }
      }
    } else if (cmd.op === 'setProjectMetadata') {
      after.metadata = {
        ...after.metadata,
        ...(cmd.width != null ? { width: cmd.width } : {}),
        ...(cmd.height != null ? { height: cmd.height } : {}),
        ...(cmd.fps != null ? { fps: cmd.fps } : {}),
        ...(cmd.background != null
          ? {
              backgroundColor: `#${cmd.background
                .map((v) => v.toString(16).padStart(2, '0'))
                .join('')}`,
            }
          : {}),
      }
      if (cmd.master_bus_db != null) after.timeline.masterBusDb = cmd.master_bus_db
    } else if (cmd.op === 'setTimelineInOut') {
      const scope = getScope()
      if (scope) {
        if (cmd.in_point != null) scope.inPoint = cmd.in_point
        else delete scope.inPoint
        if (cmd.out_point != null) scope.outPoint = cmd.out_point
        else delete scope.outPoint
        if (cmd.auto_mark != null) scope.autoMark = cmd.auto_mark
        else delete scope.autoMark
      }
    } else if (cmd.op === 'setUiMeta') {
      const scope = getScope()
      if (scope && cmd.composition_json) {
        Object.assign(scope, JSON.parse(cmd.composition_json) as Record<string, unknown>)
      }
      if (scope && cmd.items_json) {
        const items = (scope.items as Array<Record<string, unknown>> | undefined) ?? []
        for (const entry of JSON.parse(cmd.items_json) as Array<Record<string, unknown>>) {
          const target = items.find((i) => i.id === entry.id)
          if (target) Object.assign(target, entry)
        }
      }
      if (scope && cmd.tracks_json) {
        const tracks = (scope.tracks as Array<Record<string, unknown>> | undefined) ?? []
        for (const entry of JSON.parse(cmd.tracks_json) as Array<Record<string, unknown>>) {
          const target = tracks.find((t) => t.id === entry.id)
          if (target) Object.assign(target, entry)
        }
      }
      if (scope && cmd.separated_vector_properties_json) {
        const next = { ...((scope.separatedVectorProperties as Record<string, string[]>) ?? {}) }
        const patch = JSON.parse(cmd.separated_vector_properties_json) as Record<string, string[] | null>
        for (const [k, v] of Object.entries(patch)) {
          if (!v || v.length === 0) delete next[k]
          else next[k] = v
        }
        if (Object.keys(next).length > 0) scope.separatedVectorProperties = next
        else delete scope.separatedVectorProperties
      }
    }
    return after
  }

  const bridge: SessionBridge = {
    applyCommand: async (command, baseRevision) => {
      if (baseRevision !== undefined && baseRevision !== rev) {
        throw new Error(`revision conflict: expected ${baseRevision}, actual ${rev}`)
      }
      const cmd: EditorCommand = typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command
      const before = structuredClone(currentDoc)
      const compKey = 'composition_id' in cmd ? (cmd.composition_id ?? '__root__') : '__root__'
      const after = applySingleCommand(structuredClone(currentDoc), cmd)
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
    setItemExtensionOverlay: async (compositionId, itemId, key, valueJson) => {
      const scope = compositionId
        ? (currentDoc.timeline.compositions?.find((c) => c.id === compositionId) as Record<string, unknown> | undefined)
        : (currentDoc.timeline as Record<string, unknown>)
      const item = (scope?.items as Array<Record<string, unknown>> | undefined)?.find((i) => i.id === itemId)
      if (!item) throw new Error(`item \`${itemId}\` not found`)
      const parts = key.split('.')
      let cur: Record<string, unknown> = item
      for (let i = 0; i < parts.length - 1; i += 1) {
        const seg = parts[i]!
        if (!cur[seg] || typeof cur[seg] !== 'object') cur[seg] = {}
        cur = cur[seg] as Record<string, unknown>
      }
      const leaf = parts[parts.length - 1]!
      if (valueJson === null) delete cur[leaf]
      else cur[leaf] = JSON.parse(valueJson)
    },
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

/** Seed items/keyframes, install the in-memory session bridge, and record every applied command. */
export async function openRecordedTestSession(
  items: TimelineItem[],
  keyframes: ItemKeyframes[] = [],
): Promise<{ sent: EditorCommand[]; bridge: SessionBridge }> {
  useItemsStore.getState().setItems(items)
  useKeyframesStore.getState().setKeyframes(keyframes)
  installTestSessionBridge()
  const bridge = window.editorHost!.session!
  const sent: EditorCommand[] = []
  const original = bridge.applyCommand.bind(bridge)
  bridge.applyCommand = async (command, base, media) => {
    sent.push(typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command)
    return original(command, base, media)
  }
  await useSessionStore.getState().flush()
  return { sent, bridge }
}
