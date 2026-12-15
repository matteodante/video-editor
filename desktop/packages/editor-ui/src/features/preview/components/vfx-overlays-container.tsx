import { memo, useEffect, useMemo, useRef } from 'react'
import type { EditorCommand } from '@editor/host-bridge'
import { createLogger } from '@/shared/logging/logger'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/preview/deps/timeline-store'
import type { CoordinateParams } from '../types/gizmo'
import { useExclusiveCanvasEditor } from '../hooks/use-exclusive-canvas-editor'
import { PuppetOverlay, usePuppetWarpStore } from './puppet'
import { TrackerOverlay, useTrackerStore } from './tracker'
import { CameraTrackerOverlay, useCameraTrackerStore } from './camera-tracker'
import {
  CameraViewSwitcher,
  ViewportGizmo3D,
  hydrateTransform3DFromRecord,
  useScene3DViewportStore,
} from './gizmos3d'

const logger = createLogger('VfxOverlays')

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
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const selectedItemId = useSelectionStore((s) => s.selectedItemIds[0] ?? null)

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const items = useItemsStore((s) => s.items)
  const rootCameras = useTimelineSettingsStore((s) => s.rootCameras)
  const activeComp = useCompositionsStore((s) =>
    activeCompositionId ? s.compositionById[activeCompositionId] : undefined,
  )

  const viewPreset = useScene3DViewportStore((s) => s.viewPreset)
  const layoutMode = useScene3DViewportStore((s) => s.layoutMode)
  const gizmoMode = useScene3DViewportStore((s) => s.gizmoMode)
  const cameraNavMode = useScene3DViewportStore((s) => s.cameraNavMode)
  const customOrbit = useScene3DViewportStore((s) => s.customOrbit)
  const activeCamera = useScene3DViewportStore((s) => s.activeCamera)
  const layerTransformsByItemId = useScene3DViewportStore((s) => s.layerTransformsByItemId)
  const isDragging3DRef = useRef(false)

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

  const hydratedSelectedTransform3D = useMemo(
    () => (selectedRawItem ? hydrateTransform3DFromRecord(selectedRawItem) : undefined),
    [selectedRawItem],
  )

  useEffect(() => {
    if (!selectedItemId || !hydratedSelectedTransform3D || isDragging3DRef.current) return
    const current = useScene3DViewportStore.getState().layerTransformsByItemId[selectedItemId]
    if (
      current &&
      current.is3d === hydratedSelectedTransform3D.is3d &&
      current.collapseTransformations === hydratedSelectedTransform3D.collapseTransformations &&
      current.position[0] === hydratedSelectedTransform3D.position[0] &&
      current.position[1] === hydratedSelectedTransform3D.position[1] &&
      current.position[2] === hydratedSelectedTransform3D.position[2] &&
      current.anchor[0] === hydratedSelectedTransform3D.anchor[0] &&
      current.anchor[1] === hydratedSelectedTransform3D.anchor[1] &&
      current.anchor[2] === hydratedSelectedTransform3D.anchor[2] &&
      current.scale[0] === hydratedSelectedTransform3D.scale[0] &&
      current.scale[1] === hydratedSelectedTransform3D.scale[1] &&
      current.scale[2] === hydratedSelectedTransform3D.scale[2] &&
      current.rotation[0] === hydratedSelectedTransform3D.rotation[0] &&
      current.rotation[1] === hydratedSelectedTransform3D.rotation[1] &&
      current.rotation[2] === hydratedSelectedTransform3D.rotation[2] &&
      current.orientation[0] === hydratedSelectedTransform3D.orientation[0] &&
      current.orientation[1] === hydratedSelectedTransform3D.orientation[1] &&
      current.orientation[2] === hydratedSelectedTransform3D.orientation[2]
    ) {
      return
    }
    useScene3DViewportStore.getState().setLayerTransform(selectedItemId, hydratedSelectedTransform3D)
  }, [hydratedSelectedTransform3D, selectedItemId])

  const baseSelectedTransform3D = selectedItemId
    ? (layerTransformsByItemId[selectedItemId] ?? hydratedSelectedTransform3D)
    : undefined
  const selectedItem2D = useMemo(
    () => (selectedItemId ? items.find((item) => item.id === selectedItemId) : undefined),
    [items, selectedItemId],
  )
  const displayOrigin3D = useMemo<readonly [number, number, number] | undefined>(() => {
    if (!baseSelectedTransform3D?.is3d) return undefined
    const x2d = selectedItem2D?.transform?.x ?? 0
    const y2d = selectedItem2D?.transform?.y ?? 0
    const [px, py, pz] = baseSelectedTransform3D.position
    const resolvedX = px === 0 && x2d !== 0 ? x2d : px
    const resolvedY = py === 0 && y2d !== 0 ? y2d : py
    return [resolvedX, resolvedY, pz] as const
  }, [baseSelectedTransform3D, selectedItem2D?.transform?.x, selectedItem2D?.transform?.y])
  const suppressGizmo3D =
    isExclusiveCanvasEditorActive || puppetActive || trackerActive || cameraTrackerActive || isPlaying

  const hasAny3DLayer = useMemo(() => {
    if (activeCamera) return true
    const scopeCameras = activeCompositionId ? (activeComp?.cameras ?? []) : rootCameras
    if (scopeCameras.length > 0) return true
    if (Object.values(layerTransformsByItemId).some((tr) => tr.is3d)) return true
    return scopeRawItems.some((raw) => hydrateTransform3DFromRecord(raw).is3d)
  }, [activeCamera, activeComp?.cameras, activeCompositionId, layerTransformsByItemId, rootCameras, scopeRawItems])
  const show3dOverlays = hasAny3DLayer && !suppress3dOverlays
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
      {show3dOverlays && (
        <div
          className="pointer-events-auto absolute top-2 left-1/2 z-[55] -translate-x-1/2"
          data-testid="preview-camera-view-switcher-host"
          data-gizmo="3d"
          onMouseDown={(e) => e.stopPropagation()}
          onClick={(e) => e.stopPropagation()}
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

      {show3dOverlays && !suppressGizmo3D && selectedItemId && baseSelectedTransform3D?.is3d && (
        <div className="pointer-events-none absolute inset-0 z-50">
          <ViewportGizmo3D
            key={selectedItemId}
            viewportSize={[playerSize.width, playerSize.height]}
            canvasSize={[projectSize.width, projectSize.height]}
            viewPreset={viewPreset}
            gizmoMode={gizmoMode}
            cameraNavMode={cameraNavMode}
            transform={baseSelectedTransform3D}
            displayOrigin={displayOrigin3D}
            activeCamera={activeCamera ?? undefined}
            customOrbit={customOrbit}
            onDragActiveChange={(active) => {
              isDragging3DRef.current = active
            }}
            onDragCancel={() => {
              const doc = useSessionStore.getState().lastCommittedDoc
              const compId = useCompositionNavigationStore.getState().activeCompositionId
              const rawItems = doc
                ? (compId
                    ? doc.timeline.compositions?.find((comp) => comp.id === compId)?.items
                    : doc.timeline.items)
                : undefined
              const latestRaw =
                Array.isArray(rawItems)
                  ? rawItems.find((entry) => entry.id === selectedItemId)
                  : undefined
              const latest = latestRaw
                ? hydrateTransform3DFromRecord(latestRaw)
                : hydratedSelectedTransform3D
              if (latest) {
                useScene3DViewportStore.getState().setLayerTransform(selectedItemId, latest)
              }
            }}
            onTransformPreview={(next) => {
              useScene3DViewportStore.getState().setLayerTransform(selectedItemId, next)
            }}
            onTransformChange={(next) => {
              useScene3DViewportStore.getState().setLayerTransform(selectedItemId, next)
              const activeCompositionId =
                useCompositionNavigationStore.getState().activeCompositionId ?? undefined
              const cmd: EditorCommand = {
                op: 'setTransform3d',
                ...(activeCompositionId ? { composition_id: activeCompositionId } : {}),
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
