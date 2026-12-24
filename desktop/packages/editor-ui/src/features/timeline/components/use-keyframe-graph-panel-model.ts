import { useCallback, useMemo, type RefObject } from 'react'
import type { TFunction } from 'i18next'
import { toast } from 'sonner'
import { useShallow } from 'zustand/react/shallow'
import {
  getTransitionBlockedRanges,
  countTrimmedKeyframes,
  resolveAnimatedTransform,
  useSessionEvaluatedItem,
} from '@/features/timeline/deps/keyframes'
import type { ProceduralPreviewInput } from '@/features/timeline/deps/keyframe-editors'
import { hasEnabledProceduralMotion } from '@/shared/timeline/procedural-motion'
import { resolveTransform, getSourceDimensions } from '@/features/timeline/deps/composition-runtime'
import { useItemsStore } from '../stores/items-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useTransitionsStore } from '../stores/transitions-store'
import { useKeyframeSelectionStore } from '../stores/keyframe-selection-store'
import { useSessionStore } from '../stores/session-store'
import * as timelineActions from '../stores/actions'
import { getDirectPropertyLinks } from '@/types/keyframe'
import { shouldShowSeparatedPosition } from './edit-keyframe-panel-model'
import {
  buildEditorKeyframesByProperty,
  buildVectorControlRows,
  filterVectorControlRows,
  supportsVectorTransform,
  type KeyframeEditorSurface,
  type VectorEditorRow,
} from './keyframe-graph-panel-model'
import { clipOf, getOwnerProperties, useKeyframeOwners } from './keyframe-owner'
import { useKeyframeEditorPlaybackFrame } from './use-keyframe-editor-playback-frame'
import type {
  AnimatableProperty,
  Keyframe,
  KeyframeRef,
  VectorAnimatableProperty,
} from '@/types/keyframe'
import type { CanvasSettings } from '@/types/transform'

interface UseKeyframeGraphPanelModelParams {
  surface: KeyframeEditorSurface
  canvas: CanvasSettings
  selectedProperty: AnimatableProperty | null
  t: TFunction
  keyframeEditorScrubbingRef: RefObject<boolean>
}

export function useKeyframeGraphPanelModel({
  surface,
  canvas,
  selectedProperty,
  t,
  keyframeEditorScrubbingRef,
}: UseKeyframeGraphPanelModelParams) {
  const owners = useKeyframeOwners(canvas)
  const owner = owners[0] ?? null
  const clip = clipOf(owner)
  const selectedItemKeyframes = useKeyframesStore(
    useCallback(
      (s) =>
        owner ? (s.keyframesByItemId[owner.id] ?? null) : null,
      [owner],
    ),
  )
  const allItemsById = useItemsStore((s) => s.itemById)
  const maxItemEndFrame = useItemsStore((s) => s.maxItemEndFrame)
  const allKeyframesByItemId = useKeyframesStore((s) => s.keyframesByItemId)

  const selectedItemTransitions = useTransitionsStore(
    useShallow(
      useCallback(
        (s) => {
          if (!owner) return []

          return s.transitions.filter(
            (transition) =>
              transition.leftClipId === owner.id ||
              transition.rightClipId === owner.id,
          )
        },
        [owner],
      ),
    ),
  )

  const selectedKeyframes = useKeyframeSelectionStore((s) => s.selectedKeyframes)

  const currentFrame = useKeyframeEditorPlaybackFrame(
    owner?.id ?? null,
    keyframeEditorScrubbingRef,
  )

  const allAvailableProperties = useMemo(() => {
    if (!owner) return []
    return getOwnerProperties(owner, allKeyframesByItemId[owner.id])
  }, [allKeyframesByItemId, owner])

  const availableProperties = useMemo(
    () =>
      surface !== 'edit' && supportsVectorTransform(owner)
        ? allAvailableProperties.filter((property) => property !== 'y' && property !== 'height')
        : allAvailableProperties,
    [allAvailableProperties, owner, surface],
  )

  const proceduralPreview = useMemo<ProceduralPreviewInput | undefined>(() => {
    if (!clip) return undefined
    const modifiers =
      clip.motionModifiers?.filter((modifier) => modifier.enabled && modifier.amplitude > 0) ?? []
    const layers = clip.motionLayers?.filter((layer) => layer.enabled) ?? []
    if (modifiers.length === 0 && layers.length === 0) return undefined
    return {
      base: resolveTransform(clip, canvas, getSourceDimensions(clip)),
      keyframes: allKeyframesByItemId[clip.id],
      modifiers,
      layers,
      frameWidth: canvas.width,
      frameHeight: canvas.height,
    }
  }, [clip, canvas, allKeyframesByItemId])

  const canBakeProceduralMotion = clip !== null && hasEnabledProceduralMotion(clip)

  const hasVectorRows = supportsVectorTransform(owner)
  const effectiveSelectedProperty = useMemo(() => {
    if (surface === 'edit' || !hasVectorRows) {
      return selectedProperty && availableProperties.includes(selectedProperty)
        ? selectedProperty
        : null
    }
    const compoundPrimary =
      selectedProperty === 'y'
        ? 'x'
        : selectedProperty === 'height'
          ? 'width'
          : selectedProperty === 'anchorY'
            ? 'anchorX'
            : selectedProperty
    return compoundPrimary && availableProperties.includes(compoundPrimary) ? compoundPrimary : null
  }, [availableProperties, hasVectorRows, selectedProperty, surface])

  const keyframesByProperty = useMemo(
    () =>
      buildEditorKeyframesByProperty({
        properties: allAvailableProperties,
        owner,
        itemKeyframes: selectedItemKeyframes,
        canvas,
        trimToItemBounds: surface === 'edit',
      }),
    [allAvailableProperties, canvas, owner, selectedItemKeyframes, surface],
  )

  const trimmedKeyframeCount = useMemo(
    () =>
      owner
        ? countTrimmedKeyframes(selectedItemKeyframes, owner.durationInFrames)
        : 0,
    [owner, selectedItemKeyframes],
  )

  const handleTrimAnimation = useCallback(() => {
    if (!owner) return
    const itemId = owner.id
    const removedCount = timelineActions.trimAnimationToItemBounds(itemId)
    if (removedCount === 0) return
    toast.success(
      t('timeline.keyframeEditor.trimAnimationToast', {
        count: removedCount,
      }),
      {
        action: {
          label: t('timeline.header.undo'),
          onClick: () => {
            const sessionStore = useSessionStore.getState()
            const latest = sessionStore.undoEntries.at(-1)
            if (
              latest?.command.type === 'TRIM_ANIMATION_TO_BOUNDS' &&
              latest.command.payload?.itemId === itemId
            ) {
              void sessionStore.undo().catch(() => {})
            }
          },
        },
      },
    )
  }, [owner, t])

  const selectedKeyframeIds = useMemo(() => {
    if (!owner) return new Set<string>()

    const ids = new Set<string>()
    for (const ref of selectedKeyframes) {
      if (ref.itemId === owner.id) {
        ids.add(ref.keyframeId)
      }
    }
    return ids
  }, [selectedKeyframes, owner])

  /** The selected keys, those a paste has put on the other selected clips included. */
  const actionRefs = useMemo(() => {
    const ownerIds = new Set(owners.map(({ id }) => id))
    return selectedKeyframes.filter((ref) => ownerIds.has(ref.itemId))
  }, [owners, selectedKeyframes])

  const selectedEditorKeyframes = useMemo(() => {
    if (!owner) return []

    const entries: Array<{ ref: KeyframeRef; keyframe: Keyframe }> = []
    for (const ref of selectedKeyframes) {
      if (ref.itemId !== owner.id) continue

      const keyframe = keyframesByProperty[ref.property]?.find(
        (candidate) => candidate.id === ref.keyframeId,
      )

      if (keyframe) {
        entries.push({ ref, keyframe })
      }
    }

    return entries
  }, [keyframesByProperty, owner, selectedKeyframes])

  const selectedEditorEasing = useMemo(() => {
    if (selectedEditorKeyframes.length === 0) return undefined

    const firstEasing = selectedEditorKeyframes[0]?.keyframe.easing
    if (!firstEasing) return undefined

    return selectedEditorKeyframes.every(({ keyframe }) => keyframe.easing === firstEasing)
      ? firstEasing
      : undefined
  }, [selectedEditorKeyframes])

  const relativeFrame = useMemo(() => {
    if (!owner) return 0
    return Math.max(0, currentFrame - owner.from)
  }, [currentFrame, owner])

  const transitionBlockedRanges = useMemo(() => {
    if (!owner) return []
    return getTransitionBlockedRanges(
      owner.id,
      owner,
      selectedItemTransitions,
    )
  }, [owner, selectedItemTransitions])

  const vectorBaseTransform = useMemo(() => {
    if (!supportsVectorTransform(owner)) return null
    return resolveTransform(owner, canvas, getSourceDimensions(owner))
  }, [canvas, owner])

  // The values below read the engine's answer, which comes after the edit: it must redraw them.
  const evaluatedFrame = owner ? owner.from + relativeFrame : currentFrame
  const evaluated = useSessionEvaluatedItem(
    owner?.id,
    evaluatedFrame,
    allAvailableProperties,
  )

  const vectorResolvedTransform = useMemo(() => {
    if (!owner || !vectorBaseTransform) return null
    return resolveAnimatedTransform(
      vectorBaseTransform,
      selectedItemKeyframes ?? undefined,
      relativeFrame,
      {
        globalFrame: evaluatedFrame,
        canvas,
        getItem: (itemId) => allItemsById[itemId],
        getKeyframes: (itemId) => allKeyframesByItemId[itemId],
      },
    )
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    evaluated,
    allItemsById,
    allKeyframesByItemId,
    canvas,
    evaluatedFrame,
    relativeFrame,
    owner,
    selectedItemKeyframes,
    vectorBaseTransform,
  ])
  const vectorPreExpressionTransform = useMemo(() => {
    if (!owner || !vectorBaseTransform) return null
    const keyframesWithoutExpressions = selectedItemKeyframes
      ? {
          ...selectedItemKeyframes,
          propertyLinks: [...getDirectPropertyLinks(selectedItemKeyframes)],
          expressions: [],
        }
      : undefined
    return resolveAnimatedTransform(
      vectorBaseTransform,
      keyframesWithoutExpressions,
      relativeFrame,
      {
        globalFrame: evaluatedFrame,
        canvas,
        getItem: (itemId) => allItemsById[itemId],
        getKeyframes: (itemId) => allKeyframesByItemId[itemId],
      },
    )
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    evaluated,
    allItemsById,
    allKeyframesByItemId,
    canvas,
    evaluatedFrame,
    relativeFrame,
    owner,
    selectedItemKeyframes,
    vectorBaseTransform,
  ])
  const positionDimensionsSeparated = shouldShowSeparatedPosition(selectedItemKeyframes)

  const vectorControlRows = useMemo<VectorEditorRow[]>(() => {
    if (!vectorBaseTransform || !vectorResolvedTransform || !vectorPreExpressionTransform) return []
    return filterVectorControlRows(
      buildVectorControlRows({
        itemKeyframes: selectedItemKeyframes,
        base: vectorBaseTransform,
        resolved: vectorResolvedTransform,
        preExpression: vectorPreExpressionTransform,
        relativeFrame,
        t,
      }),
      selectedItemKeyframes,
      surface,
      positionDimensionsSeparated,
    )
  }, [
    positionDimensionsSeparated,
    relativeFrame,
    selectedItemKeyframes,
    surface,
    t,
    vectorBaseTransform,
    vectorPreExpressionTransform,
    vectorResolvedTransform,
  ])
  const scaleAxesConstrained = clip?.transform?.aspectRatioLocked !== false
  const getNextVectorAxisValue = useCallback(
    (
      property: VectorAnimatableProperty,
      currentValue: { x: number; y: number },
      axis: 'x' | 'y',
      value: number,
    ) => {
      const nextValue = { ...currentValue, [axis]: value }
      if (property !== 'scale' || !scaleAxesConstrained) return nextValue

      const otherAxis = axis === 'x' ? 'y' : 'x'
      const ratio = Math.abs(currentValue[axis]) <= Number.EPSILON ? 1 : value / currentValue[axis]
      nextValue[otherAxis] = currentValue[otherAxis] * ratio
      return nextValue
    },
    [scaleAxesConstrained],
  )

  return {
    owners,
    owner,
    actionRefs,
    selectedItemKeyframes,
    allItemsById,
    maxItemEndFrame,
    allKeyframesByItemId,
    selectedKeyframes,
    currentFrame,
    allAvailableProperties,
    availableProperties,
    effectiveSelectedProperty,
    keyframesByProperty,
    trimmedKeyframeCount,
    handleTrimAnimation,
    selectedKeyframeIds,
    selectedEditorKeyframes,
    selectedEditorEasing,
    relativeFrame,
    transitionBlockedRanges,
    evaluated,
    vectorBaseTransform,
    vectorResolvedTransform,
    positionDimensionsSeparated,
    vectorControlRows,
    scaleAxesConstrained,
    getNextVectorAxisValue,
    proceduralPreview,
    canBakeProceduralMotion,
  }
}
