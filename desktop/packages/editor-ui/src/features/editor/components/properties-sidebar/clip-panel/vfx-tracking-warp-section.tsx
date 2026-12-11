import { memo, useCallback, useRef } from 'react'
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
import { usePlaybackStore } from '@/shared/state/playback'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import {
  CameraTrackerPanel,
  TrackerControls,
  WarpInspector,
  useCameraTrackerStore,
  usePuppetWarpStore,
  useTrackerStore,
  type CameraTrackerContextAction,
  type TrackerBindTarget,
  type TrackerDirection,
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

export const VfxTrackingWarpSection = memo(function VfxTrackingWarpSection({
  items,
  canvas,
}: VfxTrackingWarpSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const mediaById = useMediaLibraryStore((s) => s.mediaById)

  const warpActive = usePuppetWarpStore((s) => s.isActive)
  const trackerActive = useTrackerStore((s) => s.isActive)
  const cameraTrackerActive = useCameraTrackerStore((s) => s.isActive)

  const lastPointCurveRef = useRef<PointTrackCurve | TwoPointTrackCurve | null>(null)
  const lastPlanarCurveRef = useRef<PlanarTrackCurve | null>(null)
  const lastMaskCurveRef = useRef<MaskTrackCurve | null>(null)

  const projectSize = { width: canvas.width, height: canvas.height }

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
      const refFrame = usePlaybackStore.getState().currentFrame
      const startFrame = Math.max(0, primary.from)
      const endFrame = Math.max(startFrame + 1, primary.from + primary.durationInFrames - 1)
      store.setTrackingStatus(true, refFrame)
      try {
        if (store.mode === 'point' || store.mode === 'two-point') {
          const curve = await tracker.trackPoint({
            mediaPath,
            startFrame,
            endFrame,
            referenceFrame: refFrame,
            position: store.pointA.center,
            secondaryPosition: store.mode === 'two-point' ? store.pointB.center : null,
            direction,
          })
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
          const curve = await tracker.trackPlanar({
            mediaPath,
            startFrame,
            endFrame,
            referenceFrame: refFrame,
            quad: [
              store.planarQuad.topLeft,
              store.planarQuad.topRight,
              store.planarQuad.bottomRight,
              store.planarQuad.bottomLeft,
            ],
            direction,
          })
          lastPlanarCurveRef.current = curve
          store.setTrackedSamples(
            curve.samples.map((s) => ({
              frame: s.frame,
              confidence: s.confidence,
              occluded: s.occluded,
            })),
          )
        } else {
          const q = store.planarQuad
          const vertices = [q.topLeft, q.topRight, q.bottomRight, q.bottomLeft].map((pos) => ({
            position: pos,
            inHandle: [0, 0] as readonly [number, number],
            outHandle: [0, 0] as readonly [number, number],
          }))
          const curve = await tracker.trackMask({
            mediaPath,
            startFrame,
            endFrame,
            referenceFrame: refFrame,
            vertices,
            direction,
          })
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
    [primary, resolveMediaPath, t],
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
      if ((store.mode === 'point' || store.mode === 'two-point') && lastPointCurveRef.current) {
        const curve = lastPointCurveRef.current
        const cmd: EditorCommand = {
          op: 'applyPointTrack',
          item_id: targetId,
          track: isTwoPointCurve(curve)
            ? { source: 'twoPoint', ...curve }
            : { source: 'single', ...curve },
          target:
            bindTarget === 'stabilize'
              ? { kind: 'stabilize', stabilizePosition: true }
              : { kind: 'transform', applyPosition: true },
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_POINT_TRACK', payload: { itemId: targetId } })
      } else if (store.mode === 'planar' && lastPlanarCurveRef.current) {
        const cmd: EditorCommand = {
          op: 'applyPlanarTrack',
          item_id: targetId,
          curve: lastPlanarCurveRef.current,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_PLANAR_TRACK', payload: { itemId: targetId } })
      } else if (store.mode === 'mask' && lastMaskCurveRef.current) {
        const cmd: EditorCommand = {
          op: 'applyMaskTrack',
          item_id: targetId,
          curve: lastMaskCurveRef.current,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(cmd, { type: 'APPLY_MASK_TRACK', payload: { itemId: targetId } })
      }
    },
    [primary],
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
    const startFrame = Math.max(0, primary.from)
    const endFrame = Math.max(startFrame + 1, primary.from + primary.durationInFrames - 1)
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
      store.setSolve({
        width: solve.width,
        height: solve.height,
        startFrame: solve.startFrame,
        focalLengthPx: solve.focalLengthPx,
        focalLengthMm: solve.focalLengthMm,
        filmSizeMm: solve.filmSizeMm,
        principalPoint: [solve.principalPoint[0], solve.principalPoint[1]],
        rmsReprojectionErrorPx: solve.rmsReprojectionErrorPx,
        extractedTrackCount: solve.extractedTrackCount,
        poses: solve.poses.map((p) => ({
          frame: p.frame,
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
            frame: obs.frame,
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
  }, [primary, resolveMediaPath, t])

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
        const spawnTarget =
          action === 'createTextAndCamera'
            ? {
                id: `spawn-${Date.now().toString(36)}`,
                trackId: primary.trackId,
                kind: { kind: 'text' as const },
                position: plane.origin,
                orientation: [0, 0, 0] as readonly [number, number, number],
                scale: [1, 1, 1] as readonly [number, number, number],
              }
            : action === 'createShadowCatcher'
              ? {
                  id: `spawn-${Date.now().toString(36)}`,
                  trackId: primary.trackId,
                  kind: { kind: 'shadowCatcher' as const },
                  position: plane.origin,
                  orientation: [0, 0, 0] as readonly [number, number, number],
                  scale: [1, 1, 1] as readonly [number, number, number],
                }
              : action === 'createNullAndCamera'
                ? {
                    id: `spawn-${Date.now().toString(36)}`,
                    trackId: primary.trackId,
                    kind: { kind: 'null' as const },
                    position: plane.origin,
                    orientation: [0, 0, 0] as readonly [number, number, number],
                    scale: [1, 1, 1] as readonly [number, number, number],
                  }
                : null

        const cmd: EditorCommand = {
          op: 'applyCameraSolve',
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
