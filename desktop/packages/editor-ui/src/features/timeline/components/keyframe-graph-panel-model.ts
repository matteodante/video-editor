import type { TFunction } from 'i18next'
import {
  buildVectorPromotionPlan,
  resolveKeyframedScalarValue,
  remapLegacyVectorPromotionIdentities,
  type getTransitionBlockedRanges,
} from '@/features/timeline/deps/keyframes'
import {
  findStoredVectorKeyframe,
  getEditorVectorKeyframeId,
  getLegacyVectorKeyframeId,
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
  toVectorScalePercent,
  type VectorPropertyProxy,
} from '@/features/timeline/deps/keyframes-contract'
import { getSourceDimensions, resolveTransform } from '@/features/timeline/deps/composition-runtime'
import {
  getDirectPropertyLinks,
  isTransformAnimatableProperty,
} from '@/types/keyframe'
import type {
  AnimatableProperty,
  DirectLinkableProperty,
  EasingConfig,
  EasingType,
  ItemKeyframes,
  Keyframe,
  KeyframeRef,
  PropertyKeyframes,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
import type { TimelineItem } from '@/types/timeline'
import * as timelineActions from '../stores/actions'
import { useKeyframesStore } from '../stores/keyframes-store'
import { isVectorPropertySeparated, resolveEditorScalarLane } from './edit-keyframe-panel-model'
import { getOwnerBaseValue, type KeyframeOwner } from './keyframe-owner'

export function getEditableVectorProxy(
  property: AnimatableProperty,
  itemKeyframes: ItemKeyframes | null | undefined,
): VectorPropertyProxy | null {
  const proxy = getVectorPropertyProxy(property)
  if (!proxy || isVectorPropertySeparated(itemKeyframes, proxy.property)) return null
  return proxy
}

export function buildLegacyVectorPromotionAtFrame(params: {
  property: VectorAnimatableProperty
  itemKeyframes: ItemKeyframes | undefined
  baseTransform: ReturnType<typeof resolveTransform>
  frame: number
}) {
  const plan = buildVectorPromotionPlan(params)
  const keyframe = plan.vectorProperty.keyframes.find(
    (candidate) => candidate.frame === params.frame,
  )
  return keyframe ? { plan, keyframe } : null
}

export function applyVectorPromotion(params: {
  itemId: string
  plan: ReturnType<typeof buildVectorPromotionPlan>
  commit: boolean
}) {
  if (params.commit) {
    timelineActions.promoteTransformToVector(
      params.itemId,
      params.plan.vectorProperty,
      params.plan.removeScalarProperties,
    )
    return
  }
  useKeyframesStore
    .getState()
    ._replaceScalarPropertiesWithVectorProperty(
      params.itemId,
      params.plan.vectorProperty,
      params.plan.removeScalarProperties,
    )
}

export function duplicateVectorKeyframeEntry(params: {
  ref: KeyframeRef
  frame: number
  value: number
  proxy: { property: VectorAnimatableProperty; axis: 'x' | 'y' }
  itemId: string
  itemKeyframes: ItemKeyframes | undefined
  baseTransform: ReturnType<typeof resolveTransform>
  duplicatedKeys: Set<string>
}): KeyframeRef | null {
  const storedId = getStoredVectorKeyframeId(params.ref.keyframeId, params.proxy.axis)
  const duplicateKey = `${params.proxy.property}:${storedId}:${params.frame}`
  if (params.duplicatedKeys.has(duplicateKey)) return null
  params.duplicatedKeys.add(duplicateKey)

  const source = findStoredVectorKeyframe(params.itemKeyframes, params.proxy.property, storedId)
  if (source) {
    const keyframeId = timelineActions.upsertVectorKeyframe(params.itemId, params.proxy.property, {
      frame: params.frame,
      value: { ...source.value, [params.proxy.axis]: params.value },
      easing: source.easing,
      easingConfig: source.easingConfig,
      temporalEase: source.temporalEase,
      spatial: source.spatial,
    })
    return keyframeId
      ? {
          itemId: params.itemId,
          property: params.ref.property,
          keyframeId: params.proxy.axis === 'y' ? `${keyframeId}:y` : keyframeId,
        }
      : null
  }

  const plan = buildVectorPromotionPlan({
    property: params.proxy.property,
    itemKeyframes: params.itemKeyframes,
    baseTransform: params.baseTransform,
    includeFrame: params.frame,
  })
  const target = plan.vectorProperty.keyframes.find((keyframe) => keyframe.frame === params.frame)
  if (!target) return null
  target.value = { ...target.value, [params.proxy.axis]: params.value }
  applyVectorPromotion({ itemId: params.itemId, plan, commit: true })
  return {
    itemId: params.itemId,
    property: params.ref.property,
    keyframeId: params.proxy.axis === 'y' ? `${target.id}:y` : target.id,
  }
}

export const VECTOR_COMPOUND_PRIMARY: Record<VectorAnimatableProperty, 'x' | 'width' | 'anchorX'> = {
  position: 'x',
  scale: 'width',
  anchor: 'anchorX',
}

export function recordPromotedVectorDragIds(
  dragIds: Map<string, string>,
  property: VectorAnimatableProperty,
  identityRemap: ReturnType<typeof remapLegacyVectorPromotionIdentities>,
) {
  for (const [legacyEditorId, promotedStoredId] of identityRemap.storedIdByLegacyEditorId) {
    dragIds.set(`${property}:${legacyEditorId}`, promotedStoredId)
  }
}

export type KeyframeMoveEntry = { ref: KeyframeRef; newFrame: number; newValue: number }

export interface PendingVectorMove {
  property: VectorAnimatableProperty
  keyframeId: string
  frame: number
  value: { x: number; y: number }
}

export function promoteLegacyVectorEntryForMove(params: {
  entry: KeyframeMoveEntry
  itemId: string
  itemKeyframes: ItemKeyframes | null | undefined
  baseTransform: ResolvedTransform
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  selectedKeyframes: KeyframeRef[]
  storedIdByDragKey: Map<string, string>
  promotedDragIds: Map<string, string>
}): ReturnType<typeof remapLegacyVectorPromotionIdentities> | null {
  const { ref } = params.entry
  const proxy = getEditableVectorProxy(ref.property, params.itemKeyframes)
  if (!proxy) return null
  const dragKey = `${proxy.property}:${ref.keyframeId}`
  const storedId =
    params.storedIdByDragKey.get(dragKey) ?? getStoredVectorKeyframeId(ref.keyframeId, proxy.axis)
  const currentItemKeyframes = useKeyframesStore.getState().keyframesByItemId[params.itemId]
  if (findStoredVectorKeyframe(currentItemKeyframes, proxy.property, storedId)) return null
  const previewKeyframe = params.keyframesByProperty[ref.property]?.find(
    (keyframe) => keyframe.id === ref.keyframeId,
  )
  if (!previewKeyframe) return null
  const promotion = buildLegacyVectorPromotionAtFrame({
    property: proxy.property,
    itemKeyframes: currentItemKeyframes,
    baseTransform: params.baseTransform,
    frame: previewKeyframe.frame,
  })
  if (!promotion) return null
  const identityRemap = remapLegacyVectorPromotionIdentities({
    itemId: params.itemId,
    property: proxy.property,
    vectorKeyframes: promotion.plan.vectorProperty.keyframes,
    keyframesByProperty: params.keyframesByProperty,
    selectedKeyframes: params.selectedKeyframes,
  })
  recordPromotedVectorDragIds(params.storedIdByDragKey, proxy.property, identityRemap)
  recordPromotedVectorDragIds(params.promotedDragIds, proxy.property, identityRemap)
  useKeyframesStore
    .getState()
    ._replaceScalarPropertiesWithVectorProperty(
      params.itemId,
      promotion.plan.vectorProperty,
      promotion.plan.removeScalarProperties,
    )
  return identityRemap
}

export function applyScalarKeyframeMove(
  entry: KeyframeMoveEntry,
  itemKeyframes: ItemKeyframes | undefined,
  blockedRanges: ReturnType<typeof getTransitionBlockedRanges>,
  updateKeyframe: (
    itemId: string,
    property: AnimatableProperty,
    keyframeId: string,
    updates: { frame: number; value: number },
  ) => void,
) {
  const { ref, newFrame, newValue } = entry
  const currentKeyframe = itemKeyframes?.properties
    .find((property) => property.property === ref.property)
    ?.keyframes.find((keyframe) => keyframe.id === ref.keyframeId)
  updateKeyframe(ref.itemId, ref.property, ref.keyframeId, {
    frame: clampFrameToBlockedRanges(
      Math.max(0, Math.round(newFrame)),
      currentKeyframe?.frame ?? newFrame,
      blockedRanges,
    ),
    value: newValue,
  })
}

function queueVectorKeyframeMove(params: {
  entry: KeyframeMoveEntry
  proxy: VectorPropertyProxy
  itemKeyframes: ItemKeyframes | undefined
  blockedRanges: ReturnType<typeof getTransitionBlockedRanges>
  storedIdByDragKey: Map<string, string>
  pendingMoves: Map<string, PendingVectorMove>
}) {
  const { ref, newFrame, newValue } = params.entry
  const dragKey = `${params.proxy.property}:${ref.keyframeId}`
  const storedId =
    params.storedIdByDragKey.get(dragKey) ??
    getStoredVectorKeyframeId(ref.keyframeId, params.proxy.axis)
  const currentKeyframe = findStoredVectorKeyframe(
    params.itemKeyframes,
    params.proxy.property,
    storedId,
  )
  if (!currentKeyframe) return
  const updateKey = `${params.proxy.property}:${storedId}`
  const pending = params.pendingMoves.get(updateKey)
  params.pendingMoves.set(updateKey, {
    property: params.proxy.property,
    keyframeId: storedId,
    frame: clampFrameToBlockedRanges(
      Math.max(0, Math.round(newFrame)),
      currentKeyframe.frame,
      params.blockedRanges,
    ),
    value: { ...(pending?.value ?? currentKeyframe.value), [params.proxy.axis]: newValue },
  })
}

export function applyKeyframeMoveEntry(params: {
  entry: KeyframeMoveEntry
  itemKeyframes: ItemKeyframes | undefined
  selectedItemKeyframes: ItemKeyframes | null | undefined
  blockedRanges: ReturnType<typeof getTransitionBlockedRanges>
  storedIdByDragKey: Map<string, string>
  pendingMoves: Map<string, PendingVectorMove>
  updateKeyframe: (
    itemId: string,
    property: AnimatableProperty,
    keyframeId: string,
    updates: { frame: number; value: number },
  ) => void
}) {
  const proxy = getEditableVectorProxy(params.entry.ref.property, params.selectedItemKeyframes)
  if (!proxy) {
    applyScalarKeyframeMove(
      params.entry,
      params.itemKeyframes,
      params.blockedRanges,
      params.updateKeyframe,
    )
    return
  }
  queueVectorKeyframeMove({
    entry: params.entry,
    proxy,
    itemKeyframes: params.itemKeyframes,
    blockedRanges: params.blockedRanges,
    storedIdByDragKey: params.storedIdByDragKey,
    pendingMoves: params.pendingMoves,
  })
}

export function clampFrameToBlockedRanges(
  frame: number,
  initialFrame: number,
  blockedRanges: ReturnType<typeof getTransitionBlockedRanges>,
): number {
  for (const range of blockedRanges) {
    if (frame >= range.start && frame < range.end) {
      if (initialFrame < range.start) return range.start - 1
      if (initialFrame >= range.end) return range.end
      const distToStart = frame - range.start
      const distToEnd = range.end - frame
      return distToStart < distToEnd ? range.start - 1 : range.end
    }
  }
  return frame
}


export type KeyframeEditorSurface = 'default' | 'edit' | 'motion'

export function supportsVectorTransform(owner: KeyframeOwner | null): owner is TimelineItem {
  return Boolean(
    owner && owner.type !== 'camera' && owner.type !== 'audio' && owner.type !== 'adjustment',
  )
}

export function getBezierEditorEasing(_easing: EasingType | undefined): EasingType {
  return 'cubic-bezier'
}

export function applyVectorBezierHandleMove(params: {
  itemId: string
  property: VectorAnimatableProperty
  keyframe: VectorKeyframe
  bezier: NonNullable<EasingConfig['bezier']>
}): void {
  const store = useKeyframesStore.getState()
  const preservedIn = params.keyframe.temporalEase?.in
  store._updateVectorKeyframe(params.itemId, params.property, params.keyframe.id, {
    easing: getBezierEditorEasing(params.keyframe.easing),
    easingConfig: { type: 'cubic-bezier', bezier: params.bezier },
    temporalEase: preservedIn ? { in: preservedIn } : undefined,
  })

  const sorted = useKeyframesStore
    .getState()
    .getVectorKeyframesForProperty(params.itemId, params.property)
    .toSorted((left, right) => left.frame - right.frame)
  const index = sorted.findIndex((candidate) => candidate.id === params.keyframe.id)
  const nextKeyframe = index >= 0 ? sorted[index + 1] : undefined
  if (nextKeyframe?.temporalEase?.in) {
    const preservedOut = nextKeyframe.temporalEase.out
    useKeyframesStore
      .getState()
      ._updateVectorKeyframe(params.itemId, params.property, nextKeyframe.id, {
        temporalEase: preservedOut ? { out: preservedOut } : undefined,
      })
  }
}

export interface VectorEditorRow {
  property: VectorAnimatableProperty
  proxyProperty: 'x' | 'width' | 'anchorX'
  secondaryProxyProperty: 'y' | 'height' | 'anchorY'
  label: string
  value: { x: number; y: number }
  preExpressionValue: { x: number; y: number }
  unit: string
  keyframes: NonNullable<ItemKeyframes['vectorProperties']>[number]['keyframes']
  currentKeyframeId?: string
  persisted: boolean
}

function getPersistedVectorLane(
  itemKeyframes: ItemKeyframes | null | undefined,
  property: VectorAnimatableProperty,
) {
  return itemKeyframes?.vectorProperties?.find((candidate) => candidate.property === property)
}

function getVectorEditorLane(
  property: VectorAnimatableProperty,
  itemKeyframes: ItemKeyframes | null | undefined,
  baseTransform: ResolvedTransform,
) {
  return (
    getPersistedVectorLane(itemKeyframes, property) ??
    buildVectorPromotionPlan({
      property,
      itemKeyframes: itemKeyframes ?? undefined,
      baseTransform,
      createId: (frame) => getLegacyVectorKeyframeId(property, frame),
    }).vectorProperty
  )
}

function addVectorProxyKeyframes(
  result: Partial<Record<AnimatableProperty, Keyframe[]>>,
  itemKeyframes: ItemKeyframes | null | undefined,
  baseTransform: ResolvedTransform,
  fps: number,
) {
  const lanes = {
    position: getVectorEditorLane('position', itemKeyframes, baseTransform),
    scale: getVectorEditorLane('scale', itemKeyframes, baseTransform),
    anchor: getVectorEditorLane('anchor', itemKeyframes, baseTransform),
  }
  result.x = resolveEditorScalarLane(
    itemKeyframes,
    'position',
    'x',
    'x',
    lanes.position.keyframes,
    fps,
  )
  result.y = resolveEditorScalarLane(
    itemKeyframes,
    'position',
    'y',
    'y',
    lanes.position.keyframes,
    fps,
  )
  result.width = resolveEditorScalarLane(
    itemKeyframes,
    'scale',
    'width',
    'x',
    lanes.scale.keyframes,
    fps,
  )
  result.height = resolveEditorScalarLane(
    itemKeyframes,
    'scale',
    'height',
    'y',
    lanes.scale.keyframes,
    fps,
  )
  result.anchorX = resolveEditorScalarLane(
    itemKeyframes,
    'anchor',
    'anchorX',
    'x',
    lanes.anchor.keyframes,
    fps,
  )
  result.anchorY = resolveEditorScalarLane(
    itemKeyframes,
    'anchor',
    'anchorY',
    'y',
    lanes.anchor.keyframes,
    fps,
  )
}

function trimEditorKeyframesToDuration(
  result: Partial<Record<AnimatableProperty, Keyframe[]>>,
  duration: number,
) {
  for (const property of Object.keys(result) as AnimatableProperty[]) {
    result[property] = result[property]?.filter((keyframe) => keyframe.frame < duration) ?? []
  }
}

export function buildEditorKeyframesByProperty(params: {
  properties: AnimatableProperty[]
  owner: KeyframeOwner | null
  itemKeyframes: ItemKeyframes | null | undefined
  canvas: CanvasSettings
  trimToItemBounds: boolean
}): Partial<Record<AnimatableProperty, Keyframe[]>> {
  if (!params.owner) return {}
  const stored = new Map(
    (params.itemKeyframes?.properties ?? []).map((property) => [
      property.property,
      property.keyframes,
    ]),
  )
  const result = Object.fromEntries(
    params.properties.map((property) => [property, stored.get(property) ?? []]),
  ) as Partial<Record<AnimatableProperty, Keyframe[]>>
  if (supportsVectorTransform(params.owner)) {
    addVectorProxyKeyframes(
      result,
      params.itemKeyframes,
      resolveTransform(params.owner, params.canvas, getSourceDimensions(params.owner)),
      params.canvas.fps,
    )
  }
  if (params.trimToItemBounds) trimEditorKeyframesToDuration(result, params.owner.durationInFrames)
  return result
}

export function buildVectorControlRows(params: {
  itemKeyframes: ItemKeyframes | null | undefined
  base: ResolvedTransform
  resolved: ResolvedTransform
  preExpression: ResolvedTransform
  relativeFrame: number
  t: TFunction
}): VectorEditorRow[] {
  const positionLane = getVectorEditorLane('position', params.itemKeyframes, params.base)
  const scaleLane = getVectorEditorLane('scale', params.itemKeyframes, params.base)
  const anchorLane = getVectorEditorLane('anchor', params.itemKeyframes, params.base)
  return [
    {
      property: 'position',
      proxyProperty: 'x',
      secondaryProxyProperty: 'y',
      label: params.t('editor.layoutSection.position', { defaultValue: 'Position' }),
      value: { x: params.resolved.x, y: params.resolved.y },
      preExpressionValue: { x: params.preExpression.x, y: params.preExpression.y },
      unit: 'px',
      keyframes: positionLane.keyframes,
      currentKeyframeId: positionLane.keyframes.find(
        (keyframe) => keyframe.frame === params.relativeFrame,
      )?.id,
      persisted: Boolean(getPersistedVectorLane(params.itemKeyframes, 'position')),
    },
    {
      property: 'scale',
      proxyProperty: 'width',
      secondaryProxyProperty: 'height',
      label: params.t('editor.textProperties.scale', { defaultValue: 'Scale' }),
      value: {
        x: toVectorScalePercent(params.resolved.width, params.base.width),
        y: toVectorScalePercent(params.resolved.height, params.base.height),
      },
      preExpressionValue: {
        x: toVectorScalePercent(params.preExpression.width, params.base.width),
        y: toVectorScalePercent(params.preExpression.height, params.base.height),
      },
      unit: '%',
      keyframes: scaleLane.keyframes,
      currentKeyframeId: scaleLane.keyframes.find(
        (keyframe) => keyframe.frame === params.relativeFrame,
      )?.id,
      persisted: Boolean(getPersistedVectorLane(params.itemKeyframes, 'scale')),
    },
    {
      property: 'anchor',
      proxyProperty: 'anchorX',
      secondaryProxyProperty: 'anchorY',
      label: params.t('editor.layoutSection.anchor', { defaultValue: 'Anchor' }),
      value: { x: params.resolved.anchorX, y: params.resolved.anchorY },
      preExpressionValue: {
        x: params.preExpression.anchorX,
        y: params.preExpression.anchorY,
      },
      unit: 'px',
      keyframes: anchorLane.keyframes,
      currentKeyframeId: anchorLane.keyframes.find(
        (keyframe) => keyframe.frame === params.relativeFrame,
      )?.id,
      persisted: Boolean(getPersistedVectorLane(params.itemKeyframes, 'anchor')),
    },
  ]
}

export function filterVectorControlRows(
  rows: VectorEditorRow[],
  itemKeyframes: ItemKeyframes | null | undefined,
  surface: KeyframeEditorSurface | undefined,
  positionDimensionsSeparated: boolean,
): VectorEditorRow[] {
  if (surface !== 'edit') return rows
  const explicitlySeparated = new Set(itemKeyframes?.separatedVectorProperties ?? [])
  return rows.filter(
    (row) =>
      !explicitlySeparated.has(row.property) &&
      !(row.property === 'position' && positionDimensionsSeparated),
  )
}

export function updateStoredVectorKeyframe(params: {
  itemId: string
  property: VectorAnimatableProperty
  keyframeId: string
  updates: Partial<Omit<VectorKeyframe, 'id'>>
  commit: boolean
}) {
  if (params.commit) {
    timelineActions.updateVectorKeyframe(
      params.itemId,
      params.property,
      params.keyframeId,
      params.updates,
    )
    return
  }
  useKeyframesStore
    .getState()
    ._updateVectorKeyframe(params.itemId, params.property, params.keyframeId, params.updates)
}

export function selectPromotedVectorKeyframe(params: {
  identityRemap: ReturnType<typeof remapLegacyVectorPromotionIdentities>
  itemId: string
  ref: KeyframeRef
  proxy: VectorPropertyProxy
  promotedKeyframe: VectorKeyframe
  selectKeyframes: (refs: KeyframeRef[]) => void
  selectKeyframe: (ref: KeyframeRef) => void
}) {
  if (params.identityRemap.selectedKeyframes.length > 0) {
    params.selectKeyframes(params.identityRemap.selectedKeyframes)
    return
  }
  params.selectKeyframe({
    itemId: params.itemId,
    property: params.ref.property,
    keyframeId: getEditorVectorKeyframeId(params.promotedKeyframe.id, params.proxy.axis),
  })
}

export function hasPositionDimensionAuthoringConflict(
  itemKeyframes: ItemKeyframes | undefined,
  separated: boolean,
): boolean {
  const blockedProperties = separated
    ? new Set<DirectLinkableProperty>(['position'])
    : new Set<DirectLinkableProperty>(['x', 'y'])
  if (
    getDirectPropertyLinks(itemKeyframes).some((link) => blockedProperties.has(link.targetProperty))
  ) {
    return true
  }
  return (
    itemKeyframes?.expressions?.some(
      (expression) =>
        expression.type === 'expression' && blockedProperties.has(expression.targetProperty),
    ) ?? false
  )
}

export function buildSeparatedPositionProperties(
  itemKeyframes: ItemKeyframes | undefined,
  baseTransform: ResolvedTransform,
): PropertyKeyframes[] | null {
  const vectorProperty = buildVectorPromotionPlan({
    property: 'position',
    itemKeyframes,
    baseTransform,
  }).vectorProperty
  if (vectorProperty.keyframes.some((keyframe) => keyframe.temporalEase || keyframe.spatial)) {
    return null
  }
  return (['x', 'y'] as const).map((property) => ({
    property,
    keyframes: vectorProperty.keyframes.map((keyframe) => ({
      id: crypto.randomUUID(),
      frame: keyframe.frame,
      value: keyframe.value[property],
      easing: keyframe.easing,
      easingConfig: keyframe.easingConfig,
      source: keyframe.source,
    })),
  }))
}

type SelectedEditorKeyframe = { ref: KeyframeRef; keyframe: Keyframe }

export function commitScalarPropertyValue({
  itemId,
  property,
  value,
  relativeFrame,
  allowCreate,
  selectedKeyframes,
  propertyKeyframes,
  selectKeyframe,
}: {
  itemId: string
  property: AnimatableProperty
  value: number
  relativeFrame: number
  allowCreate: boolean
  selectedKeyframes: SelectedEditorKeyframe[]
  propertyKeyframes: Keyframe[] | undefined
  selectKeyframe: (ref: KeyframeRef) => void
}): void {
  const selectedPropertyKeyframes = selectedKeyframes.filter(({ ref }) => ref.property === property)
  if (selectedPropertyKeyframes.length > 1) {
    timelineActions.updateKeyframes(
      selectedPropertyKeyframes.map(({ ref }) => ({
        itemId: ref.itemId,
        property: ref.property,
        keyframeId: ref.keyframeId,
        updates: { value },
      })),
    )
    return
  }

  const existingKeyframe = propertyKeyframes?.find((keyframe) => keyframe.frame === relativeFrame)
  if (existingKeyframe) {
    timelineActions.updateKeyframe(itemId, property, existingKeyframe.id, { value })
    selectKeyframe({ itemId, property, keyframeId: existingKeyframe.id })
    return
  }

  if (!allowCreate) return
  const keyframeId = timelineActions.addKeyframe(itemId, property, relativeFrame, value)
  if (keyframeId) selectKeyframe({ itemId, property, keyframeId })
}

function findSelectedPropertyValue(selectedKeyframes: SelectedEditorKeyframe[], property: AnimatableProperty): number | undefined {
  const matches = selectedKeyframes.filter((s) => s.ref.property === property)
  return matches.length > 1 ? matches[matches.length - 1]!.keyframe.value : undefined
}

export function buildCurrentPropertyValues(params: {
  owner: KeyframeOwner
  properties: AnimatableProperty[]
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  selectedKeyframes: SelectedEditorKeyframe[]
  resolvedTransform: ResolvedTransform | null | undefined
  relativeFrame: number
  canvas: CanvasSettings
}): Partial<Record<AnimatableProperty, number>> {
  const values: Partial<Record<AnimatableProperty, number>> = {}
  for (const property of params.properties) {
    const selectedValue = findSelectedPropertyValue(params.selectedKeyframes, property)
    const resolvedTransformValue =
      params.resolvedTransform && isTransformAnimatableProperty(property)
        ? params.resolvedTransform[property]
        : undefined
    values[property] =
      selectedValue ??
      resolvedTransformValue ??
      resolveKeyframedScalarValue(
        params.keyframesByProperty[property] ?? [],
        params.relativeFrame,
        getOwnerBaseValue(params.owner, property, params.canvas),
        { itemId: params.owner.id, property, globalFrame: params.owner.from + params.relativeFrame },
      )
  }
  return values
}
