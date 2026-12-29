import { memo, useMemo } from 'react'
import { usePlaybackStore } from '@/shared/state/playback'
import type { CoordinateParams } from '../types/gizmo'
import { useExclusiveCanvasEditor } from '../hooks/use-exclusive-canvas-editor'
import { PuppetOverlay, usePuppetWarpStore } from './puppet'
import { TrackerOverlay, useTrackerStore } from './tracker'
import { CameraTrackerOverlay, useCameraTrackerStore } from './camera-tracker'
import { Scene3dViewport } from './gizmos3d'

export interface VfxOverlaysContainerProps {
  containerRect: DOMRect | null
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  zoom: number
  /** Suppresses 3D viewport chrome and gizmos (e.g. while Multicam Grid Monitor is active). */
  suppress3dOverlays?: boolean
}

export const VfxOverlaysContainer = memo(function VfxOverlaysContainer({
  containerRect,
  playerSize,
  projectSize,
  zoom,
  suppress3dOverlays = false,
}: VfxOverlaysContainerProps) {
  const puppetActive = usePuppetWarpStore((s) => s.isActive)
  const trackerActive = useTrackerStore((s) => s.isActive)
  const cameraTrackerActive = useCameraTrackerStore((s) => s.isActive)
  const { active: isExclusiveCanvasEditorActive } = useExclusiveCanvasEditor()
  const currentFrame = usePlaybackStore((s) => (cameraTrackerActive ? s.currentFrame : 0))

  const coordParams: CoordinateParams | null = useMemo(
    () =>
      containerRect
        ? {
            containerRect,
            playerSize,
            projectSize,
            zoom,
          }
        : null,
    [containerRect, playerSize, projectSize, zoom],
  )

  return (
    <>
      {!suppress3dOverlays && (
        <Scene3dViewport
          playerSize={playerSize}
          projectSize={projectSize}
          isCanvasTaken={
            isExclusiveCanvasEditorActive || puppetActive || trackerActive || cameraTrackerActive
          }
        />
      )}

      {puppetActive && coordParams && <PuppetOverlay coordParams={coordParams} playerSize={playerSize} />}

      {trackerActive && coordParams && <TrackerOverlay coordParams={coordParams} playerSize={playerSize} />}

      {cameraTrackerActive && coordParams && (
        <CameraTrackerOverlay
          coordParams={coordParams}
          playerSize={playerSize}
          currentFrame={currentFrame}
        />
      )}
    </>
  )
})
