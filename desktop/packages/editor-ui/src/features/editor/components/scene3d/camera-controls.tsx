import { useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronLeft, ChevronRight, Spline, Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Scene3DInspector, showSceneEdit, storeSceneEdit, useScene3DViewportStore } from '@/features/editor/deps/preview'
import {
  CAMERA_ANIMATABLE_PROPERTIES,
  KeyframeToggle,
  focalToZoom,
  useSessionEvaluatedItem,
} from '@/features/editor/deps/keyframes'
import { useKeyframesStore, useSessionStore } from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import type { AnimatableProperty } from '@/types/keyframe'
import { useOpenCanvas } from '../properties-sidebar/clip-panel/use-open-canvas'
import { cameraAtFrame, cameraAtPlayhead, cameraEditCommands, frameInCamera } from './camera-edit'
import type { SceneCamera } from './hydrate-scene'
import { SceneParentSelect, SceneSpanFields, type SceneParent } from './scene-object-fields'

interface CameraControlsProps {
  cameras: readonly SceneCamera[]
  /** The 3D layers that can carry the camera. */
  parents: readonly SceneParent[]
  compositionId: string | null
}

export function CameraControls({ cameras, parents, compositionId }: CameraControlsProps) {
  const { t } = useTranslation()
  const selectedId = useSelectionStore((s) =>
    s.selectedSceneObject?.kind === 'camera' ? s.selectedSceneObject.id : null,
  )
  const frame = usePlaybackStore((s) => (s.isPlaying ? null : s.currentFrame))
  const camera =
    cameras.find((entry) => entry.id === selectedId) ??
    (frame === null ? undefined : cameraAtFrame(cameras, frame)) ??
    cameras[0] ??
    null
  if (!camera) return null

  return (
    <section className="space-y-1.5 border-t border-border/60 pt-2" data-testid="scene3d-cameras">
      <div className="flex items-center gap-1.5">
        {cameras.length > 1 ? (
          <select
            aria-label={t('scene3d.inspector.cameraTitle')}
            data-testid="scene3d-camera-select"
            value={camera.id}
            onChange={(event) => selectCamera(event.target.value)}
            className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px]"
          >
            {cameras.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.name}
              </option>
            ))}
          </select>
        ) : (
          <h3 className="flex-1 truncate text-xs font-semibold">
            {t('scene3d.inspector.cameraTitle')}
          </h3>
        )}
        <CameraKeyButtons camera={camera} />
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className="h-6 w-6"
          aria-label={t('scene3d.inspector.removeCamera')}
          title={t('scene3d.inspector.removeCamera')}
          data-testid="scene3d-remove-camera-btn"
          onClick={() => {
            void useSessionStore.getState().dispatchCommand(
              {
                op: 'removeCamera',
                ...(compositionId ? { composition_id: compositionId } : {}),
                camera_id: camera.id,
              },
              { type: 'REMOVE_CAMERA' },
            )
          }}
        >
          <Trash2 className="h-3 w-3" />
        </Button>
      </div>
      <CameraFields
        // Each composition can have a camera with the same id.
        key={`${compositionId ?? ''}/${camera.id}`}
        stored={camera}
        parents={parents}
        compositionId={compositionId}
      />
    </section>
  )
}

function selectCamera(id: string): void {
  useSelectionStore.getState().selectSceneObject({ kind: 'camera', id })
}

/** Goes from key to key, and opens the timeline's keyframe panel on this camera. */
function CameraKeyButtons({ camera }: { camera: SceneCamera }) {
  const { t } = useTranslation()
  const { id, from } = camera
  const lanes = useKeyframesStore((s) => s.keyframesByItemId[id]?.properties)
  const frame = usePlaybackStore((s) => (s.isPlaying ? null : s.currentFrame))
  const isShown = useSelectionStore(
    (s) =>
      s.editKeyframePanelOpen &&
      s.selectedSceneObject?.kind === 'camera' &&
      s.selectedSceneObject.id === id,
  )
  const frames = useMemo(
    () =>
      (lanes ?? [])
        .flatMap((lane) => lane.keyframes.map((keyframe) => from + keyframe.frame))
        .toSorted((a, b) => a - b),
    [from, lanes],
  )
  const previous = frame === null ? undefined : frames.findLast((at) => at < frame)
  const next = frame === null ? undefined : frames.find((at) => at > frame)
  const seek = (at: number | undefined) => {
    if (at !== undefined) usePlaybackStore.getState().setCurrentFrame(at)
  }

  return (
    <div className="flex shrink-0 items-center">
      {frames.length > 0 && (
        <>
          <Button
            type="button"
            size="icon"
            variant="ghost"
            className="h-6 w-5"
            data-testid="scene3d-camera-previous-key"
            disabled={previous === undefined}
            aria-label={t('timeline.keyframeEditor.editLane.previous')}
            title={t('timeline.keyframeEditor.editLane.previous')}
            onClick={() => seek(previous)}
          >
            <ChevronLeft className="h-3 w-3" />
          </Button>
          <Button
            type="button"
            size="icon"
            variant="ghost"
            className="h-6 w-5"
            data-testid="scene3d-camera-next-key"
            disabled={next === undefined}
            aria-label={t('timeline.keyframeEditor.editLane.next')}
            title={t('timeline.keyframeEditor.editLane.next')}
            onClick={() => seek(next)}
          >
            <ChevronRight className="h-3 w-3" />
          </Button>
        </>
      )}
      <Button
        type="button"
        size="icon"
        variant={isShown ? 'secondary' : 'ghost'}
        className="h-6 w-6"
        data-testid="scene3d-camera-show-keyframes"
        aria-pressed={isShown}
        aria-label={t('timeline.keyframeEditor.editLane.show')}
        title={t('timeline.keyframeEditor.editLane.show')}
        onClick={() => {
          if (!isShown) selectCamera(id)
          useSelectionStore.getState().setEditKeyframePanelOpen(!isShown)
        }}
      >
        <Spline className="h-3 w-3" />
      </Button>
    </div>
  )
}

function CameraFields({
  stored,
  parents,
  compositionId,
}: {
  stored: SceneCamera
  parents: readonly SceneParent[]
  compositionId: string | null
}) {
  const { width: canvasWidth } = useOpenCanvas()
  const frame = usePlaybackStore((s) => s.currentFrame)
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const keyframes = useKeyframesStore((s) => s.keyframesByItemId[stored.id])
  const revision = useSessionStore((s) => s.revision)
  const livePreviewCommand = useScene3DViewportStore((s) =>
    s.liveEdit?.revision === revision && s.liveEdit.compositionId === compositionId
      ? s.liveEdit.command
      : null,
  )
  const shownFrame = frameInCamera(stored, frame)
  const evaluated = useSessionEvaluatedItem(
    isPlaying ? null : stored.id,
    shownFrame,
    CAMERA_ANIMATABLE_PROPERTIES,
    livePreviewCommand,
  )
  const atPlayhead = useMemo(
    () =>
      cameraAtPlayhead({ camera: stored, frame: shownFrame, evaluated, keyframes, canvasWidth }),
    [canvasWidth, evaluated, keyframes, shownFrame, stored],
  )
  // The edit shows at once and gives way to the engine's answer about it, not about an earlier one.
  const [pending, setPending] = useState<{
    frame: number
    camera: SceneCamera
    storedAt: number | null
  } | null>(null)
  const isStored = pending !== null && pending.storedAt !== null
  const isAnswered =
    isStored && (evaluated !== null || isPlaying || revision !== pending.storedAt)
  useEffect(() => {
    if (isAnswered) setPending(null)
  }, [isAnswered])
  const shown = pending?.frame === frame ? pending.camera : atPlayhead

  const handleChange = useCallback(
    (changed: Partial<SceneCamera>, preview = false) => {
      const { flush, submitTypedCommand } = useSessionStore.getState()
      const next = { ...shown, ...changed }
      const commands = cameraEditCommands({ shown, next, frame, canvasWidth, compositionId })
      const sceneEdit = {
        commands,
        store: () => submitTypedCommand(commands, { type: 'UPDATE_CAMERA' }),
      }
      if (preview) return showSceneEdit(sceneEdit, compositionId)
      if (commands.length === 0) return
      const edit = { frame, camera: next, storedAt: null }
      setPending(edit)
      storeSceneEdit(sceneEdit)
      void flush().then(() =>
        setPending((current) =>
          current === edit ? { ...edit, storedAt: useSessionStore.getState().revision } : current,
        ),
      )
    },
    [canvasWidth, compositionId, frame, shown],
  )
  const { id, from, durationInFrames, filmSizeMm } = stored
  const renderKeyframeToggle = useCallback(
    (property: AnimatableProperty, value: number) => (
      <KeyframeToggle
        itemIds={[id]}
        bounds={{ from, durationInFrames }}
        property={property}
        currentValue={
          property === 'cameraZoom' ? focalToZoom(value, filmSizeMm, canvasWidth) : value
        }
        className="h-4 w-4"
      />
    ),
    [canvasWidth, durationInFrames, filmSizeMm, from, id],
  )

  return (
    <>
      <Scene3DInspector
        camera={shown}
        onCameraChange={handleChange}
        renderKeyframeToggle={renderKeyframeToggle}
      />
      <div className="flex flex-col gap-2 px-2 pb-1 text-xs">
        <SceneSpanFields span={shown} testIdPrefix="scene3d-cam" onChange={handleChange} />
        <SceneParentSelect
          value={shown.parentId}
          parents={parents}
          testId="scene3d-cam-parent-select"
          onChange={(parentId) => handleChange({ parentId })}
        />
      </div>
    </>
  )
}
