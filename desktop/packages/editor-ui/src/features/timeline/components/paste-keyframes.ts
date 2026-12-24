import type { TFunction } from 'i18next'
import { toast } from 'sonner'
import {
  VECTOR_PROPERTY_PAIRS,
  buildVectorPromotionPlan,
  getEditorVectorKeyframeId,
  getTransitionBlockedRanges,
  getVectorPropertyProxy,
  resolveAnimatedTransform,
  toVectorScalePercent,
  type VectorPropertyProxy,
} from '@/features/timeline/deps/keyframes-contract'
import { getSourceDimensions, resolveTransform } from '@/features/timeline/deps/composition-runtime'
import type {
  AnimatableProperty,
  ItemKeyframes,
  KeyframeClipboard,
  KeyframeRef,
  VectorAnimatableProperty,
} from '@/types/keyframe'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
import type { TimelineItem } from '@/types/timeline'
import { submitKeyframesMutation } from '../stores/actions/keyframe-actions'
import { useItemsStore } from '../stores/items-store'
import { useKeyframeSelectionStore } from '../stores/keyframe-selection-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { getActiveSessionCompositionId, useSessionStore } from '../stores/session-store'
import { useTransitionsStore } from '../stores/transitions-store'
import { isVectorPropertySeparated } from './edit-keyframe-panel-model'
import {
  VECTOR_COMPOUND_PRIMARY,
  applyVectorPromotion,
  supportsVectorTransform,
} from './keyframe-graph-panel-model'
import { clipOf, getOwnerProperties, type KeyframeOwner } from './keyframe-owner'

type ClipboardKey = KeyframeClipboard['keyframes'][number]
type ScalarPastePayload = ClipboardKey & { itemId: string }
type VectorPastePayload = ClipboardKey & {
  vectorProperty: VectorAnimatableProperty
  axis: 'x' | 'y'
}

function isPastePropertySupported(
  availableProperties: AnimatableProperty[],
  property: AnimatableProperty,
  vector: VectorPropertyProxy | null,
): boolean {
  if (availableProperties.includes(property)) return true
  if (!vector) return false
  return availableProperties.includes(VECTOR_COMPOUND_PRIMARY[vector.property])
}

export function buildKeyframePastePlan(params: {
  clipboard: KeyframeClipboard
  item: Pick<TimelineItem, 'id' | 'durationInFrames'>
  anchorFrame: number
  availableProperties: AnimatableProperty[]
  blockedRanges: ReturnType<typeof getTransitionBlockedRanges>
  supportsVectors: boolean
  baseTransform?: Pick<ResolvedTransform, 'width' | 'height'> | null
  itemKeyframes?: ItemKeyframes | null
}): {
  scalarPayloads: ScalarPastePayload[]
  vectorPayloads: VectorPastePayload[]
  skippedUnsupported: number
  skippedBlocked: number
  skippedCollision: number
  skippedOutside: number
} {
  const scalarPayloads: ScalarPastePayload[] = []
  const vectorPayloads: VectorPastePayload[] = []
  let skippedUnsupported = 0
  let skippedBlocked = 0
  let skippedCollision = 0
  let skippedOutside = 0
  const targets = new Set<string>()
  for (const keyframe of params.clipboard.keyframes) {
    const proxy = getVectorPropertyProxy(keyframe.property)
    const vector = params.supportsVectors && proxy && !isVectorPropertySeparated(params.itemKeyframes, proxy.property)
      ? proxy : null
    const axes = keyframe.vector && proxy
      ? VECTOR_PROPERTY_PAIRS.find((pair) => pair.property === proxy.property)
      : undefined
    // A separated lane must accept both components or the whole diamond is skipped.
    const canSplit = axes && params.availableProperties.includes(axes.primary) &&
      params.availableProperties.includes(axes.secondary) &&
      (axes.property !== 'scale' || params.baseTransform)
    if (!isPastePropertySupported(params.availableProperties, keyframe.property, vector) ||
        (keyframe.vector && !vector && !canSplit)) {
      skippedUnsupported += 1
      continue
    }
    const frame = params.anchorFrame + keyframe.frame
    if (frame < 0 || frame >= params.item.durationInFrames) {
      skippedOutside += 1
      continue
    }
    if (params.blockedRanges.some((r) => frame >= r.start && frame < r.end)) {
      skippedBlocked += 1
      continue
    }
    const destinations = (axes ? [axes.primary, axes.secondary] : [keyframe.property])
      .map((property) => `${property}:${frame}`)
    if (destinations.some((target) => targets.has(target))) {
      skippedCollision += 1
      continue
    }
    for (const target of destinations) targets.add(target)
    if (vector) {
      vectorPayloads.push({ ...keyframe, frame, vectorProperty: vector.property, axis: vector.axis })
    } else if (keyframe.vector && axes) {
      const { x, y } = keyframe.vector.value
      const { easing, easingConfig } = keyframe
      const base = axes.property === 'scale' ? params.baseTransform : null
      const common = { itemId: params.item.id, frame, easing, easingConfig }
      scalarPayloads.push(
        { ...common, property: axes.primary, value: base ? base.width * (x / 100) : x },
        { ...common, property: axes.secondary, value: base ? base.height * (y / 100) : y },
      )
    } else {
      scalarPayloads.push({ ...keyframe, frame, itemId: params.item.id })
    }
  }
  return { scalarPayloads, vectorPayloads, skippedUnsupported, skippedBlocked, skippedCollision, skippedOutside }
}

// Mutates the draft inside the single paste command. A vector key is one diamond,
// even when the editor selected it through only one axis.
export function pasteVectorKeyframePayload(params: {
  payload: VectorPastePayload
  item: TimelineItem
  baseTransform: ReturnType<typeof resolveTransform>
  canvas: CanvasSettings
  getItem: (itemId: string) => TimelineItem | undefined
  getKeyframes: (itemId: string) => ItemKeyframes | undefined
}): KeyframeRef | null {
  const itemKeyframes = params.getKeyframes(params.item.id)
  const { vector, axis, vectorProperty, frame, easing, easingConfig } = params.payload
  const axisValue = vectorProperty === 'scale'
    ? toVectorScalePercent(params.payload.value, axis === 'x' ? params.baseTransform.width : params.baseTransform.height)
    : params.payload.value
  const lane = itemKeyframes?.vectorProperties?.find(
    (candidate) => candidate.property === vectorProperty,
  )
  if (!lane?.keyframes.length) {
    const plan = buildVectorPromotionPlan({
      property: vectorProperty,
      itemKeyframes,
      baseTransform: params.baseTransform,
      includeFrame: frame,
    })
    const target = plan.vectorProperty.keyframes.find((keyframe) => keyframe.frame === frame)
    if (!target) return null
    target.value = vector?.value ?? { ...target.value, [axis]: axisValue }
    target.spatial = vector?.spatial
    target.temporalEase = vector?.temporalEase
    target.easing = easing
    target.easingConfig = easingConfig
    applyVectorPromotion({ itemId: params.item.id, plan, commit: false })
    return {
      itemId: params.item.id,
      property: params.payload.property,
      keyframeId: getEditorVectorKeyframeId(target.id, axis),
    }
  }

  let value = vector?.value
  if (!value) {
    const existing = lane.keyframes.find((key) => key.frame === frame)
    const resolved = resolveAnimatedTransform(params.baseTransform, itemKeyframes, frame, {
      globalFrame: params.item.from + frame, canvas: params.canvas,
      getItem: params.getItem, getKeyframes: params.getKeyframes,
    })
    const fallback = vectorProperty === 'position'
      ? { x: resolved.x, y: resolved.y }
      : vectorProperty === 'anchor'
        ? { x: resolved.anchorX, y: resolved.anchorY }
        : {
            x: toVectorScalePercent(resolved.width, params.baseTransform.width),
            y: toVectorScalePercent(resolved.height, params.baseTransform.height),
          }
    value = { ...(existing?.value ?? fallback), [axis]: axisValue }
  }
  const keyframeId = useKeyframesStore.getState()._upsertVectorKeyframe(params.item.id, vectorProperty, {
    frame, value, easing, easingConfig,
    temporalEase: vector?.temporalEase, spatial: vector?.spatial,
  })
  return {
    itemId: params.item.id,
    property: params.payload.property,
    keyframeId: getEditorVectorKeyframeId(keyframeId, axis),
  }
}

export function buildPasteSkipReasons(
  t: TFunction,
  skippedUnsupported: number,
  skippedBlocked: number,
  skippedOutside: number,
  skippedCollision: number,
): string[] {
  const reasons: string[] = []
  if (skippedUnsupported > 0) {
    reasons.push(t('timeline.keyframeEditor.reasonUnsupported', { count: skippedUnsupported }))
  }
  if (skippedBlocked > 0) {
    reasons.push(t('timeline.keyframeEditor.transitionBlocked'))
  }
  if (skippedCollision > 0) {
    reasons.push(t('timeline.keyframeEditor.reasonBlocked', { count: skippedCollision }))
  }
  if (skippedOutside > 0) {
    reasons.push(t('timeline.keyframeEditor.trimmedKeyframesDetail', { count: skippedOutside }))
  }
  return reasons
}

/** `offset`: as far from the clip's start as the copied keys were from theirs. */
export type KeyframePasteAnchor = 'playhead' | 'offset'

export interface KeyframePasteTarget {
  owner: KeyframeOwner
  baseTransform: ResolvedTransform | null
  plan: ReturnType<typeof buildKeyframePastePlan>
}

const pendingCutPastes = new WeakSet<KeyframeClipboard>()

/** What the clipboard becomes on each owner that has at least one of its properties. */
export function planKeyframePaste(params: {
  clipboard: KeyframeClipboard
  owners: readonly KeyframeOwner[]
  anchor: KeyframePasteAnchor
  currentFrame: number
  canvas: CanvasSettings
}): KeyframePasteTarget[] {
  const { clipboard, canvas } = params
  const { keyframesByItemId } = useKeyframesStore.getState()
  const { transitions } = useTransitionsStore.getState()
  const all = params.owners.map((owner) => ({
    owner,
    itemKeyframes: keyframesByItemId[owner.id],
    availableProperties: getOwnerProperties(owner, keyframesByItemId[owner.id]),
    baseTransform: supportsVectorTransform(owner)
      ? resolveTransform(owner, canvas, getSourceDimensions(owner))
      : null,
  }))
  // The sound linked to a selected clip takes no position: that is no failure of the paste.
  const able = all.filter(({ availableProperties, baseTransform }) =>
    clipboard.keyframes.some(({ property }) =>
      isPastePropertySupported(
        availableProperties,
        property,
        baseTransform ? getVectorPropertyProxy(property) : null,
      ),
    ),
  )
  const targets = able.length > 0 ? able : all
  return targets.map(({ owner, itemKeyframes, availableProperties, baseTransform }) => {
    const playhead = params.currentFrame - owner.from
    const nearest = Math.max(0, Math.min(owner.durationInFrames - 1, playhead))
    return {
      owner,
      baseTransform,
      plan: buildKeyframePastePlan({
        clipboard,
        item: owner,
        anchorFrame:
          params.anchor === 'offset'
            ? clipboard.originFrame
            : targets.length === 1
              ? nearest
              : playhead,
        availableProperties,
        blockedRanges: getTransitionBlockedRanges(owner.id, owner, transitions),
        supportsVectors: baseTransform !== null,
        baseTransform,
        itemKeyframes,
      }),
    }
  })
}

/** The draft edit of a paste: it runs inside one keyframes mutation. */
function applyPastePlans(
  targets: readonly KeyframePasteTarget[],
  canvas: CanvasSettings,
): KeyframeRef[] {
  return targets.flatMap(({ owner, baseTransform, plan }) => {
    const item = clipOf(owner)
    const refs: KeyframeRef[] = []
    if (item && baseTransform) {
      for (const payload of plan.vectorPayloads) {
        const ref = pasteVectorKeyframePayload({
          payload,
          item,
          baseTransform,
          canvas,
          getItem: (itemId) => useItemsStore.getState().itemById[itemId],
          // Each payload changes the draft that the next one reads.
          getKeyframes: (itemId) => useKeyframesStore.getState().keyframesByItemId[itemId],
        })
        if (ref) refs.push(ref)
      }
    }
    const ids = useKeyframesStore.getState()._addKeyframes(plan.scalarPayloads)
    ids.forEach((keyframeId, index) =>
      refs.push({ itemId: owner.id, property: plan.scalarPayloads[index]!.property, keyframeId }),
    )
    return refs
  })
}

/** Pastes the copied keys on every owner, in one undo step. */
export async function pasteKeyframes(params: {
  owners: readonly KeyframeOwner[]
  anchor: KeyframePasteAnchor
  currentFrame: number
  canvas: CanvasSettings
  t: TFunction
}): Promise<void> {
  const { canvas, t } = params
  const { pendingCut, clipboard: copied } = useKeyframeSelectionStore.getState()
  const clipboard = pendingCut ?? copied
  if (params.owners.length === 0 || !clipboard?.keyframes.length) return
  const compositionId = getActiveSessionCompositionId()
  if (pendingCut) await useSessionStore.getState().flush()
  // The owners belong to the composition the person pasted in.
  if (getActiveSessionCompositionId() !== compositionId) return
  const selection = useKeyframeSelectionStore.getState()
  if (clipboard !== selection.clipboard || pendingCutPastes.has(clipboard)) return
  const { isCut } = selection

  const targets = planKeyframePaste({ ...params, clipboard })
  const count = (of: (plan: KeyframePasteTarget['plan']) => number) =>
    targets.reduce((total, { plan }) => total + of(plan), 0)
  const unsupported = count((plan) => plan.skippedUnsupported)
  const blocked = count((plan) => plan.skippedBlocked)
  const outside = count((plan) => plan.skippedOutside)
  const collision = count((plan) => plan.skippedCollision)
  const skippedCount = unsupported + blocked + outside + collision
  const reasons = buildPasteSkipReasons(t, unsupported, blocked, outside, collision).join('. ')

  if (isCut && skippedCount > 0) {
    toast.warning(t('timeline.keyframeEditor.unableToPasteCut'), {
      description: t('timeline.keyframeEditor.unableToPasteCutDescription', { reasons }),
    })
    return
  }
  const payloadCount = count((plan) => plan.scalarPayloads.length + plan.vectorPayloads.length)
  if (payloadCount === 0) {
    toast.warning(t('timeline.keyframeEditor.noKeyframesPasted'), { description: reasons })
    return
  }

  if (isCut) pendingCutPastes.add(clipboard)
  submitKeyframesMutation(
    'ADD_KEYFRAMES',
    targets.map(({ owner }) => owner.id),
    () => applyPastePlans(targets, canvas),
    { count: payloadCount },
    (pasted) => {
      const keys = useKeyframeSelectionStore.getState()
      if (isCut && keys.clipboard === clipboard) keys.clearClipboard()
      if (pasted.length > 0) keys.selectKeyframes(pasted)
      else keys.clearSelection()
      const summary = isCut
        ? t('timeline.keyframeEditor.movedKeyframes', { count: pasted.length })
        : t('timeline.keyframeEditor.pastedKeyframes', { count: pasted.length })
      if (skippedCount === 0) toast.success(summary)
      else {
        toast.warning(summary, {
          description: t('timeline.keyframeEditor.skippedDescription', {
            count: skippedCount,
            reasons,
          }),
        })
      }
    },
  )
  if (isCut) {
    void useSessionStore.getState().flush().then(() => pendingCutPastes.delete(clipboard))
  }
}
