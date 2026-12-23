import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronLeft, ChevronRight, Diamond, Spline } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { NumberInput } from '@/shared/ui/property-controls/number-input'
import {
  SegmentEasingPopover,
  getKeyframePropertyLabel,
  type SegmentEasingUpdate,
} from '@/features/editor/deps/keyframes'
import type { Camera3DState } from '@/features/editor/deps/preview'
import { updateKeyframes, useKeyframesStore } from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { cn } from '@/shared/ui/cn'
import type { AnimatableProperty, EasingType, Keyframe } from '@/types/keyframe'

const EASINGS: readonly (readonly [EasingType, string])[] = [
  ['linear', 'linear'],
  ['ease-in', 'easeIn'],
  ['ease-out', 'easeOut'],
  ['ease-in-out', 'easeInOut'],
  ['hold', 'hold'],
]

interface CameraKey {
  property: AnimatableProperty
  keyframe: Keyframe
}

/** All the keyframes of a camera, which has no clip to show them on: find, retime and ease them. */
export function CameraKeyframeStrip({
  camera,
}: {
  camera: Pick<Camera3DState, 'id' | 'from' | 'durationInFrames'>
}) {
  const { t } = useTranslation()
  const lanes = useKeyframesStore((s) => s.keyframesByItemId[camera.id]?.properties)
  const currentFrame = usePlaybackStore((s) => (s.isPlaying ? null : s.currentFrame))
  const [chosenLane, setChosenLane] = useState<AnimatableProperty | null>(null)
  const animated = useMemo(() => (lanes ?? []).filter((lane) => lane.keyframes.length > 0), [lanes])
  const onlyLane = animated.some((lane) => lane.property === chosenLane) ? chosenLane : null
  const [curve, setCurve] = useState<(SegmentEasingUpdate & { of: string }) | null>(null)
  const byFrame = useMemo(() => {
    const groups = new Map<number, CameraKey[]>()
    for (const lane of animated) {
      if (onlyLane && lane.property !== onlyLane) continue
      for (const keyframe of lane.keyframes) {
        const group = groups.get(keyframe.frame)
        if (group) group.push({ property: lane.property, keyframe })
        else groups.set(keyframe.frame, [{ property: lane.property, keyframe }])
      }
    }
    return groups
  }, [animated, onlyLane])
  const frames = useMemo(() => [...byFrame.keys()].toSorted((a, b) => a - b), [byFrame])
  if (frames.length === 0) return null

  const local = currentFrame === null ? null : currentFrame - camera.from
  const here = local === null ? undefined : byFrame.get(local)
  const previous = local === null ? undefined : frames.findLast((frame) => frame < local)
  const next = local === null ? undefined : frames.find((frame) => frame > local)
  const seek = (frame: number) =>
    usePlaybackStore.getState().setCurrentFrame(camera.from + frame)
  const update = (updates: Partial<Omit<Keyframe, 'id'>>) =>
    updateKeyframes(
      (here ?? []).map(({ property, keyframe }) => ({
        itemId: camera.id,
        property,
        keyframeId: keyframe.id,
        updates,
      })),
    )
  const easings = new Set(here?.map((entry) => entry.keyframe.easing))
  const easing = easings.size === 1 ? [...easings][0]! : ''
  const refs = (here ?? []).map(({ property, keyframe }) => ({
    itemId: camera.id,
    property,
    keyframeId: keyframe.id,
  }))
  const configs = new Set(here?.map((entry) => JSON.stringify(entry.keyframe.easingConfig ?? null)))
  const shownKeys = refs.map((ref) => ref.keyframeId).join()
  const drawn = curve?.of === shownKeys ? curve : here?.[0]?.keyframe

  return (
    <div className="space-y-1 px-2 pb-1" data-testid="scene3d-camera-keyframes">
      {animated.length > 1 && (
        <select
          aria-label={t('scene3d.inspector.keyframeLane')}
          data-testid="scene3d-camera-keyframe-lane"
          value={onlyLane ?? ''}
          onChange={(event) => setChosenLane((event.target.value || null) as AnimatableProperty | null)}
          className="h-6 w-full rounded border border-border bg-background px-1.5 text-[11px]"
        >
          <option value="">{t('scene3d.inspector.allKeyframeLanes')}</option>
          {animated.map(({ property }) => (
            <option key={property} value={property}>
              {getKeyframePropertyLabel(t, property)}
            </option>
          ))}
        </select>
      )}
      <div className="flex items-center gap-1">
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className="h-5 w-5"
          disabled={previous === undefined}
          aria-label={t('timeline.keyframeEditor.editLane.previous')}
          onClick={() => previous !== undefined && seek(previous)}
        >
          <ChevronLeft className="h-3 w-3" />
        </Button>
        <div className="relative h-5 flex-1 rounded bg-muted/50">
          {frames.map((frame) => (
            <button
              key={frame}
              type="button"
              data-testid="scene3d-camera-keyframe"
              data-frame={frame}
              aria-label={`${t('timeline.keyframeEditor.editLane.property')} ${camera.from + frame}`}
              className="absolute top-1/2 -translate-x-1/2 -translate-y-1/2 p-0.5"
              style={{ left: `${(frame / Math.max(1, camera.durationInFrames - 1)) * 100}%` }}
              onClick={() => seek(frame)}
            >
              <Diamond
                className={cn(
                  'h-2.5 w-2.5 text-amber-500',
                  frame === local ? 'fill-current' : 'fill-amber-500/30',
                )}
              />
            </button>
          ))}
        </div>
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className="h-5 w-5"
          disabled={next === undefined}
          aria-label={t('timeline.keyframeEditor.editLane.next')}
          onClick={() => next !== undefined && seek(next)}
        >
          <ChevronRight className="h-3 w-3" />
        </Button>
      </div>
      {here && local !== null && (
        <div className="flex items-center gap-1.5">
          <NumberInput
            aria-label={t('scene3d.inspector.keyframeTime')}
            data-testid="scene3d-camera-keyframe-frame"
            value={camera.from + local}
            min={camera.from + (previous === undefined ? 0 : previous + 1)}
            max={camera.from + (next === undefined ? camera.durationInFrames : next) - 1}
            step={1}
            unit="fr"
            onChange={(frame) => {
              const target = Math.round(frame) - camera.from
              update({ frame: target })
              seek(target)
            }}
            className="h-6 min-w-0! flex-1"
          />
          <select
            aria-label={t('scene3d.inspector.keyframeEasing')}
            data-testid="scene3d-camera-keyframe-easing"
            value={EASINGS.some(([value]) => value === easing) ? easing : ''}
            onChange={(event) =>
              update({ easing: event.target.value as EasingType, easingConfig: undefined })
            }
            className="h-6 flex-1 rounded border border-border bg-background px-1.5 text-[11px]"
          >
            {!EASINGS.some(([value]) => value === easing) && <option value="" disabled>{easing || '…'}</option>}
            {EASINGS.map(([value, label]) => (
              <option key={value} value={value}>
                {t(`timeline.keyframeEditor.easing.${label}`)}
              </option>
            ))}
          </select>
          {next !== undefined && drawn && (
            <SegmentEasingPopover
              key={shownKeys}
              refs={refs}
              easing={drawn.easing}
              easingConfig={drawn.easingConfig}
              mixed={curve?.of !== shownKeys && (easings.size > 1 || configs.size > 1)}
              onChange={(_, updates, options) => {
                // While a handle moves the curve is only drawn: one move is one undo step.
                if (options?.commit === false) {
                  setCurve({ ...updates, of: shownKeys })
                  return
                }
                setCurve(null)
                update({ easing: updates.easing, easingConfig: updates.easingConfig })
              }}
              trigger={
                <Button
                  type="button"
                  size="icon"
                  variant="outline"
                  className="h-6 w-6 shrink-0"
                  data-testid="scene3d-camera-keyframe-curve"
                  aria-label={t('scene3d.inspector.keyframeCurve')}
                  title={t('scene3d.inspector.keyframeCurve')}
                >
                  <Spline className="h-3 w-3" />
                </Button>
              }
            />
          )}
        </div>
      )}
    </div>
  )
}
