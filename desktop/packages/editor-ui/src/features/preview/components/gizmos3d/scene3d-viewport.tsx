import { useEffect, useMemo, useRef } from 'react'
import { createLogger } from '@/shared/logging/logger'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { useResolvedPlaybackFrame } from '@/shared/state/playback/use-resolved-playback-frame'
import {
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
} from '@/features/preview/deps/timeline-store'
import { CameraViewSwitcher, type SteeredCamera } from './camera-view-switcher'
import { transform3dAtPlayhead, transform3dEdit } from './layer3d-values'
import { isFlatView, type CameraViewPreset } from './math3d'
import { steerEdit } from './scene-commands'
import { editGesture, storeEdit } from './scene-edit'
import { useIsLayoutOutdated, useScene3dLayouts } from './scene-layout'
import { SceneObjects } from './scene-objects'
import {
  hydrateTransform3DFromRecord,
  useScene3DViewportStore,
  viewIdOf,
} from './scene3d-viewport-store'
import { SteerSurface } from './steer-surface'
import { ViewportGizmo3D } from './viewport-gizmo-3d'

const logger = createLogger('Scene3dViewport')

interface SceneRecord {
  readonly id: string
  readonly name?: unknown
  readonly trackId?: unknown
}

const records = (raw: unknown): readonly SceneRecord[] =>
  Array.isArray(raw)
    ? raw.filter((entry): entry is SceneRecord => typeof entry?.id === 'string')
    : []

function isLayer3d(raw: unknown): boolean {
  const type = (raw as { type?: unknown } | null)?.type
  return type === 'gltf' || type === 'gltfModel' || hydrateTransform3DFromRecord(raw).is3d
}

/**
 * The bar covers the top of the picture, so it stays away from a flat clip somebody works on. In
 * an inspection view it is the way back, and stays.
 */
export function showsSceneBar(options: {
  hasScene: boolean
  isBusy: boolean
  viewPreset: CameraViewPreset
  hasFlatSelection: boolean
}): boolean {
  const { hasScene, isBusy, viewPreset, hasFlatSelection } = options
  return hasScene && !isBusy && (viewPreset !== 'activeCamera' || !hasFlatSelection)
}

interface Scene3dViewportProps {
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  /** Another editor has the picture. */
  isCanvasTaken: boolean
}

/** Everything the preview shows over a 3D scene: the bar, the handles and the objects to grab. */
export function Scene3dViewport({ playerSize, projectSize, isCanvasTaken }: Scene3dViewportProps) {
  // The frame in the picture, which is not the playhead's while the timeline is being skimmed.
  const shownFrame = useResolvedPlaybackFrame()
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const selectedSceneObject = useSelectionStore((s) => s.selectedSceneObject)
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const itemById = useItemsStore((s) => s.itemById)
  const tracks = useItemsStore((s) => s.tracks)

  const viewPreset = useScene3DViewportStore((s) => s.viewPreset)
  const gizmoMode = useScene3DViewportStore((s) => s.gizmoMode)
  const viewTool = useScene3DViewportStore((s) => s.viewTool)
  const orbit = useScene3DViewportStore((s) => s.orbits[viewIdOf(compositionId, viewPreset)])
  const layoutsByItemId = useScene3DViewportStore((s) => s.layoutsByItemId)
  const layoutPreset = useScene3DViewportStore((s) => s.layoutSource?.viewPreset)
  const activeCameraId = useScene3DViewportStore((s) => s.activeCameraId)

  const scene = useMemo(() => {
    const timeline = compositionId
      ? lastCommittedDoc?.timeline.compositions?.find((comp) => comp.id === compositionId)
      : lastCommittedDoc?.timeline
    return {
      items: records(timeline?.items),
      cameras: records(timeline?.cameras),
      lights: records(timeline?.lights),
    }
  }, [compositionId, lastCommittedDoc])
  const objects = useMemo(() => [...scene.cameras, ...scene.lights], [scene])
  const names = useMemo(
    () =>
      Object.fromEntries(
        objects.map(({ id, name }) => [id, typeof name === 'string' ? name : '']),
      ),
    [objects],
  )
  const lockedIds = useMemo(() => {
    const locked = new Set(tracks.filter((track) => track.locked).map((track) => track.id))
    return new Set(
      objects.filter(({ trackId }) => locked.has(trackId as string)).map(({ id }) => id),
    )
  }, [objects, tracks])
  const hasScene = useMemo(
    () => objects.length > 0 || scene.items.some(isLayer3d),
    [objects, scene.items],
  )

  const selectedItems = useMemo(
    () =>
      selectedItemIds
        .flatMap((id) => itemById[id] ?? [])
        .filter((candidate) => candidate.type !== 'audio'),
    [itemById, selectedItemIds],
  )
  const recordOf = (itemId: string | null) =>
    scene.items.find((entry) => entry.id === itemId) ?? null
  // The handles and the camera work on one layer, not on the first of several.
  const selectedItem = selectedItems.length === 1 ? selectedItems[0] : undefined
  const isItemLocked = tracks.some((track) => track.id === selectedItem?.trackId && track.locked)
  const selectedItemId = selectedItem?.id ?? null
  const selectedRecord = recordOf(selectedItemId)
  const selectedLayout = selectedItemId ? layoutsByItemId[selectedItemId] : undefined
  const isLayoutOutdated = useIsLayoutOutdated(selectedItemId)
  const playheadTransform = useMemo(
    () => (selectedRecord ? transform3dAtPlayhead(selectedRecord, selectedLayout) : undefined),
    [selectedLayout, selectedRecord],
  )
  const latestTransform = useScene3DViewportStore((s) =>
    selectedItemId ? s.layerTransformsByItemId[selectedItemId] : undefined,
  )
  const selectedTransform = latestTransform ?? playheadTransform
  const isLayerSelected = Boolean(selectedLayout && selectedTransform?.is3d)

  useEffect(() => {
    if (!selectedItemId || !playheadTransform || isLayoutOutdated) return
    useScene3DViewportStore.getState().setLayerTransform(selectedItemId, playheadTransform)
  }, [isLayoutOutdated, playheadTransform, selectedItemId])

  useScene3dLayouts({
    enabled: hasScene,
    paused: !isPlaying,
    frame: shownFrame,
    compositionId,
    viewPreset,
    orbit: viewPreset === 'activeCamera' ? undefined : orbit,
  })

  const isViewSetRef = useRef(false)
  useEffect(() => {
    const setCameraView = getHostBridge()?.playback?.setCameraView
    if (!setCameraView || (!hasScene && !isViewSetRef.current)) return
    isViewSetRef.current = hasScene
    const isInspecting = viewPreset !== 'activeCamera'
    void setCameraView(
      hasScene
        ? {
            viewPreset,
            customOrbit: isInspecting ? orbit : undefined,
            showCameraWireframe: isInspecting,
          }
        : null,
    ).catch((error) => {
      logger.warn('Failed to update live 3D camera view:', error)
    })
  }, [hasScene, orbit, viewPreset])
  useEffect(
    () => () => {
      if (!isViewSetRef.current) return
      isViewSetRef.current = false
      void getHostBridge()
        ?.playback?.setCameraView?.(null)
        .catch((error) => {
          logger.warn('Failed to clear live 3D camera view on unmount:', error)
        })
    },
    [],
  )

  const isBusy = isPlaying || isCanvasTaken
  if (!hasScene || isBusy) return null

  const viewportSize = [playerSize.width, playerSize.height] as const
  const scale = playerSize.width / projectSize.width
  const isCameraView = viewPreset === 'activeCamera'
  const camera: SteeredCamera = !activeCameraId
    ? 'none'
    : lockedIds.has(activeCameraId)
      ? 'locked'
      : 'ready'
  const canUseTool = isCameraView
    ? camera === 'ready'
    : viewTool !== 'roll' && viewTool !== 'look' && !(viewTool === 'orbit' && isFlatView(viewPreset))
  // A camera seen through its own lens has no on-screen handle. Offer direct steering instead.
  const selectedObject = !isCameraView && selectedSceneObject && !lockedIds.has(selectedSceneObject.id)
    ? selectedSceneObject.kind
    : null
  const showBar = showsSceneBar({
    hasScene,
    isBusy,
    viewPreset,
    hasFlatSelection: selectedItems.some(({ id }) => !isLayer3d(recordOf(id))),
  })

  const activeTool = showBar && canUseTool ? viewTool : null
  return (
    <>
      <SteerSurface
        tool={activeTool}
        viewPreset={viewPreset}
        compositionId={compositionId}
        canvasWidth={projectSize.width}
        scale={scale}
        cameraId={camera === 'ready' ? activeCameraId : null}
        pivotItemId={isLayerSelected ? selectedItemId : null}
      />

      {showBar && (
        <div
          className="pointer-events-auto absolute top-2 left-1/2 z-[45] -translate-x-1/2"
          data-testid="preview-camera-view-switcher-host"
          data-scene3d-bar=""
          data-gizmo="3d"
          onMouseDown={(e) => e.stopPropagation()}
          onClick={(e) => e.stopPropagation()}
        >
          <CameraViewSwitcher
            viewPreset={viewPreset}
            gizmoMode={gizmoMode}
            viewTool={activeTool}
            selected={isLayerSelected ? 'layer' : selectedObject}
            layerLocked={isItemLocked}
            pictureHeight={playerSize.height}
            camera={camera}
            onViewPresetChange={useScene3DViewportStore.getState().setViewPreset}
            onGizmoModeChange={useScene3DViewportStore.getState().setGizmoMode}
            onViewToolToggle={useScene3DViewportStore.getState().toggleViewTool}
            onFit={useScene3DViewportStore.getState().fitView}
            onLayerMove={(type) => {
              if (!activeCameraId || !selectedItemId) return
              const frame = usePlaybackStore.getState().currentFrame
              storeEdit(
                steerEdit(
                  { cameraId: activeCameraId, frame, compositionId },
                  { type, itemId: selectedItemId },
                ),
              )
            }}
          />
        </div>
      )}

      {!isCameraView && layoutPreset === viewPreset && (
        <SceneObjects
          viewportSize={viewportSize}
          scale={scale}
          viewPreset={viewPreset}
          gizmoMode={gizmoMode}
          frame={shownFrame}
          compositionId={compositionId}
          names={names}
          lockedIds={lockedIds}
        />
      )}

      {!activeTool && selectedItem && !isItemLocked && selectedLayout && selectedTransform?.is3d && (
        <div className="pointer-events-none absolute inset-0 z-[42]">
          <ViewportGizmo3D
            key={selectedItem.id}
            viewportSize={viewportSize}
            viewPreset={viewPreset}
            gizmoMode={gizmoMode}
            viewProj={selectedLayout.viewProj}
            pose={selectedTransform}
            beginDrag={(poseAt) => {
              const { setLayerTransform, forgetLayerTransform } =
                useScene3DViewportStore.getState()
              const frame = usePlaybackStore.getState().currentFrame
              const drag = editGesture((dx, dy) => {
                const next = { ...selectedTransform, ...poseAt(dx, dy) }
                setLayerTransform(selectedItem.id, next)
                return transform3dEdit({
                  item: selectedItem,
                  record: selectedRecord,
                  shown: selectedTransform,
                  next,
                  frame,
                  compositionId: compositionId ?? undefined,
                })
              }, compositionId)
              return {
                ...drag,
                cancel: () => {
                  drag.cancel()
                  forgetLayerTransform(selectedItem.id)
                },
              }
            }}
          />
        </div>
      )}
    </>
  )
}
