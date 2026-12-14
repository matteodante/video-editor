import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { VideoViewport, type ExtendedCapture, type Presented } from '@/VideoViewport'
import { useEditorExtensions } from '@/extensions'
import type { EditorCommand, HostBridge, SessionDelta, StreamInfo } from '@editor/host-bridge'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import { useRafDeferredValue } from '@/shared/hooks/use-raf-deferred-value'
import { getResolvedPlaybackFrame, usePlaybackStore } from '@/shared/state/playback'
import {
  consumeRamPreviewPauseTransition,
  startRamPreviewSession,
  usePreviewCacheStore,
} from '@/shared/state/preview-cache'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useSelectionStore } from '@/shared/state/selection'
import { resolveCornerPinTargetRect, withCornerPinReferenceSize } from '@/features/preview/deps/composition-runtime'
import { GizmoOverlay } from '@/features/preview/components/gizmo-overlay'
import { MaskEditorContainer } from '@/features/preview/components/mask-editor-container'
import { CornerPinContainer } from '@/features/preview/components/corner-pin-container'
import { PowerWindowOverlayContainer } from '@/features/preview/components/power-window-overlay'
import { SpatialEffectPointOverlayContainer } from '@/features/preview/components/spatial-effect-point-overlay'
import { TextPathOverlayContainer } from '@/features/preview/components/text-path-overlay'
import { VfxOverlaysContainer } from '@/features/preview/components/vfx-overlays-container'
import { useTransformStableItemsSnapshot } from '@/features/preview/hooks/use-transform-stable-items-snapshot'
import { usePreviewViewModel } from '@/features/preview/hooks/use-preview-view-model'
import { mergeLiveItemPreview } from '@/features/preview/hooks/use-preview-composition-model'
import { useGizmoStore } from '@/features/preview/stores/gizmo-store'
import { useCornerPinStore } from '@/features/preview/stores/corner-pin-store'
import { useMaskEditorStore } from '@/features/preview/stores/mask-editor-store'
import { usePowerWindowEditorStore } from '@/features/preview/stores/power-window-editor-store'
import { useSpatialEffectEditorStore } from '@/features/preview/stores/spatial-effect-editor-store'
import { resolveGizmoWorldPreviewAsLocal } from '@/features/preview/utils/gizmo-world-preview'
import {
  buildMinimalSessionPatch,
  buildTimelineFromStores,
  refusedItemId,
  uiKeyframesToCanonical21,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
  useMarkersStore,
  useSessionStore,
  useTimelineSettingsStore,
  useTransitionsStore,
  type CanonicalProjectDoc,
} from '@/features/preview/deps/timeline-store'
import { useProjectStore } from '@/features/preview/deps/projects-contract'
import { useHdrCapabilities, useSettingsStore } from '@/features/preview/deps/settings'
import { useMediaLibraryStore } from '@/features/preview/deps/media-library'
import { proxyService } from '@/features/preview/deps/media-library-contract'
import { materializeVirtualTranscriptCaptionsOnTimeline } from '@/features/preview/deps/caption-items'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { createLogger } from '@/shared/logging/logger'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { AlertTriangle, Link2Off } from 'lucide-react'
import { Button } from '@/components/ui/button'
import type { TimelineItem } from '@/types/timeline'

export interface VideoPreviewProps {
  project: {
    width: number
    height: number
    backgroundColor?: string
  }
  containerSize: {
    width: number
    height: number
  }
  suspendOverlay?: boolean
  suppress3dOverlays?: boolean
  chrome?: 'edit' | 'color'
}

const previewLogger = createLogger('VideoPreview')

interface LegacyGateBridge {
  open(
    text: string,
    revision: number,
    width: number,
    height: number,
    devicePixelRatio: number,
    quality?: number,
  ): Promise<StreamInfo & { generation: number }>
  record(kind: string, value: unknown): void
  log(line: string): void
}

declare global {
  interface Window {
    editorHost?: HostBridge
    m3Gate?: LegacyGateBridge
  }
}

type Overlay = NonNullable<VideoPreviewProps['chrome']>

const now = () => performance.timeOrigin + performance.now()

const LIVE_KEYS = new Set(['x', 'y', 'width', 'height', 'anchorX', 'anchorY', 'rotation', 'opacity', 'cornerRadius'])

const VIEW_ONLY = ['currentFrame', 'zoomLevel', 'scrollPosition'] as const

const MAX_OPEN_RETRIES = 5

export function resolveVideoPreviewSeekFrame(
  playback: Pick<
    ReturnType<typeof usePlaybackStore.getState>,
    'currentFrame' | 'currentFrameEpoch' | 'previewFrame' | 'previewFrameEpoch' | 'isPlaying'
  >,
): number {
  return getResolvedPlaybackFrame({
    ...playback,
    displayedFrame: null,
  })
}

export function buildVideoPreviewDocument(
  caches?: {
    itemCache: Map<string, { source: TimelineItem; override: unknown; out: unknown }>
    keyframeCache: Map<string, { source: unknown; out: unknown }>
    base: { current: { states: unknown[]; timeline: Record<string, unknown>; metadata: Record<string, unknown> } | null }
  },
): CanonicalProjectDoc | null {
  const project = useProjectStore.getState().currentProject
  if (!project) return null
  const nav = useCompositionNavigationStore.getState()
  const activeCompositionId = nav.activeCompositionId
  const compositionsState = useCompositionsStore.getState()
  const activeComp = activeCompositionId ? compositionsState.compositionById[activeCompositionId] : undefined
  const itemsState = useItemsStore.getState()
  const keyframesState = useKeyframesStore.getState()
  const transitionsState = useTransitionsStore.getState()
  const markersState = useMarkersStore.getState()
  const playback = usePlaybackStore.getState()

  const states: unknown[] = [
    itemsState,
    keyframesState,
    transitionsState,
    compositionsState,
    markersState,
    useTimelineSettingsStore.getState(),
    useProjectStore.getState(),
    activeCompositionId,
  ]

  const itemCache = caches?.itemCache ?? new Map<string, { source: TimelineItem; override: unknown; out: unknown }>()
  const keyframeCache = caches?.keyframeCache ?? new Map<string, { source: unknown; out: unknown }>()
  const cachedBase = caches?.base.current

  let timeline: Record<string, unknown>
  let effectiveMetadata: Record<string, unknown>

  if (!cachedBase || states.some((state, i) => state !== cachedBase.states[i])) {
    const canBuildFromRoot =
      activeCompositionId === null || nav.mainHolder !== null || nav.stashStack.length > 0
    const rawBuilt = canBuildFromRoot ? (buildTimelineFromStores() as unknown as Record<string, unknown>) : null

    let built: Record<string, unknown>
    if (activeCompositionId !== null) {
      const compsList = (rawBuilt?.compositions as Record<string, unknown>[] | undefined) ??
        (compositionsState.compositions as unknown as Record<string, unknown>[])
      const serializedActive = compsList.find((c) => c.id === activeCompositionId)
      const baseShared: Record<string, unknown> = rawBuilt ? { ...rawBuilt } : { masterBusDb: playback.masterBusDb }
      for (const key of VIEW_ONLY) delete baseShared[key]
      delete baseShared.tracks
      delete baseShared.items
      delete baseShared.transitions
      delete baseShared.keyframes
      delete baseShared.markers
      delete baseShared.inPoint
      delete baseShared.outPoint
      delete baseShared.busAudioEq

      const activeTransitions =
        (serializedActive?.transitions as unknown[] | undefined) ?? transitionsState.transitions
      const activeKeyframes =
        (serializedActive?.keyframes as unknown[] | undefined) ?? keyframesState.keyframes
      const activeMarkers =
        (serializedActive?.markers as unknown[] | undefined) ?? markersState.markers
      const activeInPoint =
        serializedActive?.inPoint !== undefined ? serializedActive.inPoint : markersState.inPoint
      const activeOutPoint =
        serializedActive?.outPoint !== undefined ? serializedActive.outPoint : markersState.outPoint
      const activeBusAudioEq =
        serializedActive?.busAudioEq !== undefined ? serializedActive.busAudioEq : playback.busAudioEq

      built = {
        ...baseShared,
        tracks: serializedActive?.tracks ?? itemsState.tracks,
        items: serializedActive?.items ?? itemsState.items,
        ...(activeTransitions.length > 0 ? { transitions: activeTransitions } : {}),
        ...(activeKeyframes.length > 0 ? { keyframes: activeKeyframes } : {}),
        ...(activeMarkers.length > 0 ? { markers: activeMarkers } : {}),
        ...(activeInPoint != null ? { inPoint: activeInPoint } : {}),
        ...(activeOutPoint != null ? { outPoint: activeOutPoint } : {}),
        ...(activeBusAudioEq ? { busAudioEq: activeBusAudioEq } : {}),
        ...(compsList.length > 0 ? { compositions: compsList } : {}),
      }
    } else {
      built = rawBuilt!
      for (const key of VIEW_ONLY) delete built[key]
    }

    const storeKeyframes = keyframesState.keyframesByItemId as Record<string, unknown>
    built.keyframes = ((built.keyframes as { itemId: string }[] | undefined) ?? []).map((record) => {
      const source = storeKeyframes[record.itemId]
      const kept = keyframeCache.get(record.itemId)
      if (kept && source !== undefined && kept.source === source) return kept.out
      const converted = uiKeyframesToCanonical21([record])[0] ?? record
      keyframeCache.set(record.itemId, { source, out: converted })
      return converted
    })
    if (Array.isArray(built.compositions)) {
      built.compositions = (built.compositions as Array<Record<string, unknown>>).map((comp) =>
        Array.isArray(comp.keyframes)
          ? { ...comp, keyframes: uiKeyframesToCanonical21(comp.keyframes) }
          : comp,
      )
    }

    effectiveMetadata = activeComp
      ? {
          ...project.metadata,
          width: activeComp.width || project.metadata.width,
          height: activeComp.height || project.metadata.height,
          fps: activeComp.fps || project.metadata.fps,
          ...(activeComp.backgroundColor !== undefined ? { backgroundColor: activeComp.backgroundColor } : {}),
        }
      : (project.metadata as unknown as Record<string, unknown>)

    timeline = built
    if (caches) {
      caches.base.current = { states, timeline: built, metadata: effectiveMetadata }
    }
  } else {
    timeline = cachedBase.timeline
    effectiveMetadata = cachedBase.metadata
  }

  const gizmo = useGizmoStore.getState()
  const cornerPin = useCornerPinStore.getState()
  const mask = useMaskEditorStore.getState()
  const keyframesById = keyframesState.keyframesByItemId
  const metaWidth = typeof effectiveMetadata.width === 'number' ? effectiveMetadata.width : project.metadata.width
  const metaHeight = typeof effectiveMetadata.height === 'number' ? effectiveMetadata.height : project.metadata.height
  const metaFps = typeof effectiveMetadata.fps === 'number' ? effectiveMetadata.fps : project.metadata.fps
  const resolvedFrame = resolveVideoPreviewSeekFrame(playback)

  const items = (timeline.items as TimelineItem[]).map((item) => {
    const source = itemsState.itemById[item.id] ?? item
    const preview = gizmo.preview?.[item.id]
    let transform = preview?.transform
    if (!transform && gizmo.activeGizmo?.itemId === item.id && gizmo.previewTransform) {
      const resolved = resolveGizmoWorldPreviewAsLocal({
        itemId: item.id,
        worldPreviewTransform: gizmo.previewTransform,
        canvas: { width: metaWidth, height: metaHeight, fps: metaFps },
        frame: resolvedFrame,
        getItem: (id) => itemsState.itemById[id],
        getKeyframes: (id) => keyframesById[id],
        getLocalPreviewTransform: (id) => useGizmoStore.getState().preview?.[id]?.transform,
      })
      transform =
        gizmo.previewTransform.aspectRatioLocked !== undefined
          ? { ...resolved, aspectRatioLocked: gizmo.previewTransform.aspectRatioLocked }
          : resolved
    }
    const pin = cornerPin.editingItemId === item.id ? cornerPin.previewCornerPin : null
    const vertices = mask.editingItemId === item.id ? mask.previewVertices : null
    const effects = preview?.effects
    const override = transform || preview?.properties || preview?.lottie || pin || vertices || effects ? { transform, preview, pin, vertices } : null
    const kept = itemCache.get(item.id)
    if (kept && kept.source === source && kept.override === null && override === null) return kept.out
    let out: TimelineItem = mergeLiveItemPreview(item, preview)
    if (pin) {
      const baseW = transform?.width ?? out.transform?.width ?? metaWidth
      const baseH = transform?.height ?? out.transform?.height ?? metaHeight
      const targetRect = resolveCornerPinTargetRect(
        baseW,
        baseH,
        out.type === 'video' || out.type === 'image'
          ? { sourceWidth: out.sourceWidth, sourceHeight: out.sourceHeight, crop: out.crop }
          : undefined,
      )
      out = { ...out, cornerPin: withCornerPinReferenceSize(pin, targetRect.width, targetRect.height) } as TimelineItem
    }
    const livePreview: Record<string, unknown> = {}
    if (vertices) {
      out = { ...out, pathVertices: vertices } as TimelineItem
      livePreview.pathVertices = vertices
    }
    if (effects) {
      out = { ...out, effects } as TimelineItem
      livePreview.effects = effects
    }
    if (transform) {
      const liveTransform: Record<string, unknown> = Object.fromEntries(
        Object.entries(transform).filter(([key, value]) => LIVE_KEYS.has(key) && typeof value === 'number'),
      )
      if (typeof transform.aspectRatioLocked === 'boolean') {
        liveTransform.aspectRatioLocked = transform.aspectRatioLocked
      }
      livePreview.transform = liveTransform
    }
    if (Object.keys(livePreview).length > 0) {
      out = { ...out, livePreview } as unknown as TimelineItem
    }
    itemCache.set(item.id, { source, override, out })
    return out
  })
  for (const id of itemCache.keys()) if (!itemsState.itemById[id]) itemCache.delete(id)
  const { rootFolderHandle: _handle, ...file } = project as typeof project & { rootFolderHandle?: unknown }
  const mediaState = useMediaLibraryStore.getState()
  const projectMedia = (project as { media?: Record<string, string> }).media
  const allItems: unknown[] = [
    ...items,
    ...(Array.isArray((timeline as { compositions?: Array<{ items?: unknown[] }> }).compositions)
      ? (timeline as { compositions: Array<{ items?: unknown[] }> }).compositions.flatMap(
          (c) => c.items ?? [],
        )
      : []),
  ]
  const media = buildProjectMediaMap(
    mediaState.mediaItems,
    getWorkspaceRoot(),
    projectMedia,
    allItems,
  )
  const materializedTimeline = materializeVirtualTranscriptCaptionsOnTimeline(
    {
      ...timeline,
      items,
      masterBusDb: playback.masterBusDb,
      busAudioEq: playback.busAudioEq ?? null,
    },
    metaFps || 30,
    metaWidth,
    metaHeight,
  )
  return {
    ...file,
    schemaVersion: '2.1',
    metadata: effectiveMetadata,
    ...(Object.keys(media).length > 0 ? { media } : {}),
    timeline: materializedTimeline,
  } as unknown as CanonicalProjectDoc
}

function useDocumentBuilder() {
  const itemCache = useRef(new Map<string, { source: TimelineItem; override: unknown; out: unknown }>())
  const keyframeCache = useRef(new Map<string, { source: unknown; out: unknown }>())
  const base = useRef<{ states: unknown[]; timeline: Record<string, unknown>; metadata: Record<string, unknown> } | null>(null)
  return useMemo(
    () => (): CanonicalProjectDoc | null =>
      buildVideoPreviewDocument({
        itemCache: itemCache.current,
        keyframeCache: keyframeCache.current,
        base,
      }),
    [],
  )
}

export interface PreviewBox {
  width: number
  height: number
  scale: number
  projectWidth: number
  projectHeight: number
  projectFps: number
  quality: number
  compositionId?: string | null
  /** Open the HDR view (an extended-range ring); set only for a project whose config can show PQ. */
  hdr?: boolean
}

export interface OpenedPreviewState {
  host: HostBridge
  box: PreviewBox
}

type PreviewDiagEmit = (
  event: string,
  data?: Record<string, unknown>,
  level?: 'info' | 'warn' | 'error',
) => void

export interface PreviewOpenSessionParams {
  host: HostBridge
  box: PreviewBox
  openEngine: NonNullable<HostBridge['engine']>['open']
  openedRef: { current: OpenedPreviewState | null }
  openInFlightRef: { current: Promise<void> | null }
  buildDocument: () => CanonicalProjectDoc | null
  isTimelineLoading: () => boolean
  getActiveGizmoItemId: () => string | undefined
  isInteractiveDrag?: () => boolean
  getStreamInfoOnOpen: (info: StreamInfo & { generation: number }) => void
  onRedraw: () => void
  log: (line: string) => void
  record: (kind: string, value: unknown) => void
  emit?: PreviewDiagEmit
}

export interface PreviewTransportControllerParams {
  playback: HostBridge['playback']
  streamRate: { num: number; den: number }
  totalFramesRef: { current: number }
  effectiveFpsRef: { current: number }
  setPlayingSync: (playing: boolean) => void
  onPlayStarted?: (from: number) => void
  requestFrame?: (cb: (time: number) => void) => number
  cancelFrame?: (id: number) => void
  emit?: PreviewDiagEmit
}

/**
 * A running reverse shuttle. `native`: the engine sends stills paced by its reverse audio clock and each presented
 * frame moves the playhead. `seekLoop`: a silent rAF seek loop, for bridges without `playReverse` or other speeds.
 */
type ReverseShuttle = { kind: 'native'; frame: number } | { kind: 'seekLoop'; raf: number | null }

const NATIVE_REVERSE_SPEEDS: ReadonlySet<number> = new Set([1, 2, 4])

export function createPreviewTransportController(params: PreviewTransportControllerParams) {
  const {
    playback,
    streamRate,
    totalFramesRef,
    effectiveFpsRef,
    setPlayingSync,
    onPlayStarted,
    requestFrame = (cb) => requestAnimationFrame(cb),
    cancelFrame = (id) => cancelAnimationFrame(id),
    emit,
  } = params

  let lastSought = -1
  let reverse: ReverseShuttle | null = null
  let internalFrameSyncDepth = 0
  let inFlightRedraw: {
    frame: number
    startedAt: number
    pending: boolean
    timer: ReturnType<typeof setTimeout> | null
  } | null = null

  const syncInternalFrame = (frame: number) => {
    const pb = usePlaybackStore.getState()
    if (frame === pb.currentFrame) return
    internalFrameSyncDepth += 1
    try {
      pb.setCurrentFrame(frame)
    } finally {
      internalFrameSyncDepth -= 1
    }
  }

  const clearInFlightRedraw = () => {
    if (!inFlightRedraw) return
    if (inFlightRedraw.timer !== null) clearTimeout(inFlightRedraw.timer)
    inFlightRedraw = null
  }

  const stopReverseShuttle = () => {
    if (reverse?.kind === 'seekLoop' && reverse.raf !== null) cancelFrame(reverse.raf)
    reverse = null
  }

  const seek = (frame: number) => {
    const n = Math.max(0, Math.min(totalFramesRef.current - 1, Math.round(frame)))
    if (n === lastSought) return
    if (inFlightRedraw && inFlightRedraw.frame !== n) {
      clearInFlightRedraw()
    }
    lastSought = n
    setPlayingSync(false)
    playback.seek(n)
    emit?.('transport.seek', { frame: n, totalFrames: totalFramesRef.current })
  }

  const startReverseShuttle = (from: number, rate: number) => {
    stopReverseShuttle()
    setPlayingSync(false)
    lastSought = -1
    const clampedFrom = Math.max(0, Math.min(totalFramesRef.current - 1, Math.round(from)))
    const speed = Math.abs(rate)
    const native = Boolean(playback.playReverse) && NATIVE_REVERSE_SPEEDS.has(speed)
    emit?.('transport.start', { from: clampedFrom, rate, mode: 'reverse', native })
    if (playback.playReverse && native && clampedFrom > 0) {
      reverse = { kind: 'native', frame: clampedFrom }
      playback.playReverse(clampedFrom, speed)
      return
    }
    playback.stop()
    if (clampedFrom <= 0) {
      seek(0)
      usePlaybackStore.getState().pause()
      return
    }
    const loop: Extract<ReverseShuttle, { kind: 'seekLoop' }> = { kind: 'seekLoop', raf: null }
    reverse = loop
    let pos = clampedFrom
    let lastTime: number | null = null
    const step = (nowMs: number) => {
      loop.raf = null
      const pb = usePlaybackStore.getState()
      if (!pb.isPlaying || pb.playbackRate >= 0) return
      const dt = lastTime === null ? 0 : Math.min(0.1, Math.max(0, (nowMs - lastTime) / 1000))
      lastTime = nowMs
      const fps = effectiveFpsRef.current > 0 ? effectiveFpsRef.current : (streamRate.num / streamRate.den || 30)
      pos = Math.max(0, pos + pb.playbackRate * fps * dt)
      const nextFrame = Math.max(0, Math.round(pos))
      syncInternalFrame(nextFrame)
      seek(nextFrame)
      if (pos <= 0) {
        pb.pause()
        return
      }
      loop.raf = requestFrame(step)
    }
    loop.raf = requestFrame(step)
  }

  // Reverse frames only count down, so a frame above the last one is a leftover of the request before.
  const followNativeReverse = (frame: number) => {
    if (reverse?.kind !== 'native' || frame > reverse.frame) return
    reverse.frame = frame
    const pb = usePlaybackStore.getState()
    if (!pb.isPlaying || pb.playbackRate >= 0) return
    syncInternalFrame(frame)
    if (frame <= 0) {
      emit?.('transport.auto_pause_start', { n: frame })
      pb.pause()
    }
  }

  const start = (from: number, rate: number) => {
    clearInFlightRedraw()
    stopReverseShuttle()
    lastSought = -1
    if (rate < 0) {
      startReverseShuttle(from, rate)
      return
    }
    const end = Math.max(from + 1, totalFramesRef.current)
    onPlayStarted?.(from)
    emit?.('transport.start', { from, end, rate, mode: rate === 1 ? 'normal' : 'shuttle' })
    if (rate > 0 && rate !== 1) {
      setPlayingSync(true)
      playback.play(from, { end, rate: { num: Math.round(rate * 1000), den: 1000 } })
    } else if (rate > 0) {
      setPlayingSync(true)
      playback.play(from, { end })
    } else {
      setPlayingSync(false)
      playback.stop()
      emit?.('transport.stop', { reason: 'zeroRate', from })
      usePlaybackStore.getState().pause()
    }
  }

  const redraw = () => {
    const s = usePlaybackStore.getState()
    if (s.isPlaying) return
    const targetFrame = Math.max(
      0,
      Math.min(totalFramesRef.current - 1, Math.round(resolveVideoPreviewSeekFrame(s))),
    )
    const nowMs = performance.now()
    if (
      inFlightRedraw &&
      inFlightRedraw.frame === targetFrame &&
      nowMs - inFlightRedraw.startedAt < 180
    ) {
      inFlightRedraw.pending = true
      return
    }
    clearInFlightRedraw()
    const timer = setTimeout(() => {
      if (!inFlightRedraw || inFlightRedraw.frame !== targetFrame) return
      const shouldFlush = inFlightRedraw.pending
      inFlightRedraw = null
      if (shouldFlush && !usePlaybackStore.getState().isPlaying) redraw()
    }, 180)
    inFlightRedraw = { frame: targetFrame, startedAt: nowMs, pending: false, timer }
    lastSought = -1
    seek(targetFrame)
  }

  const notePresented = (frame: number) => {
    followNativeReverse(frame)
    if (!inFlightRedraw || inFlightRedraw.frame !== frame) return
    const shouldFlush = inFlightRedraw.pending
    clearInFlightRedraw()
    if (shouldFlush && !usePlaybackStore.getState().isPlaying) {
      redraw()
    }
  }

  const init = () => {
    const state = usePlaybackStore.getState()
    if (state.isPlaying) start(state.currentFrame, state.playbackRate)
    else seek(resolveVideoPreviewSeekFrame(state))

    const unsubscribe = usePlaybackStore.subscribe((s, previous) => {
      if (s.isPlaying && (!previous.isPlaying || s.playbackRate !== previous.playbackRate)) {
        start(s.currentFrame, s.playbackRate)
      } else if (
        s.isPlaying &&
        previous.isPlaying &&
        internalFrameSyncDepth === 0 &&
        s.currentFrameEpoch !== previous.currentFrameEpoch
      ) {
        // Re-anchor active native playback when an explicit external seek happens
        // (e.g. clicking a word in the Transcript Editor or jumping on the ruler).
        start(s.currentFrame, s.playbackRate)
      } else if (!s.isPlaying && previous.isPlaying) {
        stopReverseShuttle()
        setPlayingSync(false)
        if (consumeRamPreviewPauseTransition()) {
          emit?.('transport.stop', { reason: 'ramPreview', currentFrame: s.currentFrame })
          return
        }
        playback.stop()
        emit?.('transport.stop', { reason: 'paused', currentFrame: s.currentFrame })
        lastSought = -1
        seek(resolveVideoPreviewSeekFrame(s))
      } else if (
        !s.isPlaying &&
        (s.currentFrame !== previous.currentFrame ||
          s.previewFrame !== previous.previewFrame ||
          s.currentFrameEpoch !== previous.currentFrameEpoch ||
          s.previewFrameEpoch !== previous.previewFrameEpoch)
      ) {
        seek(resolveVideoPreviewSeekFrame(s))
      }
    })

    return () => {
      clearInFlightRedraw()
      stopReverseShuttle()
      unsubscribe()
    }
  }

  return {
    init,
    redraw,
    notePresented,
    syncInternalFrame,
    seek,
    start,
    dispose: () => {
      clearInFlightRedraw()
      stopReverseShuttle()
    },
  }
}

export function getEffectivePreviewProjectConfig(
  project: VideoPreviewProps['project'],
  activeComposition: ReturnType<typeof useCompositionsStore.getState>['compositionById'][string] | undefined,
  projectMetadataFps: number | undefined,
) {
  const effectiveProject = activeComposition
    ? {
        width: activeComposition.width || project.width,
        height: activeComposition.height || project.height,
        backgroundColor: activeComposition.backgroundColor ?? project.backgroundColor,
      }
    : project
  const effectiveFps = activeComposition?.fps ?? projectMetadataFps ?? 30
  return { effectiveProject, effectiveFps }
}

export function createPreviewOpenSession(params: PreviewOpenSessionParams) {
  const {
    host,
    box,
    openEngine,
    openedRef,
    openInFlightRef,
    buildDocument,
    isTimelineLoading,
    getActiveGizmoItemId,
    isInteractiveDrag,
    getStreamInfoOnOpen,
    onRedraw,
    log,
    record,
    emit,
  } = params

  let closed = false
  let scheduled = false
  let rafId: number | null = null
  let pendingAfterOpen = false
  let waitedForOpen: Promise<void> | null = null
  let retryTimer: ReturnType<typeof setTimeout> | null = null
  let openRetryCount = 0
  let pointerSeq = 0
  let latestMedia: Record<string, string> = {}
  let revision = 0
  let dragged: string | null = null
  let draggedAt: unknown = null
  let firstAt: unknown = null

  let lastSyncedDoc: CanonicalProjectDoc | null = null
  let wasInteractiveDrag = false

  const isOpenedForBox = () => openedRef.current?.host === host && openedRef.current?.box === box

  const open = (text: string, rev: number, _doc: CanonicalProjectDoc) => {
    emit?.('open.start', {
      revision: rev,
      width: box.width,
      height: box.height,
      scale: box.scale,
      quality: box.quality,
      mediaCount: Object.keys(latestMedia).length,
    })
    const requestPromise = openEngine(
      text,
      rev,
      box.width,
      box.height,
      box.scale,
      box.quality,
      latestMedia,
      undefined,
      box.compositionId ?? undefined,
      box.hdr ? true : undefined,
    ).then(
      (info) => {
        if (openInFlightRef.current === requestPromise) {
          openInFlightRef.current = null
        }
        if (closed) return
        openedRef.current = { host, box }
        openRetryCount = 0
        emit?.('open.ok', {
          generation: info.generation,
          frames: info.frames,
          width: info.width,
          height: info.height,
          rateNum: info.rate.num,
          rateDen: info.rate.den,
          preroll: info.preroll,
        })
        getStreamInfoOnOpen(info)
        if (pendingAfterOpen) {
          pendingAfterOpen = false
          schedule()
        }
      },
      (error: unknown) => {
        if (openInFlightRef.current === requestPromise) {
          openInFlightRef.current = null
        }
        if (closed) return
        const message = error instanceof Error ? error.message : String(error)
        log(`open failed: ${message}`)
        emit?.('open.error', { message, retry: openRetryCount }, 'error')
        openedRef.current = null
        lastSyncedDoc = null
        if (openRetryCount < MAX_OPEN_RETRIES) {
          const delayMs = openRetryCount === 0 ? 16 : Math.min(500, 50 * 2 ** (openRetryCount - 1))
          openRetryCount += 1
          emit?.('open.retry', { attempt: openRetryCount, delayMs }, 'warn')
          if (retryTimer !== null) clearTimeout(retryTimer)
          retryTimer = setTimeout(() => {
            retryTimer = null
            if (!closed) schedule()
          }, delayMs)
        }
      },
    )
    openInFlightRef.current = requestPromise
  }

  const push = () => {
    scheduled = false
    if (closed) return
    if (isTimelineLoading()) return
    if (openInFlightRef.current) {
      pendingAfterOpen = true
      const inFlight = openInFlightRef.current
      if (waitedForOpen !== inFlight) {
        waitedForOpen = inFlight
        void inFlight.finally(() => {
          if (!closed && pendingAfterOpen) {
            pendingAfterOpen = false
            schedule()
          }
        })
      }
      return
    }
    const file = buildDocument()
    if (!file) return
    latestMedia = ((file as { media?: Record<string, string> }).media) ?? {}
    const active = getActiveGizmoItemId()
    if (active) dragged = active
    const item = dragged ? (file.timeline.items as TimelineItem[]).find((i) => i.id === dragged) : undefined
    const at = (i: TimelineItem | undefined) => {
      const live = (i as (TimelineItem & { livePreview?: { transform?: { x?: number; y?: number } } }) | undefined)?.livePreview?.transform
      return i ? { x: live?.x ?? i.transform?.x, y: live?.y ?? i.transform?.y } : null
    }
    draggedAt = item ? { id: item.id, ...at(item) } : null
    const first = at((file.timeline.items as TimelineItem[]).find((i) => i.id === 'v0'))
    firstAt = first ? { x: first.x ?? 0, y: first.y ?? 0 } : null
    if (!isOpenedForBox()) {
      lastSyncedDoc = null
    }
    const sessionState = useSessionStore.getState()
    const interactiveDrag = Boolean(isInteractiveDrag?.()) || sessionState.transactionDepth > 0
    const committedDoc = sessionState.lastCommittedDoc
    if (!interactiveDrag && wasInteractiveDrag) {
      if (sessionState.hasPendingBridgeTasks) return
      wasInteractiveDrag = false
      lastSyncedDoc = file
      if (isOpenedForBox() && host.document.clearPreviewPatch) {
        host.document.clearPreviewPatch(box.compositionId ?? undefined)
        onRedraw()
        return
      }
    }
    if (
      lastSyncedDoc !== null &&
      host.session &&
      sessionState.sessionOpen &&
      !interactiveDrag
    ) {
      lastSyncedDoc = file
      return
    }
    if (interactiveDrag) {
      wasInteractiveDrag = true
    }

    const patchBase = lastSyncedDoc ?? (interactiveDrag ? committedDoc : null)
    const patch = patchBase ? buildMinimalSessionPatch(patchBase, file) : null
    if (lastSyncedDoc && patch && patch.ops.length === 0) return

    const before = revision
    revision += 1
    if (patch && isOpenedForBox()) {
      host.document.patch(JSON.stringify(patch), revision, latestMedia)
      record('push', { revision, at: now(), kind: 'patch', pointer: pointerSeq, dragged: draggedAt, first: firstAt })
    } else if (!isOpenedForBox()) {
      open(JSON.stringify(file), revision, file)
      record('push', { revision, at: now(), kind: 'snapshot', pointer: pointerSeq, dragged: draggedAt, first: firstAt })
    } else if (!host.session || !sessionState.sessionOpen) {
      host.document.snapshot(JSON.stringify(file), revision, latestMedia)
      record('push', { revision, at: now(), kind: 'snapshot', pointer: pointerSeq, dragged: draggedAt, first: firstAt })
    }
    lastSyncedDoc = file
    if (revision !== before && before !== 0 && isOpenedForBox()) onRedraw()
  }

  const schedule = () => {
    if (scheduled || closed) return
    scheduled = true
    if (
      (isInteractiveDrag?.() || useSessionStore.getState().transactionDepth > 0) &&
      typeof requestAnimationFrame === 'function'
    ) {
      rafId = requestAnimationFrame(() => {
        rafId = null
        push()
      })
    } else {
      queueMicrotask(push)
    }
  }

  const notePointer = (event: MouseEvent) => {
    pointerSeq += 1
    record('pointer', { seq: pointerSeq, at: performance.timeOrigin + event.timeStamp, x: event.clientX, y: event.clientY })
  }

  const dispose = () => {
    closed = true
    if (rafId !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(rafId)
      rafId = null
    }
    if (retryTimer !== null) {
      clearTimeout(retryTimer)
      retryTimer = null
    }
  }

  return {
    push,
    schedule,
    notePointer,
    dispose,
    getDragged: () => dragged,
    getDraggedAt: () => draggedAt,
  }
}

/**
 * Overlay rendered inside the Program Monitor when the engine refused to open the project,
 * explaining why there is no picture and offering to select the offending clip.
 */
export function ProgramMonitorRefusalOverlay() {
  const { t } = useTranslation()
  const reason = useSessionStore((s) => s.sessionRefusal)
  const itemId = reason ? refusedItemId(reason) : null
  const itemLabel = useItemsStore((s) => (itemId ? (s.itemById[itemId]?.label ?? null) : null))
  const itemExists = useItemsStore((s) => (itemId ? s.itemById[itemId] !== undefined : false))

  if (reason === null) return null

  return (
    <div
      role="alert"
      data-testid="program-monitor-refusal"
      onClick={(e) => e.stopPropagation()}
      className="absolute inset-0 z-30 flex items-center justify-center bg-black/85 p-4 text-center"
    >
      <div className="flex max-w-md flex-col items-center gap-2 rounded-lg border border-amber-500/40 bg-background/95 px-5 py-4 text-xs text-amber-100 shadow-xl">
        <AlertTriangle className="h-6 w-6 text-amber-400" aria-hidden />
        <p className="text-sm font-semibold text-amber-50">{t('sessionRefusal.notice.title')}</p>
        <p className="text-amber-100/90" data-testid="program-monitor-refusal-reason">
          {itemLabel
            ? t('sessionRefusal.notice.reasonWithClip', { reason, clip: itemLabel })
            : t('sessionRefusal.notice.reason', { reason })}
        </p>
        <p className="text-muted-foreground">{t('sessionRefusal.notice.help')}</p>
        {itemExists && itemId && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="mt-1 h-7 border-amber-500/50 bg-transparent text-amber-50 hover:bg-amber-500/20"
            onClick={() => useSelectionStore.getState().selectItems([itemId])}
          >
            {t('sessionRefusal.notice.selectClip')}
          </Button>
        )}
      </div>
    </div>
  )
}

const PreviewBase = memo(function PreviewBase({
  project,
  containerSize,
  suspendOverlay = false,
  suppress3dOverlays = false,
  chrome,
  itemsSnapshot,
}: VideoPreviewProps & { chrome: Overlay; itemsSnapshot: ReturnType<typeof useTransformStableItemsSnapshot> }) {
  const host = window.editorHost
  const gate = window.m3Gate
  const extensions = useEditorExtensions()
  const record = useMemo(
    () => (kind: string, value: unknown) => {
      if (host?.diagnostics) host.diagnostics.record(kind, value)
      else gate?.record(kind, value)
    },
    [host, gate],
  )
  const log = useMemo(
    () => (line: string) => {
      if (host?.diagnostics) host.diagnostics.log(line)
      else gate?.log(line)
    },
    [host, gate],
  )
  const emit = useMemo<PreviewDiagEmit>(
    () => (event, data, level) => {
      host?.diagnostics?.emit?.('renderer', event, data, level)
    },
    [host],
  )
  useEffect(() => {
    const onError = (ev: ErrorEvent) => {
      emit('window.error', { message: ev.message, filename: ev.filename, lineno: ev.lineno }, 'error')
    }
    const onRejection = (ev: PromiseRejectionEvent) => {
      const reason = ev.reason instanceof Error ? ev.reason.message : String(ev.reason)
      emit('window.unhandledrejection', { reason }, 'error')
    }
    window.addEventListener('error', onError)
    window.addEventListener('unhandledrejection', onRejection)
    return () => {
      window.removeEventListener('error', onError)
      window.removeEventListener('unhandledrejection', onRejection)
    }
  }, [emit])
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const activeComposition = useCompositionsStore((s) =>
    activeCompositionId ? s.compositionById[activeCompositionId] : undefined,
  )
  const projectMetadataFps = useProjectStore((s) => s.currentProject?.metadata.fps)
  const { effectiveProject, effectiveFps } = useMemo(
    () => getEffectivePreviewProjectConfig(project, activeComposition, projectMetadataFps),
    [activeComposition, project, projectMetadataFps],
  )
  const { playerSize, needsOverflow, playerContainerRect, backgroundRef, setPlayerContainerRefCallback, handleBackgroundClick, zoom } =
    usePreviewViewModel({ project: effectiveProject, containerSize, suspendOverlay, itemsSnapshot })
  const isMaskEditing = useMaskEditorStore((s) => s.isEditing)
  const isCornerPinEditing = useCornerPinStore((s) => s.isEditing)
  const isPowerWindowEditing = usePowerWindowEditorStore((s) => s.isEditing)
  const isSpatialEffectEditing = useSpatialEffectEditorStore((s) => s.isEditing)
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const playbackRate = usePlaybackStore((s) => s.playbackRate)
  const previewQuality = usePlaybackStore((s) => s.previewQuality)
  const useProxy = usePlaybackStore((s) => s.useProxy)
  const proxyStatus = useMediaLibraryStore((s) => s.proxyStatus)
  const brokenMediaCount = useMediaLibraryStore((s) => s.brokenMediaIds.length)
  const openMissingMediaDialog = useMediaLibraryStore((s) => s.openMissingMediaDialog)
  const buildDocument = useDocumentBuilder()
  const [stream, setStream] = useState<(StreamInfo & { generation: number }) | null>(null)
  const [ready, setReady] = useState(0)
  const captureRef = useRef<(() => Promise<ImageData | null>) | null>(null)
  const captureExtendedRef = useRef<(() => Promise<ExtendedCapture | null>) | null>(null)
  const hdrView = usePlaybackStore((s) => s.hdrView)
  const hdrCapable = useHdrCapabilities().pq
  const playingControlRef = useRef<((playing: boolean) => void) | null>(null)
  const notePresentedRef = useRef<((frame: number) => void) | null>(null)
  const syncInternalFrameRef = useRef<((frame: number) => void) | null>(null)

  useEffect(() => {
    const bridge = usePreviewBridgeStore.getState()
    const canvasOf = async (options?: { width?: number; height?: number }) => {
      const image = await captureRef.current?.()
      if (!image) return null
      const full = new OffscreenCanvas(image.width, image.height)
      full.getContext('2d')?.putImageData(image, 0, 0)
      if (!options?.width || !options?.height) return full
      const scaled = new OffscreenCanvas(options.width, options.height)
      scaled.getContext('2d')?.drawImage(full, 0, 0, options.width, options.height)
      return scaled
    }
    bridge.setCaptureCanvasSource((options) => canvasOf(options))
    bridge.setCaptureFrameImageData(async (options) => {
      const canvas = await canvasOf(options)
      return canvas ? (canvas.getContext('2d')?.getImageData(0, 0, canvas.width, canvas.height) ?? null) : null
    })
    bridge.setCaptureFrame(async (options) => {
      const canvas = await canvasOf(options)
      if (!canvas) return null
      const blob = await canvas.convertToBlob({ type: options?.format ?? 'image/png', quality: options?.quality })
      return await new Promise<string | null>((resolve) => {
        const reader = new FileReader()
        reader.onload = () => resolve(typeof reader.result === 'string' ? reader.result : null)
        reader.onerror = () => resolve(null)
        reader.readAsDataURL(blob)
      })
    })
    const grabs = new Map<string, ImageData>()
    const hooks = window as unknown as {
      __m3Grab?: (name: string) => Promise<boolean>
      __m3Diff?: (a: string, b: string) => number
      __m3Sample?: (
        points: ReadonlyArray<readonly [number, number]>,
      ) => Promise<{ extended: boolean; values: number[][] } | null>
    }
    // The viewport's RGB at each (u, v) in [0, 1]: extended-range floats on an HDR canvas, else 8-bit codes / 255.
    hooks.__m3Sample = async (points) => {
      const at = (width: number, height: number, [u, v]: readonly [number, number]) =>
        Math.min(height - 1, Math.max(0, Math.floor(v * height))) * width +
        Math.min(width - 1, Math.max(0, Math.floor(u * width)))
      const extended = await captureExtendedRef.current?.()
      if (extended) {
        const values = points.map((point) => {
          const i = at(extended.width, extended.height, point) * 3
          return [extended.rgb[i] ?? 0, extended.rgb[i + 1] ?? 0, extended.rgb[i + 2] ?? 0]
        })
        return { extended: true, values }
      }
      const image = await captureRef.current?.()
      if (!image) return null
      const values = points.map((point) => {
        const i = at(image.width, image.height, point) * 4
        return [0, 1, 2].map((c) => (image.data[i + c] ?? 0) / 255)
      })
      return { extended: false, values }
    }
    hooks.__m3Grab = async (name) => {
      const image = await captureRef.current?.()
      if (!image) return false
      grabs.set(name, image)
      return true
    }
    hooks.__m3Diff = (a, b) => {
      const x = grabs.get(a)
      const y = grabs.get(b)
      if (!x || !y || x.width !== y.width || x.height !== y.height) return 1
      let count = 0
      for (let i = 0; i < x.data.length; i += 4) {
        const d = Math.max(
          Math.abs((x.data[i] ?? 0) - (y.data[i] ?? 0)),
          Math.abs((x.data[i + 1] ?? 0) - (y.data[i + 1] ?? 0)),
          Math.abs((x.data[i + 2] ?? 0) - (y.data[i + 2] ?? 0)),
        )
        if (d > 24) count++
      }
      return count / (x.data.length / 4)
    }
    return () => {
      bridge.setCaptureCanvasSource(null)
      bridge.setCaptureFrameImageData(null)
      bridge.setCaptureFrame(null)
    }
  }, [])

  const lastSyncedProxiesRef = useRef<{ bridge: unknown; key: string } | null>(null)
  useEffect(() => {
    const mediaBridge = host?.media
    if (!mediaBridge) return
    let cancelled = false
    const next: Record<string, string> = {}
    if (useProxy) {
      for (const [mediaId, status] of proxyStatus) {
        if (status === 'ready') {
          const proxyPath = proxyService.getNativeProxyPath(mediaId)
          if (proxyPath) next[mediaId] = proxyPath
        }
      }
    }
    const nextKey = JSON.stringify(Object.entries(next).sort(([a], [b]) => a.localeCompare(b)))
    if (lastSyncedProxiesRef.current?.bridge !== mediaBridge && nextKey === '[]') {
      lastSyncedProxiesRef.current = { bridge: mediaBridge, key: '[]' }
      return
    }
    if (lastSyncedProxiesRef.current?.bridge === mediaBridge && lastSyncedProxiesRef.current.key === nextKey) {
      return
    }
    lastSyncedProxiesRef.current = { bridge: mediaBridge, key: nextKey }
    void mediaBridge.setPreviewProxies(next).then(
      () => {
        if (!cancelled && !usePreviewCacheStore.getState().active) redraw.current?.()
      },
      () => {},
    )
    return () => {
      cancelled = true
    }
  }, [host, useProxy, proxyStatus])

  const opened = useRef<OpenedPreviewState | null>(null)
  const openInFlightRef = useRef<Promise<void> | null>(null)
  const redraw = useRef<(() => void) | null>(null)
  const resolvedCompositionId = activeComposition ? (activeCompositionId ?? null) : null
  const box: PreviewBox = useMemo(
    () => ({
      width: Math.round(playerSize.width),
      height: Math.round(playerSize.height),
      scale: window.devicePixelRatio,
      projectWidth: effectiveProject.width,
      projectHeight: effectiveProject.height,
      projectFps: effectiveFps,
      quality: previewQuality,
      compositionId: resolvedCompositionId,
      hdr: hdrView && hdrCapable,
    }),
    [playerSize.width, playerSize.height, effectiveProject.width, effectiveProject.height, effectiveFps, previewQuality, resolvedCompositionId, hdrView, hdrCapable],
  )

  useEffect(() => {
    const close = host?.engine?.close
    if (!close) return
    return () => {
      void close().catch((error: unknown) => host?.diagnostics?.log(`engine close: ${String(error)}`))
    }
  }, [host])

  useEffect(() => {
    if (!host || box.width <= 0 || box.height <= 0) return
    const openEngine = host.engine?.open ?? gate?.open
    if (!openEngine) return
    const session = createPreviewOpenSession({
      host,
      box,
      openEngine,
      openedRef: opened,
      openInFlightRef,
      buildDocument,
      isTimelineLoading: () => useTimelineSettingsStore.getState().isTimelineLoading,
      getActiveGizmoItemId: () => useGizmoStore.getState().activeGizmo?.itemId,
      isInteractiveDrag: () => {
        const g = useGizmoStore.getState()
        const m = useMaskEditorStore.getState()
        const cp = useCornerPinStore.getState()
        return Boolean(
          g.activeGizmo ||
          g.preview ||
          m.previewVertices !== null ||
          m.draggingVertexIndex !== null ||
          m.draggingHandle !== null ||
          cp.previewCornerPin !== null ||
          cp.draggingHandle !== null,
        )
      },
      getStreamInfoOnOpen: (info) => setStream(info),
      onRedraw: () => redraw.current?.(),
      log,
      record,
      emit,
    })
    window.addEventListener('mousemove', session.notePointer, { capture: true })
    const inspect = window as unknown as { __m3Inspect?: () => unknown; __m3Playhead?: () => number }
    inspect.__m3Inspect = () => {
      const dragged = session.getDragged()
      const item = dragged ? useItemsStore.getState().itemById[dragged] : undefined
      const keyframes = useKeyframesStore.getState().keyframes.find((k) => k.itemId === dragged)
      return item ? { id: item.id, x: item.transform?.x, y: item.transform?.y, transform: item.transform ?? null, keyframes: keyframes ?? null, lastPushed: session.getDraggedAt() } : null
    }
    inspect.__m3Playhead = () => usePlaybackStore.getState().currentFrame
    ;(window as unknown as { __m3Snap: (on: boolean) => void }).__m3Snap = (on) => useSettingsStore.getState().setSetting('canvasSnapEnabled', on)
    ;(window as unknown as { __m3First: () => unknown }).__m3First = () => {
      const item = useItemsStore.getState().itemById.v0
      return item ? { x: item.transform?.x ?? 0, y: item.transform?.y ?? 0 } : null
    }
    const helpers = window as unknown as {
      __m3SetQuality?: (q: 1 | 0.5 | 0.33 | 0.25) => void
      __m3SetCanvasSize?: (w: number, h: number) => void
      __m3Select?: (ids: string[]) => void
      __m3StartMaskEdit?: (id: string) => void
      __m3StopMaskEdit?: () => void
      __m3Seek?: (frame: number) => void
      __m3EnterComposition?: (compositionId: string, label: string) => void
      __m3Dispatch?: (command: EditorCommand) => Promise<SessionDelta | null>
    }
    helpers.__m3SetQuality = (q) => usePlaybackStore.getState().setPreviewQuality(q)
    helpers.__m3SetCanvasSize = (w, h) => {
      const p = useProjectStore.getState().currentProject
      if (!p) return
      useProjectStore.getState().setCurrentProject({ ...p, metadata: { ...p.metadata, width: w, height: h } })
    }
    helpers.__m3Select = (ids) => useSelectionStore.getState().selectItems(ids)
    helpers.__m3StartMaskEdit = (id) => useMaskEditorStore.getState().startEditing(id)
    helpers.__m3StopMaskEdit = () => useMaskEditorStore.getState().stopEditing()
    helpers.__m3Seek = (frame) => usePlaybackStore.getState().setCurrentFrame(frame)
    helpers.__m3EnterComposition = (compositionId, label) =>
      useCompositionNavigationStore.getState().enterComposition(compositionId, label)
    helpers.__m3Dispatch = (command) => useSessionStore.getState().dispatchCommand(command)
    const stores = [
      useItemsStore,
      useKeyframesStore,
      useTransitionsStore,
      useCompositionsStore,
      useCompositionNavigationStore,
      useMarkersStore,
      useTimelineSettingsStore,
      useProjectStore,
      useGizmoStore,
      useCornerPinStore,
      useMaskEditorStore,
      useMediaLibraryStore,
    ]
    const unsubscribers = stores.map((store) => (store as { subscribe: (f: () => void) => () => void }).subscribe(session.schedule))
    let prevSessionOpen = useSessionStore.getState().sessionOpen
    let prevSessionRefusal = useSessionStore.getState().sessionRefusal
    let prevTxDepth = useSessionStore.getState().transactionDepth
    let prevPendingTasks = useSessionStore.getState().hasPendingBridgeTasks
    const unsubSessionOpen = useSessionStore.subscribe((s) => {
      const openedNow = s.sessionOpen && !prevSessionOpen
      const refusalCleared = prevSessionRefusal !== null && s.sessionRefusal === null
      const txEnded = prevTxDepth > 0 && s.transactionDepth === 0
      const bridgeSettled = prevPendingTasks && !s.hasPendingBridgeTasks
      prevSessionOpen = s.sessionOpen
      prevSessionRefusal = s.sessionRefusal
      prevTxDepth = s.transactionDepth
      prevPendingTasks = s.hasPendingBridgeTasks
      if (openedNow || refusalCleared || txEnded || bridgeSettled) {
        if (!opened.current || txEnded || bridgeSettled) session.schedule()
        else if (refusalCleared) redraw.current?.()
      }
    })
    const unsubSessionDelta = host.session?.onDelta((delta) => {
      useSessionStore.getState().onSessionDelta(delta)
      redraw.current?.()
    })
    let prevMasterBusDb = usePlaybackStore.getState().masterBusDb
    let prevBusAudioEq = usePlaybackStore.getState().busAudioEq
    let prevMonitorVol = usePlaybackStore.getState().volume
    let prevMonitorMuted = usePlaybackStore.getState().muted
    host.audio?.setMonitor(prevMonitorVol, prevMonitorMuted)
    const unsubAudioPlayback = usePlaybackStore.subscribe((s) => {
      if (s.volume !== prevMonitorVol || s.muted !== prevMonitorMuted) {
        prevMonitorVol = s.volume
        prevMonitorMuted = s.muted
        host.audio?.setMonitor(s.volume, s.muted)
      }
      if (s.masterBusDb !== prevMasterBusDb || s.busAudioEq !== prevBusAudioEq) {
        const masterChanged = s.masterBusDb !== prevMasterBusDb
        prevMasterBusDb = s.masterBusDb
        prevBusAudioEq = s.busAudioEq
        if (
          masterChanged &&
          host.session &&
          !useTimelineSettingsStore.getState().isTimelineLoading
        ) {
          const sess = useSessionStore.getState()
          if (sess.sessionOpen && sess.lastCommittedDoc?.timeline.masterBusDb !== s.masterBusDb) {
            void sess.dispatchCommand(
              { op: 'setProjectMetadata', master_bus_db: s.masterBusDb },
              { type: 'SET_MASTER_BUS_DB', payload: { db: s.masterBusDb } },
            )
          }
        }
        session.schedule()
      }
    })
    session.push()
    return () => {
      session.dispose()
      window.removeEventListener('mousemove', session.notePointer, { capture: true })
      unsubAudioPlayback()
      unsubSessionOpen()
      unsubSessionDelta?.()
      for (const unsubscribe of unsubscribers) unsubscribe()
    }
  }, [box, buildDocument, gate, host, log, record])

  const totalFrames = useItemsStore((s) => s.maxItemEndFrame)
  const effectiveTotalFrames =
    activeComposition?.editorKind === 'composite-2d'
      ? Math.max(1, activeComposition.durationInFrames)
      : Math.max(1, totalFrames)
  const totalFramesRef = useRef(effectiveTotalFrames)
  totalFramesRef.current = effectiveTotalFrames
  const effectiveFpsRef = useRef(effectiveFps)
  effectiveFpsRef.current = effectiveFps
  const playOriginFrameRef = useRef(0)

  useEffect(() => {
    const engine = host?.engine
    if (!engine) return
    let disposed = false
    let prevActive = usePreviewCacheStore.getState().active
    const handleStatus = (status: Parameters<ReturnType<typeof usePreviewCacheStore.getState>['setStatus']>[0]) => {
      if (disposed) return
      const wasActive = prevActive
      prevActive = status.active
      usePreviewCacheStore.getState().setStatus(status)
      if (wasActive && !status.active && (status.state === 'done' || status.state === 'full')) {
        const pb = usePlaybackStore.getState()
        const cache = usePreviewCacheStore.getState()
        if (status.state === 'done' && cache.pendingWrapEnd !== null && cache.pendingWrapEnd > 0 && !pb.isPlaying) {
          const wrapEnd = cache.pendingWrapEnd
          usePreviewCacheStore.setState({ pendingWrapEnd: null })
          emit('ram_preview.wrap_start', {
            from: 0,
            end: wrapEnd,
            replayOrigin: cache.lastOriginFrame,
          })
          void startRamPreviewSession(0, wrapEnd, { preserveOrigin: true }).catch((error) => {
            previewLogger.warn('Failed to wrap RAM preview session:', error)
          })
          return
        }
        usePreviewCacheStore.setState({ pendingWrapEnd: null })
        const returnFrame = cache.lastOriginFrame ?? status.rangeStart
        if (!pb.isPlaying && returnFrame !== pb.currentFrame) {
          pb.setCurrentFrame(returnFrame)
        }
      }
    }
    const unsub = engine.onCacheStatus?.(handleStatus)
    void engine.getCacheStatus?.().then((status) => {
      if (status) handleStatus(status)
    })
    return () => {
      disposed = true
      unsub?.()
      usePreviewCacheStore.getState().reset()
    }
  }, [host, stream?.generation])

  useEffect(() => {
    if (!host || !stream || ready !== stream.generation) return
    const controller = createPreviewTransportController({
      playback: host.playback,
      streamRate: stream.rate,
      totalFramesRef,
      effectiveFpsRef,
      setPlayingSync: (playing) => playingControlRef.current?.(playing),
      onPlayStarted: (from) => {
        playOriginFrameRef.current = from
      },
      emit,
    })
    redraw.current = controller.redraw
    usePreviewBridgeStore.getState().setRequestRedraw(controller.redraw)
    notePresentedRef.current = controller.notePresented
    syncInternalFrameRef.current = controller.syncInternalFrame
    const cleanup = controller.init()
    return () => {
      redraw.current = null
      if (usePreviewBridgeStore.getState().requestRedraw === controller.redraw) {
        usePreviewBridgeStore.getState().setRequestRedraw(null)
      }
      notePresentedRef.current = null
      syncInternalFrameRef.current = null
      cleanup()
    }
  }, [host, stream, ready, emit])

  const onPresented = (presented: Presented) => {
    record('presented', { ...presented, abs: performance.timeOrigin + presented.at, arrivedAbs: performance.timeOrigin + presented.arrived })
    notePresentedRef.current?.(presented.n)
    const playback = usePlaybackStore.getState()
    if (!playback.isPlaying || playback.playbackRate <= 0) return
    if (syncInternalFrameRef.current) {
      syncInternalFrameRef.current(presented.n)
    } else if (presented.n !== playback.currentFrame) {
      playback.setCurrentFrame(presented.n)
    }
    if (presented.n >= totalFramesRef.current - 1) {
      emit('transport.auto_pause_end', { n: presented.n, totalFrames: totalFramesRef.current })
      playback.pause()
    }
  }

  const projectSize = { width: effectiveProject.width, height: effectiveProject.height }
  const extraOverlays = extensions.previewOverlays ?? []
  const overlays = !suspendOverlay ? (
    <>
      {chrome === 'edit' && (
        <GizmoOverlay
          itemsSnapshot={itemsSnapshot.items}
          containerRect={playerContainerRect}
          playerSize={playerSize}
          projectSize={projectSize}
          zoom={zoom}
          hitAreaRef={backgroundRef as React.RefObject<HTMLDivElement>}
        />
      )}
      {isMaskEditing && <MaskEditorContainer containerRect={playerContainerRect} playerSize={playerSize} projectSize={projectSize} zoom={zoom} />}
      {isCornerPinEditing && <CornerPinContainer containerRect={playerContainerRect} playerSize={playerSize} projectSize={projectSize} zoom={zoom} />}
      {isPowerWindowEditing && (
        <PowerWindowOverlayContainer containerRect={playerContainerRect} playerSize={playerSize} projectSize={projectSize} zoom={zoom} />
      )}
      {isSpatialEffectEditing && (
        <SpatialEffectPointOverlayContainer containerRect={playerContainerRect} playerSize={playerSize} projectSize={projectSize} zoom={zoom} />
      )}
      {chrome === 'edit' && !isMaskEditing && !isCornerPinEditing && (
        <TextPathOverlayContainer
          containerRect={playerContainerRect}
          playerSize={playerSize}
          projectSize={projectSize}
          zoom={zoom}
        />
      )}
      {chrome === 'edit' && (
        <VfxOverlaysContainer
          containerRect={playerContainerRect}
          playerSize={playerSize}
          projectSize={projectSize}
          zoom={zoom}
          suppress3dOverlays={suppress3dOverlays}
        />
      )}
      {extraOverlays.map((ExtraOverlay, index) => (
        <ExtraOverlay
          key={index}
          containerRect={playerContainerRect}
          playerSize={playerSize}
          projectSize={projectSize}
          zoom={zoom}
        />
      ))}
    </>
  ) : null

  return (
    <div
      ref={backgroundRef}
      className="w-full h-full bg-video-preview-background relative"
      style={{ overflow: needsOverflow ? 'auto' : 'visible' }}
      onClick={handleBackgroundClick}
      data-engine-preview
    >
      <div
        className="min-w-full min-h-full grid place-items-center"
        style={{
          padding: chrome === 'color' ? '6px' : `calc(${EDITOR_LAYOUT_CSS_VALUES.previewPadding} / 2)`,
        }}
        onClick={handleBackgroundClick}
      >
        <div className="relative" style={{ width: `${playerSize.width}px`, height: `${playerSize.height}px` }}>
          <div
            ref={setPlayerContainerRefCallback}
            data-player-container
            className="relative shadow-2xl"
            style={{
              width: `${playerSize.width}px`,
              height: `${playerSize.height}px`,
              outline: '2px solid hsl(var(--border))',
              overflow: 'hidden',
              contain: 'paint',
              backgroundColor: '#000',
            }}
          >
            {host && stream && (
              <VideoViewport
                key={stream.generation}
                host={host}
                width={playerSize.width}
                height={playerSize.height}
                playing={isPlaying && playbackRate > 0}
                playbackRate={playbackRate}
                totalFrames={effectiveTotalFrames}
                playingControlRef={playingControlRef}
                onResized={() => {
                  if (!openInFlightRef.current && opened.current?.host === host && opened.current?.box === box && !usePlaybackStore.getState().isPlaying && !usePreviewCacheStore.getState().active) redraw.current?.()
                }}
                onPresented={onPresented}
                onSkipped={(n) => record('skipped', { n, at: now() })}
                onRealtimeFallbehind={(info) => {
                  if (stream.hdr) return
                  if (openInFlightRef.current || opened.current?.host !== host || opened.current?.box !== box) return
                  const pb = usePlaybackStore.getState()
                  if (!pb.isPlaying || pb.playbackRate !== 1) return
                  const cacheState = usePreviewCacheStore.getState()
                  if (cacheState.active) return
                  const maxFrame = Math.max(0, totalFramesRef.current - 1)
                  const rawOrigin =
                    info.frame - playOriginFrameRef.current <= 180
                      ? playOriginFrameRef.current
                      : Math.max(0, info.frame - 15)
                  const origin = Math.max(0, Math.min(maxFrame, rawOrigin))
                  const markers = useMarkersStore.getState()
                  const hasInOut =
                    markers.inPoint !== null &&
                    markers.outPoint !== null &&
                    markers.outPoint > origin &&
                    origin >= markers.inPoint
                  const end = hasInOut
                    ? (markers.outPoint as number)
                    : Math.max(origin + 1, totalFramesRef.current)
                  emit('ram_preview.auto_start', {
                    origin,
                    end,
                    stalledFrame: info.frame,
                    audioFrame: info.audioFrame,
                    errFrames: info.errFrames,
                  })
                  void startRamPreviewSession(origin, end, { wrapBeforeOrigin: !hasInOut }).catch(
                    (error) => {
                      previewLogger.warn('Failed to auto-start RAM preview session:', error)
                    },
                  )
                }}
                onReady={() => {
                  setReady(stream.generation)
                  redraw.current?.()
                }}
                captureRef={captureRef}
                captureExtendedRef={captureExtendedRef}
                onError={(message) => log(`viewport: ${message}`)}
              />
            )}
          </div>
          {overlays}
          {brokenMediaCount > 0 && (
            <button
              type="button"
              data-media-offline-badge
              onClick={(e) => {
                e.stopPropagation()
                openMissingMediaDialog()
              }}
              className="absolute top-2 left-2 z-20 flex items-center gap-1.5 rounded bg-destructive/90 px-2.5 py-1 text-xs font-medium text-destructive-foreground shadow hover:bg-destructive"
            >
              <Link2Off className="h-3.5 w-3.5" />
              <span>{brokenMediaCount} Media Offline — Relink</span>
            </button>
          )}
        </div>
      </div>
      <ProgramMonitorRefusalOverlay />
    </div>
  )
})

const DeferredPreview = memo(function DeferredPreview(
  props: VideoPreviewProps & { chrome: Overlay; itemsSnapshot: ReturnType<typeof useTransformStableItemsSnapshot> },
) {
  const itemsSnapshot = useRafDeferredValue(props.itemsSnapshot)
  return <PreviewBase {...props} itemsSnapshot={itemsSnapshot} />
})

export const VideoPreview = memo(function VideoPreview(props: VideoPreviewProps) {
  const { chrome = 'edit', ...rest } = props
  const itemsSnapshot = useTransformStableItemsSnapshot()
  return <DeferredPreview {...rest} chrome={chrome} itemsSnapshot={itemsSnapshot} />
})

