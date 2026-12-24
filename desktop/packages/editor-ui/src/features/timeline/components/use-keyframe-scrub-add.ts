import { useCallback, type RefObject } from 'react'
import { toast } from 'sonner'
import type { TFunction } from 'i18next'
import {
  resolveKeyframedScalarValue,
  resolveAnimatedTransform,
} from '@/features/timeline/deps/keyframes'
import { toVectorScalePercent } from '@/features/timeline/deps/keyframes-contract'
import { usePlaybackStore } from '@/shared/state/playback'
import * as timelineActions from '../stores/actions'
import { useKeyframesStore } from '../stores/keyframes-store'
import {
  duplicateVectorKeyframeEntry,
  getEditableVectorProxy,
} from './keyframe-graph-panel-model'
import { getOwnerBaseValue, type KeyframeOwner } from './keyframe-owner'
import type {
  AnimatableProperty,
  ItemKeyframes,
  Keyframe,
  KeyframeRef,
  VectorAnimatableProperty,
} from '@/types/keyframe'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
import type { TimelineItem } from '@/types/timeline'

interface UseKeyframeScrubAddParams {
  owner: KeyframeOwner | null
  selectedItemKeyframes: ItemKeyframes | null
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  vectorBaseTransform: ResolvedTransform | null
  canvas: CanvasSettings
  allItemsById: Record<string, TimelineItem>
  allKeyframesByItemId: Record<string, ItemKeyframes>
  t: TFunction
  isVectorFrameBlocked: (frame?: number) => boolean
  promoteVectorProperty: (
    property: VectorAnimatableProperty,
    override?: { axis: 'x' | 'y'; value: number },
    frame?: number,
  ) => void
  selectKeyframes: (refs: KeyframeRef[]) => void
  keyframeEditorScrubbingRef: RefObject<boolean>
}

export function useKeyframeScrubAdd({
  owner,
  selectedItemKeyframes,
  keyframesByProperty,
  vectorBaseTransform,
  canvas,
  allItemsById,
  allKeyframesByItemId,
  t,
  isVectorFrameBlocked,
  promoteVectorProperty,
  selectKeyframes,
  keyframeEditorScrubbingRef,
}: UseKeyframeScrubAddParams) {
  const handleScrub = useCallback(
    (clipRelativeFrame: number) => {
      if (!owner) return

      const absoluteFrame = owner.from + clipRelativeFrame

      usePlaybackStore.getState().setScrubFrame(absoluteFrame, owner.id)
    },
    [owner],
  )
  const handleSkim = useCallback(
    (clipRelativeFrame: number | null) => {
      const playback = usePlaybackStore.getState()
      if (clipRelativeFrame === null) {
        if (!keyframeEditorScrubbingRef.current) playback.setPreviewFrame(null)
        return
      }
      if (!owner || playback.isPlaying || keyframeEditorScrubbingRef.current) return
      playback.setPreviewFrame(
        owner.from + clipRelativeFrame,
        owner.id,
      )
    },
    [keyframeEditorScrubbingRef, owner],
  )
  const handleScrubStart = useCallback(() => {
    keyframeEditorScrubbingRef.current = true
    usePlaybackStore.getState().pause()
  }, [keyframeEditorScrubbingRef])

  const handleScrubEnd = useCallback(() => {
    keyframeEditorScrubbingRef.current = false
    usePlaybackStore.getState().setPreviewFrame(null)
  }, [keyframeEditorScrubbingRef])

  const addVectorKeyframe = useCallback(
    (property: AnimatableProperty, frame: number): boolean => {
      const proxy = getEditableVectorProxy(property, selectedItemKeyframes)
      if (!proxy || !owner || !vectorBaseTransform) return false
      const lane = useKeyframesStore
        .getState()
        .keyframesByItemId[owner.id]?.vectorProperties?.find(
          (candidate) => candidate.property === proxy.property,
        )
      if (!lane || lane.keyframes.length === 0) {
        promoteVectorProperty(proxy.property, undefined, frame)
        return true
      }
      if (isVectorFrameBlocked(frame)) {
        toast.error(t('timeline.keyframeEditor.transitionBlocked'))
        return true
      }

      const resolved = resolveAnimatedTransform(
        vectorBaseTransform,
        useKeyframesStore.getState().keyframesByItemId[owner.id],
        frame,
        {
          globalFrame: owner.from + frame,
          canvas,
          getItem: (itemId) => allItemsById[itemId],
          getKeyframes: (itemId) => allKeyframesByItemId[itemId],
        },
      )
      const value =
        proxy.property === 'position'
          ? { x: resolved.x, y: resolved.y }
          : proxy.property === 'scale'
            ? {
                x: toVectorScalePercent(resolved.width, vectorBaseTransform.width),
                y: toVectorScalePercent(resolved.height, vectorBaseTransform.height),
              }
            : { x: resolved.anchorX, y: resolved.anchorY }
      timelineActions.upsertVectorKeyframe(owner.id, proxy.property, {
        frame,
        value,
      })
      return true
    },
    [
      allItemsById,
      allKeyframesByItemId,
      canvas,
      isVectorFrameBlocked,
      promoteVectorProperty,
      selectedItemKeyframes,
      owner,
      t,
      vectorBaseTransform,
    ],
  )

  const handleAddKeyframe = useCallback(
    (property: AnimatableProperty, frame: number) => {
      if (!owner) return
      if (addVectorKeyframe(property, frame)) return

      const propKeyframes = keyframesByProperty[property] ?? []
      const baseValue = getOwnerBaseValue(owner, property, canvas)
      const value = resolveKeyframedScalarValue(propKeyframes, frame, baseValue, {
        itemId: owner.id,
        property,
        globalFrame: owner.from + frame,
      })

      timelineActions.addKeyframe(owner.id, property, frame, value)
    },
    [addVectorKeyframe, canvas, keyframesByProperty, owner],
  )
  const handleDuplicateKeyframes = useCallback(
    (entries: Array<{ ref: KeyframeRef; frame: number; value: number }>) => {
      if (!owner || entries.length === 0) return

      const insertedVectorRefs: KeyframeRef[] = []
      const duplicatedVectorKeys = new Set<string>()
      const payloads = entries.flatMap(({ ref, frame, value }) => {
        const proxy = getEditableVectorProxy(ref.property, selectedItemKeyframes)
        if (proxy && vectorBaseTransform) {
          const insertedRef = duplicateVectorKeyframeEntry({
            ref,
            frame,
            value,
            proxy,
            itemId: owner.id,
            itemKeyframes: selectedItemKeyframes ?? undefined,
            baseTransform: vectorBaseTransform,
            duplicatedKeys: duplicatedVectorKeys,
          })
          if (insertedRef) insertedVectorRefs.push(insertedRef)
          return []
        }

        const sourceKeyframe = keyframesByProperty[ref.property]?.find(
          (keyframe) => keyframe.id === ref.keyframeId,
        )
        if (!sourceKeyframe) {
          return []
        }

        return [
          {
            itemId: owner.id,
            property: ref.property,
            frame,
            value,
            easing: sourceKeyframe.easing,
            easingConfig: sourceKeyframe.easingConfig,
          },
        ]
      })

      const insertedIds = payloads.length > 0 ? timelineActions.addKeyframes(payloads) : []
      const insertedRefs = insertedIds.map((keyframeId, index) => ({
        itemId: owner.id,
        property: payloads[index]!.property,
        keyframeId,
      }))

      const nextSelection = [...insertedVectorRefs, ...insertedRefs]
      if (nextSelection.length > 0) {
        selectKeyframes(nextSelection)
      }
    },
    [
      keyframesByProperty,
      selectKeyframes,
      owner,
      selectedItemKeyframes,
      vectorBaseTransform,
    ],
  )

  return {
    handleScrub,
    handleSkim,
    handleScrubStart,
    handleScrubEnd,
    handleAddKeyframe,
    handleDuplicateKeyframes,
  }
}
