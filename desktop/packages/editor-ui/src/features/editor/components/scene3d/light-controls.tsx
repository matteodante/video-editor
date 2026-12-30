import { useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronLeft, ChevronRight, Diamond, Spline } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import {
  KeyframeToggle,
  LIGHT_EVALUATED_PROPERTIES,
  useSessionEvaluatedItem,
} from '@/features/editor/deps/keyframes'
import { useScene3DViewportStore } from '@/features/editor/deps/preview'
import {
  removeKeyframe,
  useKeyframesStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { cn } from '@/shared/ui/cn'
import type { AnimatableProperty } from '@/types/keyframe'
import { frameInLight, lightAtPlayhead, lightEditCommand } from './light-edit'
import { applySceneCommand } from './scene-number'
import { LightInspector } from './light-inspector'
import type { SceneParent } from './scene-object-fields'
import type { Light3DState } from './types'

function selectLight(id: string): void {
  useSelectionStore.getState().selectSceneObject({ kind: 'light', id })
}

/** Jumps between keyframes of a light and opens the timeline's keyframe panel on it. */
function LightKeyButtons({ light }: { light: Light3DState }) {
  const { t } = useTranslation()
  const { id, from } = light
  const lanes = useKeyframesStore((s) => s.keyframesByItemId[id]?.properties)
  const frame = usePlaybackStore((s) => (s.isPlaying ? null : s.currentFrame))
  const isShown = useSelectionStore(
    (s) =>
      s.editKeyframePanelOpen &&
      s.selectedSceneObject?.kind === 'light' &&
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
            data-testid="scene3d-light-previous-key"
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
            data-testid="scene3d-light-next-key"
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
        data-testid="scene3d-light-show-keyframes"
        aria-pressed={isShown}
        aria-label={t('timeline.keyframeEditor.editLane.show')}
        title={t('timeline.keyframeEditor.editLane.show')}
        onClick={() => {
          if (!isShown) selectLight(id)
          useSelectionStore.getState().setEditKeyframePanelOpen(!isShown)
        }}
      >
        <Spline className="h-3 w-3" />
      </Button>
    </div>
  )
}

/** Keyframe diamond for `lightColor` (ColorRgba lane, toggled via `updateLight3d` / `removeKeyframe`). */
function LightColorKeyToggle({
  light,
  compositionId,
}: {
  light: Light3DState
  compositionId: string | null
}) {
  const { t } = useTranslation()
  const frame = usePlaybackStore((s) => s.currentFrame)
  const lane = useKeyframesStore((s) =>
    s.keyframesByItemId[light.id]?.properties.find((p) => (p.property as string) === 'lightColor'),
  )
  const relativeFrame = frame - light.from
  const isOutsideBounds = relativeFrame < 0 || relativeFrame >= light.durationInFrames
  const keyAtFrame = lane?.keyframes.find((k) => k.frame === relativeFrame)
  const hasKeyframe = keyAtFrame !== undefined
  const hasAnyKeyframes = (lane?.keyframes.length ?? 0) > 0

  const handleToggle = useCallback(() => {
    if (isOutsideBounds) return
    if (keyAtFrame) {
      removeKeyframe(light.id, 'lightColor' as AnimatableProperty, keyAtFrame.id)
      return
    }
    const scope = compositionId ? { composition_id: compositionId } : {}
    useSessionStore.getState().submitTypedCommand(
      {
        op: 'updateLight3d',
        ...scope,
        light_id: light.id,
        frame,
        keyed: ['lightColor'],
        patch: { color: [light.color[0], light.color[1], light.color[2]] },
      },
      { type: 'UPDATE_LIGHT_3D' },
    )
  }, [compositionId, frame, isOutsideBounds, keyAtFrame, light.color, light.id])

  const label = isOutsideBounds
    ? t('timeline.keyframeEditor.playheadOutsideClipBounds', {
        defaultValue: 'Playhead outside clip bounds',
      })
    : hasKeyframe
      ? t('timeline.keyframeEditor.removeKeyframe', { defaultValue: 'Remove keyframe' })
      : t('timeline.keyframeEditor.addKeyframe', { defaultValue: 'Add keyframe' })

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          type="button"
          onClick={handleToggle}
          disabled={isOutsideBounds}
          data-testid="keyframe-toggle"
          data-keyframe-property="lightColor"
          data-keyframe-state={isOutsideBounds ? 'outside-bounds' : hasKeyframe ? 'active' : 'ready'}
          aria-label={label}
          className={cn(
            'inline-flex h-4 w-4 shrink-0 items-center justify-center rounded transition-colors',
            isOutsideBounds && 'cursor-not-allowed opacity-30',
            !isOutsideBounds && 'cursor-pointer hover:bg-muted',
            hasKeyframe
              ? 'text-amber-500'
              : hasAnyKeyframes
                ? 'text-amber-500/50 hover:text-amber-500'
                : 'text-muted-foreground hover:text-foreground',
          )}
        >
          <Diamond className={cn('h-3 w-3 transition-transform', hasKeyframe && 'fill-current')} />
        </button>
      </TooltipTrigger>
      <TooltipContent side="top" className="max-w-[200px] text-xs">
        {isOutsideBounds
          ? t('timeline.keyframeEditor.playheadIsOutsideClipBounds', {
              defaultValue: 'Playhead is outside clip bounds',
            })
          : hasKeyframe
            ? t('timeline.keyframeEditor.removeKeyframeAtFrame', {
                frame: relativeFrame,
                defaultValue: 'Remove keyframe at frame {{frame}}',
              })
            : t('timeline.keyframeEditor.addKeyframeAtFrame', {
                frame: relativeFrame,
                defaultValue: 'Add keyframe at frame {{frame}}',
              })}
      </TooltipContent>
    </Tooltip>
  )
}

export interface LightFieldsProps {
  stored: Light3DState
  parents: readonly SceneParent[]
  compositionId: string | null
  onRemove: (lightId: string) => void
}

/** Shows a 3D light evaluated at the playhead, with keyframe diamonds and optimistic single-step edits. */
export function LightFields({ stored, parents, compositionId, onRemove }: LightFieldsProps) {
  const frame = usePlaybackStore((s) => s.currentFrame)
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const keyframes = useKeyframesStore((s) => s.keyframesByItemId[stored.id])
  const revision = useSessionStore((s) => s.revision)
  const livePreviewCommand = useScene3DViewportStore((s) =>
    s.liveEdit?.revision === revision && s.liveEdit.compositionId === compositionId
      ? s.liveEdit.command
      : null,
  )
  const shownFrame = frameInLight(stored, frame)
  const evaluated = useSessionEvaluatedItem(
    isPlaying ? null : stored.id,
    shownFrame,
    LIGHT_EVALUATED_PROPERTIES,
    livePreviewCommand,
  )
  const atPlayhead = useMemo(
    () => lightAtPlayhead({ light: stored, frame: shownFrame, evaluated, keyframes }),
    [evaluated, keyframes, shownFrame, stored],
  )

  const [pending, setPending] = useState<{
    frame: number
    light: Light3DState
    storedAt: number | null
  } | null>(null)
  const isStored = pending !== null && pending.storedAt !== null
  const isAnswered =
    isStored && (evaluated !== null || isPlaying || revision !== pending.storedAt)
  useEffect(() => {
    if (isAnswered) setPending(null)
  }, [isAnswered])
  const shown = pending?.frame === frame ? pending.light : atPlayhead

  const handleChange = useCallback(
    (next: Light3DState, preview = false) => {
      const cmd = lightEditCommand({ shown, next, frame, compositionId })
      applySceneCommand(cmd, compositionId, preview, (command) => {
        const { flush, submitTypedCommand } = useSessionStore.getState()
        const edit = { frame, light: next, storedAt: null }
        setPending(edit)
        submitTypedCommand(command, { type: 'UPDATE_LIGHT_3D' })
        void flush().then(
          () =>
            setPending((current) =>
              current === edit ? { ...edit, storedAt: useSessionStore.getState().revision } : current,
            ),
          () => setPending((current) => (current === edit ? null : current)),
        )
      })
    },
    [compositionId, frame, shown],
  )

  const { id, from, durationInFrames } = stored
  const renderKeyframeToggle = useCallback(
    (property: AnimatableProperty, value: number) => (
      <KeyframeToggle
        itemIds={[id]}
        bounds={{ from, durationInFrames }}
        property={property}
        currentValue={value}
        className="h-4 w-4"
      />
    ),
    [durationInFrames, from, id],
  )

  return (
    <LightInspector
      light={shown}
      parents={parents}
      headerActions={<LightKeyButtons light={shown} />}
      renderKeyframeToggle={renderKeyframeToggle}
      colorKeyframeToggle={<LightColorKeyToggle light={shown} compositionId={compositionId} />}
      onChange={handleChange}
      onRemove={onRemove}
    />
  )
}
