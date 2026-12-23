import { useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Scene3DInspector, type Camera3DState } from '@/features/editor/deps/preview'
import { KeyframeToggle, useSessionEvaluatedItem } from '@/features/editor/deps/keyframes'
import { useProjectStore } from '@/features/editor/deps/projects'
import { useCompositionsStore, useSessionStore } from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import type { AnimatableProperty } from '@/types/keyframe'
import { CAMERA_PROPERTIES, cameraAtPlayhead, commitCamera, focalToZoom } from './camera-edit'
import { CameraKeyframeStrip } from './camera-keyframe-strip'

interface CameraControlsProps {
  cameras: readonly Camera3DState[]
  compositionId: string | null
}

export function CameraControls({ cameras, compositionId }: CameraControlsProps) {
  const { t } = useTranslation()
  const [chosenId, setChosenId] = useState<string | null>(null)
  const frame = usePlaybackStore((s) => (s.isPlaying ? null : s.currentFrame))
  const isOn = (camera: Camera3DState) =>
    camera.enabled &&
    frame !== null &&
    frame >= camera.from &&
    frame < camera.from + camera.durationInFrames
  const camera =
    cameras.find((entry) => entry.id === chosenId) ?? cameras.find(isOn) ?? cameras[0] ?? null
  if (!camera) return null

  return (
    <section className="space-y-1.5 border-t border-border/60 pt-2" data-testid="scene3d-cameras">
      <div className="flex items-center gap-1.5">
        {cameras.length > 1 ? (
          <select
            aria-label={t('scene3d.inspector.cameraTitle')}
            data-testid="scene3d-camera-select"
            value={camera.id}
            onChange={(event) => setChosenId(event.target.value)}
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
      <CameraFields key={camera.id} stored={camera} compositionId={compositionId} />
    </section>
  )
}

function CameraFields({
  stored,
  compositionId,
}: {
  stored: Camera3DState
  compositionId: string | null
}) {
  const projectWidth = useProjectStore((s) => s.currentProject?.metadata.width)
  const compositionWidth = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId]?.width : undefined,
  )
  const canvasWidth = compositionWidth ?? projectWidth ?? 1920
  const frame = usePlaybackStore((s) => s.currentFrame)
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const evaluated = useSessionEvaluatedItem(isPlaying ? null : stored.id, frame, CAMERA_PROPERTIES)
  const atPlayhead = useMemo(
    () => cameraAtPlayhead(stored, evaluated, canvasWidth),
    [canvasWidth, evaluated, stored],
  )
  // The edit shows at once and gives way to the engine's answer. While the keyframed values of a
  // new revision are on their way the stored ones are not what the picture shows.
  const revision = useSessionStore((s) => s.revision)
  const [pending, setPending] = useState<{
    frame: number
    revision: number
    camera: Camera3DState
  } | null>(null)
  const answered = evaluated !== null || isPlaying
  useEffect(() => {
    // An answer about the document before the edit says nothing about it.
    if (answered) setPending((edit) => (edit?.revision === revision ? edit : null))
  }, [answered, atPlayhead, revision])
  const shown = pending?.frame === frame ? pending.camera : atPlayhead

  const handleChange = useCallback(
    (next: Camera3DState) => {
      const at = usePlaybackStore.getState().currentFrame
      const { revision: before, flush } = useSessionStore.getState()
      const edit = { frame: at, revision: before, camera: next }
      setPending(edit)
      commitCamera({ stored, shown, next, frame: at, canvasWidth, compositionId })
      // A refused edit leaves the revision where it was, and no answer comes to replace it.
      void flush().then(() => {
        if (useSessionStore.getState().revision !== before) return
        setPending((current) => (current === edit ? null : current))
      })
    },
    [canvasWidth, compositionId, shown, stored],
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
      <CameraKeyframeStrip camera={stored} />
    </>
  )
}
