import { useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Diamond } from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { cn } from '@/shared/ui/cn'
import {
  addKeyframes,
  removeKeyframes,
  useItemsStore,
  useKeyframesStore,
  useTransitionsStore,
} from '@/features/keyframes/deps/timeline'
import { useThrottledFrame } from '@/features/keyframes/deps/preview-contract'
import type { AnimatableProperty, ItemKeyframes, Keyframe } from '@/types/keyframe'
import { buildEffectAnimatableProperty, parseEffectAnimatableProperty } from '@/types/keyframe'
import { getMappedSelectionEffectEntry, type ItemEffect } from '@/types/effects'
import { getResolvedAnimatedEffectParamValue } from '../utils/effect-animatable-properties'
import { colorStringToKeyframeValue } from '../utils/color-keyframes'
import type { TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { isFrameInTransitionRegion, getTransitionBlockedMessage } from '../utils/transition-region'

interface KeyframeToggleProps {
  itemIds: string[]
  property: AnimatableProperty
  currentValue: number
  getCurrentValue?: () => number
  currentValuesByItemId?: Readonly<Record<string, number>>
  /** The span of a target that is not a clip, such as a 3D camera. */
  bounds?: { from: number; durationInFrames: number }
  className?: string
  disabled?: boolean
}

interface KeyframeToggleTargetState {
  itemId: string
  property: AnimatableProperty
  effectValue?: number
  item: Pick<TimelineItem, 'from' | 'durationInFrames'> | undefined
  relativeFrame: number
  propertyKeyframes: ItemKeyframes['properties'][number] | undefined
  keyframeAtFrame: Keyframe | undefined
  transitionBlockedRange: ReturnType<typeof isFrameInTransitionRegion>
}

function getRelevantTransitions(transitions: Transition[], itemIds: string[]): Transition[] {
  if (itemIds.length === 0) return []
  return transitions.filter(
    (transition) =>
      itemIds.includes(transition.leftClipId) || itemIds.includes(transition.rightClipId),
  )
}

function buildTargetStates(
  itemIds: string[],
  selectedItemBounds: Array<number | undefined>,
  selectedItemKeyframes: Array<ItemKeyframes | undefined>,
  selectedEffects: Array<ItemEffect[] | undefined>,
  currentFrame: number,
  property: AnimatableProperty,
  transitions: Transition[],
): KeyframeToggleTargetState[] {
  const parsed = selectedEffects.length ? parseEffectAnimatableProperty(property) : null
  return itemIds.flatMap((itemId, index) => {
    const from = selectedItemBounds[index * 2]
    const durationInFrames = selectedItemBounds[index * 2 + 1]
    const item =
      from === undefined || durationInFrames === undefined ? undefined : { from, durationInFrames }
    const itemKeyframes = selectedItemKeyframes[index]
    const relativeFrame = item ? currentFrame - item.from : 0
    let target = property
    let effectValue: number | undefined
    if (parsed) {
      const effect = getMappedSelectionEffectEntry(selectedEffects[0], selectedEffects[index], parsed.effectId)
      if (!effect || effect.effect.gpuEffectType !== parsed.gpuEffectType) return []
      target = buildEffectAnimatableProperty(parsed.gpuEffectType, effect.id, parsed.paramKey)
      const value = getResolvedAnimatedEffectParamValue(effect, itemKeyframes, relativeFrame, parsed.paramKey)
      effectValue = (typeof value === 'string' ? colorStringToKeyframeValue(value) : value) ?? undefined
    }
    const propertyKeyframes = itemKeyframes?.properties.find((entry) => entry.property === target)
    return {
      itemId,
      property: target,
      effectValue,
      item,
      relativeFrame,
      propertyKeyframes,
      keyframeAtFrame: propertyKeyframes?.keyframes.find(
        (keyframe) => keyframe.frame === relativeFrame,
      ),
      transitionBlockedRange: item
        ? isFrameInTransitionRegion(relativeFrame, itemId, item, transitions)
        : undefined,
    }
  })
}

function toggleTargetKeyframes(
  states: KeyframeToggleTargetState[],
  currentValue: number,
  getCurrentValue: (() => number) | undefined,
  currentValuesByItemId: Readonly<Record<string, number>> | undefined,
  removeKeyframesAction: typeof removeKeyframes,
  addKeyframesAction: typeof addKeyframes,
): void {
  const allHaveKeyframes =
    states.length > 0 && states.every((state) => state.keyframeAtFrame !== undefined)
  if (allHaveKeyframes) {
    removeKeyframesAction(
      states.flatMap((state) =>
        state.keyframeAtFrame
          ? [{ itemId: state.itemId, property: state.property, keyframeId: state.keyframeAtFrame.id }]
          : [],
      ),
    )
    return
  }

  const resolvedCurrentValue = getCurrentValue?.() ?? currentValue
  addKeyframesAction(
    states.flatMap((state) =>
      state.keyframeAtFrame
        ? []
        : [
            {
              itemId: state.itemId,
              property: state.property,
              frame: state.relativeFrame,
              value: currentValuesByItemId?.[state.itemId] ?? state.effectValue ?? resolvedCurrentValue,
            },
          ],
    ),
  )
}

interface KeyframeToggleButtonProps {
  className?: string
  effectiveDisabled: boolean
  hasAnyKeyframes: boolean
  hasKeyframe: boolean
  isInTransition: boolean
  isOutsideBounds: boolean
  onToggle: () => void
  property: AnimatableProperty
  relativeFrame: number
  transitionBlockedRange: ReturnType<typeof isFrameInTransitionRegion>
}

type Translate = ReturnType<typeof useTranslation>['t']

function getToggleInteractionClasses(
  effectiveDisabled: boolean,
  isInTransition: boolean,
): string[] {
  const classes: string[] = []
  if (effectiveDisabled) classes.push('opacity-50 cursor-not-allowed')
  if (isInTransition) classes.push('line-through')
  return classes
}

function getToggleKeyframeColorClass(
  hasAnyKeyframes: boolean,
  hasKeyframe: boolean,
  isInTransition: boolean,
): string {
  if (isInTransition) return 'text-muted-foreground/50'
  if (hasKeyframe) return 'text-amber-500'
  if (hasAnyKeyframes) return 'text-amber-500/50'
  return 'text-muted-foreground'
}

function getToggleButtonClassName(
  className: string | undefined,
  effectiveDisabled: boolean,
  hasAnyKeyframes: boolean,
  hasKeyframe: boolean,
  isInTransition: boolean,
): string {
  return cn(
    'flex items-center justify-center w-5 h-5 rounded-sm transition-colors',
    'hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring',
    ...getToggleInteractionClasses(effectiveDisabled, isInTransition),
    getToggleKeyframeColorClass(hasAnyKeyframes, hasKeyframe, isInTransition),
    className,
  )
}

function getToggleButtonLabel(
  t: Translate,
  isInTransition: boolean,
  isOutsideBounds: boolean,
  hasKeyframe: boolean,
): string {
  if (isInTransition) {
    return t('timeline.keyframeEditor.keyframesBlockedTransition', {
      defaultValue: 'Keyframes blocked (transition region)',
    })
  }
  if (isOutsideBounds) {
    return t('timeline.keyframeEditor.playheadOutsideClipBounds', {
      defaultValue: 'Playhead outside clip bounds',
    })
  }
  return hasKeyframe
    ? t('timeline.keyframeEditor.removeKeyframe', { defaultValue: 'Remove keyframe' })
    : t('timeline.keyframeEditor.addKeyframe', { defaultValue: 'Add keyframe' })
}

function KeyframeToggleTooltipBody({
  hasKeyframe,
  isInTransition,
  isOutsideBounds,
  relativeFrame,
  transitionBlockedRange,
}: Pick<
  KeyframeToggleButtonProps,
  'hasKeyframe' | 'isInTransition' | 'isOutsideBounds' | 'relativeFrame' | 'transitionBlockedRange'
>) {
  const { t } = useTranslation()
  if (isInTransition && transitionBlockedRange) {
    return <>{getTransitionBlockedMessage(transitionBlockedRange)}</>
  }
  if (isOutsideBounds) {
    return (
      <>
        {t('timeline.keyframeEditor.playheadIsOutsideClipBounds', {
          defaultValue: 'Playhead is outside clip bounds',
        })}
      </>
    )
  }
  return hasKeyframe ? (
    <>
      {t('timeline.keyframeEditor.removeKeyframeAtFrame', {
        frame: relativeFrame,
        defaultValue: 'Remove keyframe at frame {{frame}}',
      })}
    </>
  ) : (
    <>
      {t('timeline.keyframeEditor.addKeyframeAtFrame', {
        frame: relativeFrame,
        defaultValue: 'Add keyframe at frame {{frame}}',
      })}
    </>
  )
}

function KeyframeToggleButton({
  className,
  effectiveDisabled,
  hasAnyKeyframes,
  hasKeyframe,
  isInTransition,
  isOutsideBounds,
  onToggle,
  property,
  relativeFrame,
  transitionBlockedRange,
}: KeyframeToggleButtonProps) {
  const { t } = useTranslation()
  const keyframeState = isInTransition
    ? 'transition'
    : isOutsideBounds
      ? 'outside-bounds'
      : hasKeyframe
        ? 'active'
        : 'ready'
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          type="button"
          onClick={onToggle}
          disabled={effectiveDisabled}
          data-testid="keyframe-toggle"
          data-keyframe-property={property}
          data-keyframe-state={keyframeState}
          className={getToggleButtonClassName(
            className,
            effectiveDisabled,
            hasAnyKeyframes,
            hasKeyframe,
            isInTransition,
          )}
          aria-label={getToggleButtonLabel(t, isInTransition, isOutsideBounds, hasKeyframe)}
        >
          <Diamond
            className={cn(
              'w-3 h-3 rotate-0 transition-transform',
              hasKeyframe && !isInTransition && 'fill-current',
            )}
          />
        </button>
      </TooltipTrigger>
      <TooltipContent side="top" className="text-xs max-w-[200px]">
        <KeyframeToggleTooltipBody
          hasKeyframe={hasKeyframe}
          isInTransition={isInTransition}
          isOutsideBounds={isOutsideBounds}
          relativeFrame={relativeFrame}
          transitionBlockedRange={transitionBlockedRange}
        />
      </TooltipContent>
    </Tooltip>
  )
}

export function KeyframeToggle({
  itemIds,
  property,
  currentValue,
  getCurrentValue,
  currentValuesByItemId,
  bounds,
  className,
  disabled = false,
}: KeyframeToggleProps) {
  const currentFrame = useThrottledFrame({ updateDuringScrub: false })

  const selectedItemKeyframes = useKeyframesStore(
    useShallow(useCallback((s) => itemIds.map((itemId) => s.keyframesByItemId[itemId]), [itemIds])),
  )
  const selectedEffects = useItemsStore(
    useShallow(useCallback((s) =>
      itemIds.length > 1 && property.startsWith('effect:')
        ? itemIds.map((id) => s.itemById[id]?.effects)
        : [], [itemIds, property])),
  )
  const selectedItemBounds = useItemsStore(
    useShallow(
      useCallback(
        (state) =>
          itemIds.flatMap((itemId): Array<number | undefined> => {
            const item = state.itemById[itemId]
            const span = item ?? bounds
            return span ? [span.from, span.durationInFrames] : [undefined, undefined]
          }),
        [bounds, itemIds],
      ),
    ),
  )

  const transitions = useTransitionsStore(
    useShallow(useCallback((s) => getRelevantTransitions(s.transitions, itemIds), [itemIds])),
  )

  const targetStates = useMemo(
    () =>
      buildTargetStates(
        itemIds,
        selectedItemBounds,
        selectedItemKeyframes,
        selectedEffects,
        currentFrame,
        property,
        transitions,
      ),
    [currentFrame, itemIds, property, selectedItemBounds, selectedItemKeyframes, selectedEffects, transitions],
  )

  const transitionBlockedRange = targetStates.find(
    (state) => state.transitionBlockedRange !== undefined,
  )?.transitionBlockedRange
  const isInTransition = transitionBlockedRange !== undefined
  const isOutsideBounds =
    targetStates.length === 0 ||
    targetStates.some(
      ({ item, relativeFrame }) =>
        !item || relativeFrame < 0 || relativeFrame >= item.durationInFrames,
    )
  const hasKeyframe =
    targetStates.length > 0 && targetStates.every((state) => state.keyframeAtFrame !== undefined)
  const hasAnyKeyframes = targetStates.some(
    (state) => (state.propertyKeyframes?.keyframes.length ?? 0) > 0,
  )
  const relativeFrame = targetStates[0]?.relativeFrame ?? 0

  const handleToggle = useCallback(() => {
    if (disabled || isInTransition || isOutsideBounds) return

    toggleTargetKeyframes(
      targetStates,
      currentValue,
      getCurrentValue,
      currentValuesByItemId,
      removeKeyframes,
      addKeyframes,
    )
  }, [
    disabled,
    isInTransition,
    isOutsideBounds,
    targetStates,
    currentValuesByItemId,
    currentValue,
    getCurrentValue,
  ])

  const effectiveDisabled = disabled || isInTransition || isOutsideBounds

  return (
    <KeyframeToggleButton
      className={className}
      effectiveDisabled={effectiveDisabled}
      hasAnyKeyframes={hasAnyKeyframes}
      hasKeyframe={hasKeyframe}
      isInTransition={isInTransition}
      isOutsideBounds={isOutsideBounds}
      onToggle={handleToggle}
      property={property}
      relativeFrame={relativeFrame}
      transitionBlockedRange={transitionBlockedRange}
    />
  )
}
