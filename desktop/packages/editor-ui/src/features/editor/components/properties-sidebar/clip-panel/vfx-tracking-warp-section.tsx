import { memo, useCallback, useEffect, useMemo, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { Crosshair, Pin, Video } from 'lucide-react'
import { toast } from 'sonner'
import type {
  EditorCommand,
  MaskTrackCurve,
  PlanarTrackCurve,
  PointTrackCurve,
  TwoPointTrackCurve,
} from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import { Button } from '@/components/ui/button'
import { PropertySection } from '../components'
import { getHostBridge } from '@/studio/desktop/bridge'
import { clipSourcePosition, mappedSpeedCurve, type ClipTiming } from '@/studio/speed/position'
import { getGpuEffect } from '@/infrastructure/gpu-effects'
import { getSpatialPointEffectConfig } from '@/infrastructure/gpu-effects/spatial-point-editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import {
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { sourceToTimelineFrames } from '@/features/editor/deps/timeline-utils'
import {
  CameraTrackerPanel,
  TrackerControls,
  WarpInspector,
  canvasPointToSourcePoint,
  canvasRadiusToSourceRadius,
  mapMaskCurveToCanvas,
  mapPlanarCurveToCanvas,
  mapPointCurveToCanvas,
  normalizePointTrackSettings,
  resolveTrackerClipPlacement,
  useCameraTrackerStore,
  usePuppetWarpStore,
  useTrackerStore,
  type CameraTrackerContextAction,
  type TrackerBindTarget,
  type TrackerDirection,
  type TrackerEffectOption,
} from '@/features/editor/deps/preview'

interface VfxTrackingWarpSectionProps {
  readonly items: readonly TimelineItem[]
  readonly canvas: CanvasSettings
}

function isTwoPointCurve(
  curve: PointTrackCurve | TwoPointTrackCurve,
): curve is TwoPointTrackCurve {
  return !('referencePosition' in curve)
}

function readClipTimingParams(item: TimelineItem, timelineFps: number): {
  sourceStart: number
  sourceMaxFrame: number | null
  sourceFps: number
  speed: number
} {
  const sourceStart =
    'sourceStart' in item && typeof item.sourceStart === 'number' && Number.isFinite(item.sourceStart)
      ? Math.max(0, item.sourceStart)
      : 0
  const sourceFps =
    'sourceFps' in item && typeof item.sourceFps === 'number' && item.sourceFps > 0
      ? item.sourceFps
      : timelineFps
  const speed =
    'speed' in item && typeof item.speed === 'number' && Number.isFinite(item.speed) && item.speed > 0
      ? item.speed
      : 1
  const sourceEnd =
    'sourceEnd' in item && typeof item.sourceEnd === 'number' && item.sourceEnd > sourceStart
      ? Math.floor(item.sourceEnd) - 1
      : null
  const sourceDurationEnd =
    'sourceDuration' in item && typeof item.sourceDuration === 'number' && item.sourceDuration > 0
      ? Math.floor(item.sourceDuration) - 1
      : null
  const sourceMaxFrame =
    sourceEnd !== null && sourceDurationEnd !== null
      ? Math.min(sourceEnd, sourceDurationEnd)
      : (sourceEnd ?? sourceDurationEnd)
  return { sourceStart, sourceMaxFrame, sourceFps, speed }
}

export function timelineFrameToSourceFrame(
  timelineFrame: number,
  item: TimelineItem,
  timelineFps: number,
): number {
  const { sourceMaxFrame, sourceFps } = readClipTimingParams(item, timelineFps)
  const localTimelineOffset = Math.max(0, Math.round(timelineFrame - item.from))
  const timing: ClipTiming = { ...(item as ClipTiming), sourceFps }
  const raw = Math.max(0, clipSourcePosition(timing, localTimelineOffset, timelineFps).frame)
  if (sourceMaxFrame !== null) {
    return Math.min(sourceMaxFrame, raw)
  }
  return raw
}

export function sourceFrameToTimelineFrame(
  sourceFrame: number,
  item: TimelineItem,
  timelineFps: number,
): number {
  const { sourceStart, sourceFps, speed } = readClipTimingParams(item, timelineFps)
  const timing: ClipTiming = { ...(item as ClipTiming), sourceFps }
  if (mappedSpeedCurve(timing) !== undefined) {
    const maxLocal = Math.max(0, Math.round(item.durationInFrames))
    let lo = 0
    let hi = maxLocal
    while (lo < hi) {
      const mid = (lo + hi) >> 1
      if (clipSourcePosition(timing, mid, timelineFps).frame < sourceFrame) {
        lo = mid + 1
      } else {
        hi = mid
      }
    }
    if (lo > 0) {
      const prevFrame = clipSourcePosition(timing, lo - 1, timelineFps).frame
      const currFrame = clipSourcePosition(timing, lo, timelineFps).frame
      if (Math.abs(sourceFrame - prevFrame) < Math.abs(currFrame - sourceFrame)) {
        return item.from + lo - 1
      }
    }
    return item.from + lo
  }
  const srcDelta = sourceFrame - sourceStart
  const tlDelta = sourceToTimelineFrames(srcDelta, speed, sourceFps, timelineFps)
  return Math.max(item.from, Math.round(item.from + tlDelta))
}

function mapPointCurveToTimeline(
  curve: PointTrackCurve | TwoPointTrackCurve,
  item: TimelineItem,
  timelineFps: number,
): PointTrackCurve | TwoPointTrackCurve {
  const mapFrame = (srcFrame: number) => sourceFrameToTimelineFrame(srcFrame, item, timelineFps)
  if (isTwoPointCurve(curve)) {
    return {
      ...curve,
      referenceFrame: mapFrame(curve.referenceFrame),
      samples: curve.samples.map((s) => ({
        ...s,
        frame: mapFrame(s.frame),
      })),
    }
  }
  return {
    ...curve,
    referenceFrame: mapFrame(curve.referenceFrame),
    samples: curve.samples.map((s) => ({
      ...s,
      frame: mapFrame(s.frame),
    })),
  }
}

export function buildCameraSolveSpawnTarget(
  action: CameraTrackerContextAction,
  trackId: string,
  origin: readonly [number, number, number],
  id = `spawn-${Date.now().toString(36)}`,
): {
  id: string
  trackId: string
  kind: { kind: 'text' | 'shadowCatcher' | 'null' }
  position: readonly [number, number, number]
  orientation: readonly [number, number, number]
  scale: readonly [number, number, number]
} | null {
  const kind =
    action === 'createTextAndCamera'
      ? ('text' as const)
      : action === 'createShadowCatcher'
        ? ('shadowCatcher' as const)
        : action === 'createNullAndCamera'
          ? ('null' as const)
          : null
  if (!kind) return null
  return {
    id,
    trackId,
    kind: { kind },
    position: origin,
    orientation: [0, 0, 0] as readonly [number, number, number],
    scale: [100, 100, 100] as readonly [number, number, number],
  }
}

export const VfxTrackingWarpSection = memo(function VfxTrackingWarpSection({
  items,
  canvas,
}: VfxTrackingWarpSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const mediaById = useMediaLibraryStore((s) => s.mediaById)
  const revision = useSessionStore((s) => s.revision)

  const warpActive = usePuppetWarpStore((s) => s.isActive)
  const warpLayerId = usePuppetWarpStore((s) => s.activeLayerId)
  const trackerActive = useTrackerStore((s) => s.isActive)
  const cameraTrackerActive = useCameraTrackerStore((s) => s.isActive)

  const lastPointCurveRef = useRef<PointTrackCurve | TwoPointTrackCurve | null>(null)
  const lastPlanarCurveRef = useRef<PlanarTrackCurve | null>(null)
  const lastMaskCurveRef = useRef<MaskTrackCurve | null>(null)

  const projectSize = useMemo(
    () => ({ width: canvas.width, height: canvas.height }),
    [canvas.height, canvas.width],
  )

  const spatialEffects = useMemo<readonly TrackerEffectOption[]>(() => {
    if (!primary?.effects?.length) return []
    const counts = new Map<string, number>()
    const options: TrackerEffectOption[] = []
    for (const entry of primary.effects) {
      if (entry.effect.type !== 'gpu-effect') continue
      const cfg = getSpatialPointEffectConfig(entry.effect.gpuEffectType)
      if (!cfg) continue
      const baseName = t(`effects.names.${entry.effect.gpuEffectType}`, {
        defaultValue: getGpuEffect(entry.effect.gpuEffectType)?.name ?? entry.effect.gpuEffectType,
      })
      const count = (counts.get(entry.effect.gpuEffectType) ?? 0) + 1
      counts.set(entry.effect.gpuEffectType, count)
      options.push({
        id: entry.id,
        gpuEffectType: entry.effect.gpuEffectType,
        label: count > 1 ? `${baseName} #${count}` : baseName,
        paramX: cfg.xParam,
        paramY: cfg.yParam,
      })
    }
    return options
  }, [primary, t])

  // Keep WarpInspector hydrated on clip change and Undo/Redo.
  useEffect(() => {
    if (!primary || !warpActive) return
    if (warpLayerId !== primary.id) {
      usePuppetWarpStore.getState().startSession(primary.id)
    } else {
      usePuppetWarpStore.getState().hydrateFromItem(primary.id, primary.effects)
    }
  }, [primary, revision, warpActive, warpLayerId])

  const resolveMediaPath = useCallback((): string | null => {
    if (!primary || !('mediaId' in primary) || typeof primary.mediaId !== 'string') return null
    return mediaById[primary.mediaId]?.filePath ?? null
  }, [mediaById, primary])

  const handleTrack2D = useCallback(
    async (direction: TrackerDirection) => {
      if (!primary) return
      const store = useTrackerStore.getState()
      const tracker = getHostBridge()?.tracker
      const mediaPath = resolveMediaPath()
      if (!tracker || !mediaPath) {
        toast.error(t('interchange.errors.engineUnavailable'))
        return
      }
      const timelineStart = Math.max(0, primary.from)
      const timelineEnd = Math.max(timelineStart, primary.from + Math.max(1, primary.durationInFrames) - 1)
      const currentTlFrame = usePlaybackStore.getState().currentFrame
      const clampedTlRef = Math.min(timelineEnd, Math.max(timelineStart, currentTlFrame))

      const startFrame = timelineFrameToSourceFrame(timelineStart, primary, canvas.fps)
      const endFrame = Math.max(
        startFrame + 1,
        timelineFrameToSourceFrame(timelineEnd, primary, canvas.fps),
      )
      const refFrame = Math.min(
        endFrame,
        Math.max(startFrame, timelineFrameToSourceFrame(clampedTlRef, primary, canvas.fps)),
      )

      const mediaMeta =
        'mediaId' in primary && typeof primary.mediaId === 'string'
          ? mediaById[primary.mediaId]
          : undefined
      const sourceSize = {
        width: mediaMeta?.width && mediaMeta.width > 0 ? mediaMeta.width : canvas.width,
        height: mediaMeta?.height && mediaMeta.height > 0 ? mediaMeta.height : canvas.height,
      }
      const placement = resolveTrackerClipPlacement(primary, projectSize, sourceSize)
      const toSource = (pt: readonly [number, number]) =>
        canvasPointToSourcePoint(pt, placement, sourceSize)

      store.setTrackingStatus(true, clampedTlRef)
      try {
        if (store.mode === 'point' || store.mode === 'two-point') {
          const ps = normalizePointTrackSettings({
            ...store.pointSettings,
            patternRadius: canvasRadiusToSourceRadius(
              store.pointSettings.patternRadius,
              placement,
              sourceSize,
            ),
            searchRadius: canvasRadiusToSourceRadius(
              store.pointSettings.searchRadius,
              placement,
              sourceSize,
            ),
          })
          const rawCurve = await tracker.trackPoint({
            mediaPath,
            startFrame,
            endFrame,
            referenceFrame: refFrame,
            position: toSource(store.pointA.center),
            secondaryPosition: store.mode === 'two-point' ? toSource(store.pointB.center) : null,
            direction,
            config: {
              patternRadius: ps.patternRadius,
              searchRadius: ps.searchRadius,
              pyramidLevels: ps.pyramidLevels,
              maxIterations: ps.maxIterations,
              minConfidence: ps.minConfidence,
              forwardBackwardThreshold: ps.forwardBackwardThreshold,
              updateTemplate: ps.updateTemplate,
            },
          })
          const curve = mapPointCurveToCanvas(
            mapPointCurveToTimeline(rawCurve, primary, canvas.fps),
            placement,
            sourceSize,
          )
          lastPointCurveRef.current = curve
          const samples = isTwoPointCurve(curve)
            ? curve.samples.map((s) => ({
                frame: s.frame,
                confidence: s.confidence,
                occluded: s.pointA.occluded || s.pointB.occluded,
              }))
            : curve.samples.map((s) => ({
                frame: s.frame,
                confidence: s.confidence,
                occluded: s.occluded,
              }))
          store.setTrackedSamples(samples)
        } else if (store.mode === 'planar') {
          const pl = store.planarSettings
          const rawCurve = await tracker.trackPlanar({
            mediaPath,
            startFrame,
            endFrame,
            referenceFrame: refFrame,
            quad: [
              toSource(store.planarQuad.topLeft),
              toSource(store.planarQuad.topRight),
              toSource(store.planarQuad.bottomRight),
              toSource(store.planarQuad.bottomLeft),
            ],
            direction,
            config: {
              pyramidLevels: pl.pyramidLevels,
              gridCols: pl.gridCols,
              gridRows: pl.gridRows,
              maxIcIterations: pl.maxIcIterations,
              ransacIterations: pl.ransacIterations,
              ransacThresholdPx: pl.ransacThresholdPx,
              minConfidence: pl.minConfidence,
            },
          })
          const curve = mapPlanarCurveToCanvas(
            {
              ...rawCurve,
              referenceFrame: sourceFrameToTimelineFrame(rawCurve.referenceFrame, primary, canvas.fps),
              samples: rawCurve.samples.map((s) => ({
                ...s,
                frame: sourceFrameToTimelineFrame(s.frame, primary, canvas.fps),
              })),
            },
            placement,
            sourceSize,
          )
          lastPlanarCurveRef.current = curve
          store.setTrackedSamples(
            curve.samples.map((s) => ({
              frame: s.frame,
              confidence: s.confidence,
              occluded: s.occluded,
            })),
          )
        } else {
          const pl = store.planarSettings
          const q = store.planarQuad
          const vertices = [q.topLeft, q.topRight, q.bottomRight, q.bottomLeft].map((pos) => ({
            position: toSource(pos),
            inHandle: [0, 0] as readonly [number, number],
            outHandle: [0, 0] as readonly [number, number],
          }))
          const rawCurve = await tracker.trackMask({
            mediaPath,
            startFrame,
            endFrame,
            referenceFrame: refFrame,
            vertices,
            direction,
            config: {
              pyramidLevels: pl.pyramidLevels,
              gridCols: pl.gridCols,
              gridRows: pl.gridRows,
              maxIcIterations: pl.maxIcIterations,
              ransacIterations: pl.ransacIterations,
              ransacThresholdPx: pl.ransacThresholdPx,
              minConfidence: pl.minConfidence,
            },
          })
          const curve = mapMaskCurveToCanvas(
            {
              ...rawCurve,
              referenceFrame: sourceFrameToTimelineFrame(rawCurve.referenceFrame, primary, canvas.fps),
              samples: rawCurve.samples.map((s) => ({
                ...s,
                frame: sourceFrameToTimelineFrame(s.frame, primary, canvas.fps),
              })),
            },
            placement,
            sourceSize,
          )
          lastMaskCurveRef.current = curve
          store.setTrackedSamples(
            curve.samples.map((s) => ({
              frame: s.frame,
              confidence: s.confidence,
              occluded: s.occluded,
            })),
          )
        }
      } catch (err) {
        toast.error(err instanceof Error ? err.message : String(err))
      } finally {
        store.setTrackingStatus(false, null)
      }
    },
    [canvas.fps, canvas.height, canvas.width, mediaById, primary, projectSize, resolveMediaPath, t],
  )

  const handleStep2D = useCallback((deltaFrames: -1 | 1) => {
    const pb = usePlaybackStore.getState()
    pb.setCurrentFrame(Math.max(0, pb.currentFrame + deltaFrames))
  }, [])

  const handleApply2D = useCallback(
    (bindTarget: TrackerBindTarget) => {
      if (!primary) return
      const store = useTrackerStore.getState()
      const targetId = store.targetItemId ?? primary.id
      const compositionId = useCompositionNavigationStore.getState().activeCompositionId ?? undefined
      if ((store.mode === 'point' || store.mode === 'two-point') && lastPointCurveRef.current) {
        const curve = lastPointCurveRef.current
        let target:
          | { kind: 'stabilize'; stabilizePosition: boolean }
          | { kind: 'transform'; applyPosition: boolean }
          | {
              kind: 'effectPoint'
              gpuEffectType: string
              effectId: string
              paramX: string
              paramY: string
              normalizeWidth: number
              normalizeHeight: number
            }
        if (bindTarget === 'effect-point') {
          const selectedEffect =
            spatialEffects.find((fx) => fx.id === store.selectedEffectId) ?? spatialEffects[0]
          if (!selectedEffect) {
            toast.error(t('tracker.effectTarget.emptyHint'))
            return
          }
          target = {
            kind: 'effectPoint',
            gpuEffectType: selectedEffect.gpuEffectType,
            effectId: selectedEffect.id,
            paramX: selectedEffect.paramX,
            paramY: selectedEffect.paramY,
            normalizeWidth: canvas.width,
            normalizeHeight: canvas.height,
          }
        } else if (bindTarget === 'stabilize') {
          target = { kind: 'stabilize', stabilizePosition: true }
        } else {
          target = { kind: 'transform', applyPosition: true }
        }
        const cmd: EditorCommand = {
          op: 'applyPointTrack',
          ...(compositionId ? { composition_id: compositionId } : {}),
          item_id: targetId,
          track: isTwoPointCurve(curve)
            ? { source: 'twoPoint', ...curve }
            : { source: 'single', ...curve },
          target,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_POINT_TRACK', payload: { itemId: targetId } })
      } else if (store.mode === 'planar' && lastPlanarCurveRef.current) {
        const cmd: EditorCommand = {
          op: 'applyPlanarTrack',
          ...(compositionId ? { composition_id: compositionId } : {}),
          item_id: targetId,
          curve: lastPlanarCurveRef.current,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_PLANAR_TRACK', payload: { itemId: targetId } })
      } else if (store.mode === 'mask' && lastMaskCurveRef.current) {
        const cmd: EditorCommand = {
          op: 'applyMaskTrack',
          ...(compositionId ? { composition_id: compositionId } : {}),
          item_id: targetId,
          curve: lastMaskCurveRef.current,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_MASK_TRACK', payload: { itemId: targetId } })
      }
    },
    [canvas.height, canvas.width, primary, spatialEffects, t],
  )

  const handleTrackCamera = useCallback(async () => {
    if (!primary) return
    const store = useCameraTrackerStore.getState()
    const tracker = getHostBridge()?.tracker
    const mediaPath = resolveMediaPath()
    if (!tracker || !mediaPath) {
      store.setError(t('interchange.errors.engineUnavailable'))
      return
    }
    const timelineStart = Math.max(0, primary.from)
    const timelineEnd = Math.max(timelineStart, primary.from + Math.max(1, primary.durationInFrames) - 1)
    const startFrame = timelineFrameToSourceFrame(timelineStart, primary, canvas.fps)
    const endFrame = Math.max(
      startFrame + 1,
      timelineFrameToSourceFrame(timelineEnd, primary, canvas.fps),
    )

    store.setSolving(true)
    store.setProgress({
      stage: 'extracting',
      progress: 0.25,
      trackCount: 0,
      solvedFrames: 0,
      totalFrames: endFrame - startFrame + 1,
      rmsErrorPx: 0,
    })
    try {
      const solve = await tracker.solveCameraTrack({
        mediaPath,
        startFrame,
        endFrame,
        config: {
          focalMode:
            store.focalMode === 'fixedMm'
              ? { mode: 'fixedMm', focalLengthMm: store.fixedFocalMm }
              : { mode: 'auto' },
        },
      })
      const mapFrame = (srcFrame: number) => sourceFrameToTimelineFrame(srcFrame, primary, canvas.fps)
      store.setSolve({
        width: solve.width,
        height: solve.height,
        startFrame: mapFrame(solve.startFrame),
        focalLengthPx: solve.focalLengthPx,
        focalLengthMm: solve.focalLengthMm,
        filmSizeMm: solve.filmSizeMm,
        principalPoint: [solve.principalPoint[0], solve.principalPoint[1]],
        rmsReprojectionErrorPx: solve.rmsReprojectionErrorPx,
        extractedTrackCount: solve.extractedTrackCount,
        poses: solve.poses.map((p) => ({
          frame: mapFrame(p.frame),
          position: [p.position[0], p.position[1], p.position[2]],
          orientation: [p.orientation[0], p.orientation[1], p.orientation[2]],
          rotationW2c: [...p.rotationW2c],
          translationW2c: [p.translationW2c[0], p.translationW2c[1], p.translationW2c[2]],
          reprojectionRmsPx: p.reprojectionRmsPx,
          inlierCount: p.inlierCount,
        })),
        points3d: solve.points3d.map((pt) => ({
          id: pt.id,
          position: [pt.position[0], pt.position[1], pt.position[2]],
          meanReprojectionErrorPx: pt.meanReprojectionErrorPx,
          observations: pt.observations.map((obs) => ({
            frame: mapFrame(obs.frame),
            position: [obs.position[0], obs.position[1]],
            reprojectionErrorPx: obs.reprojectionErrorPx,
          })),
        })),
        estimatedMemoryBytes: solve.estimatedMemoryBytes,
      })
    } catch (err) {
      store.setError(err instanceof Error ? err.message : String(err))
    } finally {
      store.setSolving(false)
      store.setProgress(null)
    }
  }, [canvas.fps, primary, resolveMediaPath, t])

  const handleCameraTrackerAction = useCallback(
    async (action: CameraTrackerContextAction, selectedPointIds: number[]) => {
      if (!primary) return
      const store = useCameraTrackerStore.getState()
      const solve = store.solve
      const tracker = getHostBridge()?.tracker
      if (!solve || !tracker) return
      try {
        const result = await tracker.computeGroundPlane({
          solve: {
            width: solve.width,
            height: solve.height,
            startFrame: solve.startFrame,
            focalLengthPx: solve.focalLengthPx,
            focalLengthMm: solve.focalLengthMm,
            filmSizeMm: solve.filmSizeMm,
            principalPoint: solve.principalPoint,
            rmsReprojectionErrorPx: solve.rmsReprojectionErrorPx,
            extractedTrackCount: solve.extractedTrackCount,
            poses: solve.poses.map((p) => ({
              frame: p.frame,
              position: p.position,
              orientation: p.orientation,
              rotationW2c: [
                p.rotationW2c[0] ?? 1,
                p.rotationW2c[1] ?? 0,
                p.rotationW2c[2] ?? 0,
                p.rotationW2c[3] ?? 0,
                p.rotationW2c[4] ?? 1,
                p.rotationW2c[5] ?? 0,
                p.rotationW2c[6] ?? 0,
                p.rotationW2c[7] ?? 0,
                p.rotationW2c[8] ?? 1,
              ],
              translationW2c: p.translationW2c,
              reprojectionRmsPx: p.reprojectionRmsPx,
              inlierCount: p.inlierCount,
            })),
            points3d: solve.points3d,
            estimatedMemoryBytes: solve.estimatedMemoryBytes,
          },
          pointIds: selectedPointIds,
          alignSolve: true,
        })
        const plane = 'plane' in result ? result.plane : result
        const spawnTarget = buildCameraSolveSpawnTarget(action, primary.trackId, plane.origin)
        const compositionId =
          useCompositionNavigationStore.getState().activeCompositionId ?? undefined

        const cmd: EditorCommand = {
          op: 'applyCameraSolve',
          ...(compositionId ? { composition_id: compositionId } : {}),
          camera_id: `tracked-cam-${Date.now().toString(36)}`,
          camera_name: 'Tracked Camera',
          track_id: primary.trackId,
          from: primary.from,
          duration_in_frames: Math.max(1, primary.durationInFrames),
          focal_length_mm: solve.focalLengthMm,
          film_size_mm: solve.filmSizeMm,
          keyframes: solve.poses.map((p) => ({
            frame: p.frame,
            position: p.position,
            orientation: p.orientation,
          })),
          spawn_target: spawnTarget,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_CAMERA_SOLVE', payload: { itemId: primary.id } })
      } catch (err) {
        store.setError(err instanceof Error ? err.message : String(err))
      }
    },
    [primary],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('tracker.title')}
      icon={Crosshair}
      defaultOpen={warpActive || trackerActive || cameraTrackerActive}
    >
      <div className="space-y-2 px-1 py-1" data-testid="clip-vfx-tracking-warp-section">
        <div className="flex flex-wrap gap-1">
          <Button
            type="button"
            size="sm"
            variant={warpActive ? 'secondary' : 'outline'}
            className="h-6 gap-1 px-2 text-[11px]"
            data-testid="vfx-toggle-warp-btn"
            onClick={() => {
              const store = usePuppetWarpStore.getState()
              if (store.isActive) store.stopSession()
              else store.startSession(primary.id)
            }}
          >
            <Pin className="h-3 w-3" />
            {t('puppet.title')}
          </Button>
          <Button
            type="button"
            size="sm"
            variant={trackerActive ? 'secondary' : 'outline'}
            className="h-6 gap-1 px-2 text-[11px]"
            data-testid="vfx-toggle-tracker2d-btn"
            onClick={() => {
              const store = useTrackerStore.getState()
              if (store.isActive) store.stopSession()
              else store.startSession(primary.id, projectSize)
            }}
          >
            <Crosshair className="h-3 w-3" />
            {t('tracker.title')}
          </Button>
          <Button
            type="button"
            size="sm"
            variant={cameraTrackerActive ? 'secondary' : 'outline'}
            className="h-6 gap-1 px-2 text-[11px]"
            data-testid="vfx-toggle-camera-tracker-btn"
            onClick={() => {
              const store = useCameraTrackerStore.getState()
              if (store.isActive) store.stopSession()
              else store.startSession(primary.id)
            }}
          >
            <Video className="h-3 w-3" />
            {t('cameraTracker.title')}
          </Button>
        </div>

        {warpActive && <WarpInspector />}

        {trackerActive && (
          <TrackerControls
            projectSize={projectSize}
            spatialEffects={spatialEffects}
            onTrack={(dir) => {
              void handleTrack2D(dir)
            }}
            onStep={handleStep2D}
            onApply={handleApply2D}
          />
        )}

        {cameraTrackerActive && (
          <CameraTrackerPanel
            onTrackCamera={() => {
              void handleTrackCamera()
            }}
            onAction={(action, ids) => {
              void handleCameraTrackerAction(action, ids)
            }}
          />
        )}
      </div>
    </PropertySection>
  )
})
