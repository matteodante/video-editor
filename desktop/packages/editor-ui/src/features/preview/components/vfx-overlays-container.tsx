import { memo, useMemo } from 'react'
import type { EditorCommand } from '@editor/host-bridge'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSessionStore } from '@/features/preview/deps/timeline-store'
import type { CoordinateParams } from '../types/gizmo'
import { PuppetOverlay, usePuppetWarpStore } from './puppet'
import { TrackerOverlay, useTrackerStore } from './tracker'
import { CameraTrackerOverlay, useCameraTrackerStore } from './camera-tracker'
import {
  CameraViewSwitcher,
  ViewportGizmo3D,
  useScene3DViewportStore,
} from './gizmos3d'

export interface VfxOverlaysContainerProps {
  containerRect: DOMRect | null
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  zoom: number
}

export const VfxOverlaysContainer = memo(function VfxOverlaysContainer({
  containerRect,
  playerSize,
  projectSize,
  zoom,
}: VfxOverlaysContainerProps) {
  const puppetActive = usePuppetWarpStore((s) => s.isActive)
  const trackerActive = useTrackerStore((s) => s.isActive)
  const cameraTrackerActive = useCameraTrackerStore((s) => s.isActive)
  const currentFrame = usePlaybackStore((s) => s.currentFrame)
  const selectedItemId = useSelectionStore((s) => s.selectedItemIds[0] ?? null)

  const viewPreset = useScene3DViewportStore((s) => s.viewPreset)
  const layoutMode = useScene3DViewportStore((s) => s.layoutMode)
  const gizmoMode = useScene3DViewportStore((s) => s.gizmoMode)
  const cameraNavMode = useScene3DViewportStore((s) => s.cameraNavMode)
  const customOrbit = useScene3DViewportStore((s) => s.customOrbit)
  const activeCamera = useScene3DViewportStore((s) => s.activeCamera)
  const layerTransformsByItemId = useScene3DViewportStore((s) => s.layerTransformsByItemId)

  const selectedTransform3D = selectedItemId ? layerTransformsByItemId[selectedItemId] : undefined
  const hasAny3DLayer = useMemo(
    () =>
      Boolean(activeCamera) ||
      Object.values(layerTransformsByItemId).some((tr) => tr.is3d),
    [activeCamera, layerTransformsByItemId],
  )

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

  if (!puppetActive && !trackerActive && !cameraTrackerActive && !hasAny3DLayer) {
    return null
  }

  return (
    <>
      {hasAny3DLayer && (
        <div
          className="pointer-events-auto absolute top-2 left-1/2 z-20 -translate-x-1/2"
          data-testid="preview-camera-view-switcher-host"
        >
          <CameraViewSwitcher
            viewPreset={viewPreset}
            layoutMode={layoutMode}
            gizmoMode={gizmoMode}
            cameraNavMode={cameraNavMode}
            onViewPresetChange={(preset) => useScene3DViewportStore.getState().setViewPreset(preset)}
            onLayoutModeChange={(layout) => useScene3DViewportStore.getState().setLayoutMode(layout)}
            onGizmoModeChange={(mode) => useScene3DViewportStore.getState().setGizmoMode(mode)}
            onCameraNavModeChange={(mode) =>
              useScene3DViewportStore.getState().setCameraNavMode(mode)
            }
            onResetOrbit={() => useScene3DViewportStore.getState().resetOrbit()}
          />
        </div>
      )}

      {selectedItemId && selectedTransform3D?.is3d && (
        <div className="pointer-events-none absolute inset-0 z-10">
          <ViewportGizmo3D
            viewportSize={[playerSize.width, playerSize.height]}
            canvasSize={[projectSize.width, projectSize.height]}
            viewPreset={viewPreset}
            gizmoMode={gizmoMode}
            cameraNavMode={cameraNavMode}
            transform={selectedTransform3D}
            activeCamera={activeCamera ?? undefined}
            customOrbit={customOrbit}
            onTransformChange={(next) => {
              useScene3DViewportStore.getState().setLayerTransform(selectedItemId, next)
              const cmd: EditorCommand = {
                op: 'setTransform3d',
                item_id: selectedItemId,
                patch: {
                  position: next.position,
                  anchor: next.anchor,
                  scale: next.scale,
                  rotation: next.rotation,
                  orientation: next.orientation,
                  collapseTransformations: next.collapseTransformations,
                },
              }
              void useSessionStore
                .getState()
                .dispatchCommand(cmd, { type: 'SET_TRANSFORM_3D', payload: { itemId: selectedItemId } })
            }}
            onOrbitChange={(next) => useScene3DViewportStore.getState().setCustomOrbit(next)}
          />
        </div>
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
