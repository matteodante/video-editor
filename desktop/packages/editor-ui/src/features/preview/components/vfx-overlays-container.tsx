import { memo, useEffect, useMemo, useRef } from 'react'
import { createLogger } from '@/shared/logging/logger'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { useResolvedPlaybackFrame } from '@/shared/state/playback/use-resolved-playback-frame'
import {
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
} from '@/features/preview/deps/timeline-store'
import type { CoordinateParams } from '../types/gizmo'
import { useExclusiveCanvasEditor } from '../hooks/use-exclusive-canvas-editor'
import { PuppetOverlay, usePuppetWarpStore } from './puppet'
import { TrackerOverlay, useTrackerStore } from './tracker'
import { CameraTrackerOverlay, useCameraTrackerStore } from './camera-tracker'
import {
  CameraViewSwitcher,
  ViewportGizmo3D,
  commitTransform3d,
  hydrateTransform3DFromRecord,
  transform3dAtPlayhead,
  useIsLayoutOutdated,
  useScene3DViewportStore,
  useScene3dLayouts,
} from './gizmos3d'

const logger = createLogger('VfxOverlays')

function isGltfRecord(raw: unknown): boolean {
  const type = (raw as { type?: unknown } | null)?.type
  return type === 'gltf' || type === 'gltfModel'
}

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
  const currentFrame = usePlaybackStore((s) => s.currentFrame)
  // The frame in the picture, which is not the playhead's while the timeline is being skimmed.
  const shownFrame = useResolvedPlaybackFrame()
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const itemById = useItemsStore((s) => s.itemById)
  const tracks = useItemsStore((s) => s.tracks)

  const viewPreset = useScene3DViewportStore((s) => s.viewPreset)
  const gizmoMode = useScene3DViewportStore((s) => s.gizmoMode)
  const cameraNavMode = useScene3DViewportStore((s) => s.cameraNavMode)
  const customOrbit = useScene3DViewportStore((s) => s.customOrbit)
  const layoutsByItemId = useScene3DViewportStore((s) => s.layoutsByItemId)
  const layerTransformsByItemId = useScene3DViewportStore((s) => s.layerTransformsByItemId)
  const isDragging3DRef = useRef(false)
  // The handles move one layer: not the first of several, and none on a locked track.
  const selectedItem = useMemo(() => {
    const [item, another] = selectedItemIds
      .flatMap((id) => itemById[id] ?? [])
      .filter((candidate) => candidate.type !== 'audio')
    if (!item || another) return undefined
    return tracks.some((track) => track.id === item.trackId && track.locked) ? undefined : item
  }, [itemById, selectedItemIds, tracks])
  const selectedItemId = selectedItem?.id ?? null

  const scopeRawItems = useMemo(() => {
    if (!lastCommittedDoc) return []
    const rawList = activeCompositionId
      ? lastCommittedDoc.timeline.compositions?.find((comp) => comp.id === activeCompositionId)?.items
      : lastCommittedDoc.timeline.items
    return Array.isArray(rawList) ? rawList : []
  }, [activeCompositionId, lastCommittedDoc])

  const selectedRawItem = useMemo(() => {
    if (!selectedItemId) return null
    return scopeRawItems.find((entry) => entry.id === selectedItemId) ?? null
  }, [scopeRawItems, selectedItemId])

  const selectedLayout = selectedItemId ? layoutsByItemId[selectedItemId] : undefined
  const isLayoutOutdated = useIsLayoutOutdated(selectedItemId)
  const playheadTransform3D = useMemo(
    () => (selectedRawItem ? transform3dAtPlayhead(selectedRawItem, selectedLayout) : undefined),
    [selectedLayout, selectedRawItem],
  )

  useEffect(() => {
    if (!selectedItemId || !playheadTransform3D || isDragging3DRef.current || isLayoutOutdated) return
    useScene3DViewportStore.getState().setLayerTransform(selectedItemId, playheadTransform3D)
  }, [isLayoutOutdated, playheadTransform3D, selectedItemId])

  const selectedTransform3D = selectedItemId
    ? (layerTransformsByItemId[selectedItemId] ?? playheadTransform3D)
    : undefined
  const suppressGizmo3D =
    isExclusiveCanvasEditorActive || puppetActive || trackerActive || cameraTrackerActive || isPlaying

  const hasAny3DLayer = useMemo(
    () => scopeRawItems.some((raw) => hydrateTransform3DFromRecord(raw).is3d || isGltfRecord(raw)),
    [scopeRawItems],
  )
  const show3dOverlays = hasAny3DLayer && !suppress3dOverlays
  // The bar covers the top of the picture, so it waits for a layer to work on.
  const showCameraBar =
    show3dOverlays && (viewPreset !== 'activeCamera' || Boolean(selectedTransform3D?.is3d))
  useScene3dLayouts({
    enabled: show3dOverlays,
    paused: !isPlaying,
    frame: shownFrame,
    compositionId: activeCompositionId,
    viewPreset,
    customOrbit,
  })
  const showCameraWireframe = viewPreset !== 'activeCamera'
  const cameraViewAppliedRef = useRef(false)

  useEffect(() => {
    const setCameraView =
      typeof window !== 'undefined' ? window.editorHost?.playback?.setCameraView : undefined
    if (!setCameraView) return
    if (show3dOverlays) {
      cameraViewAppliedRef.current = true
      void setCameraView({
        viewPreset,
        customOrbit,
        showCameraWireframe,
      }).catch((error) => {
        logger.warn('Failed to update live 3D camera view:', error)
      })
    } else if (cameraViewAppliedRef.current) {
      cameraViewAppliedRef.current = false
      void setCameraView(null).catch((error) => {
        logger.warn('Failed to reset live 3D camera view:', error)
      })
    }
  }, [customOrbit, show3dOverlays, showCameraWireframe, viewPreset])

  useEffect(() => {
    return () => {
      if (!cameraViewAppliedRef.current) return
      cameraViewAppliedRef.current = false
      const setCameraView =
        typeof window !== 'undefined' ? window.editorHost?.playback?.setCameraView : undefined
      if (!setCameraView) return
      void setCameraView(null).catch((error) => {
        logger.warn('Failed to clear live 3D camera view on unmount:', error)
      })
    }
  }, [])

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

  if (!puppetActive && !trackerActive && !cameraTrackerActive && !show3dOverlays) {
    return null
  }

  return (
    <>
      {showCameraBar && (
        <div
          className="pointer-events-auto absolute top-2 left-1/2 z-[45] -translate-x-1/2"
          data-testid="preview-camera-view-switcher-host"
          data-gizmo="3d"
          onMouseDown={(e) => e.stopPropagation()}
          onClick={(e) => e.stopPropagation()}
        >
          <CameraViewSwitcher
            viewPreset={viewPreset}
            gizmoMode={gizmoMode}
            cameraNavMode={cameraNavMode}
            onViewPresetChange={(preset) => useScene3DViewportStore.getState().setViewPreset(preset)}
            onGizmoModeChange={(mode) => useScene3DViewportStore.getState().setGizmoMode(mode)}
            onCameraNavModeChange={(mode) =>
              useScene3DViewportStore.getState().setCameraNavMode(mode)
            }
            onResetOrbit={() => useScene3DViewportStore.getState().resetOrbit()}
          />
        </div>
      )}

      {show3dOverlays && !suppressGizmo3D && selectedItem && selectedLayout && selectedTransform3D?.is3d && (
        <div className="pointer-events-none absolute inset-0 z-[42]">
          <ViewportGizmo3D
            key={selectedItem.id}
            viewportSize={[playerSize.width, playerSize.height]}
            canvasSize={[projectSize.width, projectSize.height]}
            viewPreset={viewPreset}
            gizmoMode={gizmoMode}
            cameraNavMode={cameraNavMode}
            viewProj={selectedLayout.viewProj}
            transform={selectedTransform3D}
            customOrbit={customOrbit}
            onDragActiveChange={(active) => {
              isDragging3DRef.current = active
            }}
            onDragCancel={() => {
              if (playheadTransform3D) {
                useScene3DViewportStore
                  .getState()
                  .setLayerTransform(selectedItem.id, playheadTransform3D)
              }
            }}
            onTransformPreview={(next) => {
              useScene3DViewportStore.getState().setLayerTransform(selectedItem.id, next)
            }}
            onTransformChange={(next, initial) => {
              useScene3DViewportStore.getState().setLayerTransform(selectedItem.id, next)
              commitTransform3d({
                item: selectedItem,
                record: selectedRawItem,
                shown: initial,
                next,
                frame: usePlaybackStore.getState().currentFrame,
                compositionId: activeCompositionId ?? undefined,
              })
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
