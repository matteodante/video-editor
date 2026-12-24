import { useCallback, useMemo, type RefObject } from 'react'
import type { EditorCommand } from '@editor/host-bridge'
import { buildVectorPromotionPlan } from '@/features/timeline/deps/keyframes'
import { getEditorVectorKeyframeId } from '@/features/timeline/deps/keyframes-contract'
import {
  buildEffectPropertyResetPlan,
  type EffectPropertyResetPlan,
} from '@/features/timeline/utils/effect-property-reset'
import * as timelineActions from '../stores/actions'
import {
  buildSetItemKeyframesCommands,
  submitTyped,
} from '../stores/actions/shared'
import { useItemsStore } from '../stores/items-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { getActiveSessionCompositionId } from '../stores/session-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import {
  buildCurrentPropertyValues,
  commitScalarPropertyValue,
  getEditableVectorProxy,
  type KeyframeEditorSurface,
  type VectorEditorRow,
} from './keyframe-graph-panel-model'
import type { KeyframeOwner } from './keyframe-owner'
import type {
  AnimatableProperty,
  DirectLinkableProperty,
  ItemKeyframes,
  Keyframe,
  KeyframeRef,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
import type { useSessionEvaluatedItem } from '@/features/timeline/deps/keyframes'

interface UseKeyframePropertyValuesParams {
  owner: KeyframeOwner | null
  selectedItemKeyframes: ItemKeyframes | null
  /** The engine's latest answer for the values below. */
  evaluated: ReturnType<typeof useSessionEvaluatedItem>
  selectedEditorKeyframes: Array<{ ref: KeyframeRef; keyframe: Keyframe }>
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  availableProperties: AnimatableProperty[]
  vectorControlRows: VectorEditorRow[]
  vectorResolvedTransform: ResolvedTransform | null
  vectorBaseTransform: ResolvedTransform | null
  relativeFrame: number
  canvas: CanvasSettings
  surface: KeyframeEditorSurface
  selectedKeyframes: KeyframeRef[]
  isVectorFrameBlocked: (frame?: number) => boolean
  ensureVectorKeyframeForLiveEdit: (ref: KeyframeRef) => {
    property: VectorAnimatableProperty
    axis: 'x' | 'y'
    keyframe: VectorKeyframe
  } | null
  getNextVectorAxisValue: (
    property: VectorAnimatableProperty,
    currentValue: { x: number; y: number },
    axis: 'x' | 'y',
    value: number,
  ) => { x: number; y: number }
  handleVectorValueCommit: (
    property: VectorAnimatableProperty,
    axis: 'x' | 'y',
    value: number,
    options: { allowCreate: boolean },
  ) => void
  selectKeyframe: (ref: KeyframeRef) => void
  selectKeyframes: (refs: KeyframeRef[]) => void
  _updateKeyframe: (
    itemId: string,
    property: AnimatableProperty,
    keyframeId: string,
    updates: Partial<Omit<Keyframe, 'id'>>,
  ) => void
  _addKeyframe: (
    itemId: string,
    property: AnimatableProperty,
    frame: number,
    value: number,
  ) => string
  _removeKeyframesForProperty: (itemId: string, property: AnimatableProperty) => void
  valueScrubCreatedKeyframesRef: RefObject<Map<AnimatableProperty, string>>
}

function hasKeyframesForProperties(
  itemId: string,
  properties: AnimatableProperty[],
): boolean {
  const keyframeState = useKeyframesStore.getState().keyframesByItemId[itemId]
  return properties.some(
    (property) =>
      (keyframeState?.properties.find((entry) => entry.property === property)?.keyframes.length ??
        0) > 0,
  )
}

function buildClipPropertyResetPlan(
  itemId: string,
  properties: AnimatableProperty[],
): EffectPropertyResetPlan | null {
  const effects = useItemsStore.getState().itemById[itemId]?.effects ?? []
  const resetPlan = buildEffectPropertyResetPlan(effects, properties)
  return resetPlan.resettableProperties.length === 0 ? null : resetPlan
}

export function useKeyframePropertyValues({
  owner,
  selectedItemKeyframes,
  evaluated,
  selectedEditorKeyframes,
  keyframesByProperty,
  availableProperties,
  vectorControlRows,
  vectorResolvedTransform,
  vectorBaseTransform,
  relativeFrame,
  canvas,
  surface,
  selectedKeyframes,
  isVectorFrameBlocked,
  ensureVectorKeyframeForLiveEdit,
  getNextVectorAxisValue,
  handleVectorValueCommit,
  selectKeyframe,
  selectKeyframes,
  _updateKeyframe,
  _addKeyframe,
  _removeKeyframesForProperty,
  valueScrubCreatedKeyframesRef,
}: UseKeyframePropertyValuesParams) {
  const propertyValues = useMemo(() => {
    if (!owner) return {}
    const values = buildCurrentPropertyValues({
      owner,
      properties: availableProperties,
      keyframesByProperty,
      selectedKeyframes: selectedEditorKeyframes,
      resolvedTransform: vectorResolvedTransform,
      relativeFrame,
      canvas,
    })
    if (surface === 'edit') {
      for (const row of vectorControlRows) {
        values[row.proxyProperty] = row.value.x
        values[row.secondaryProxyProperty] = row.value.y
      }
    }
    return values
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    evaluated,
    availableProperties,
    canvas,
    keyframesByProperty,
    relativeFrame,
    selectedEditorKeyframes,
    owner,
    surface,
    vectorControlRows,
    vectorResolvedTransform,
  ])
  const handleSetPropertyExpression = useCallback(
    (property: DirectLinkableProperty, source: string, enabled: boolean) => {
      if (!owner) return
      timelineActions.setPropertyExpression(owner.id, property, source, enabled)
    },
    [owner],
  )
  const handleRemovePropertyExpression = useCallback(
    (property: DirectLinkableProperty) => {
      if (!owner) return
      timelineActions.removePropertyExpression(owner.id, property)
    },
    [owner],
  )

  const handlePropertyValueCommit = useCallback(
    (property: AnimatableProperty, value: number, options?: { allowCreate?: boolean }) => {
      if (!owner) return
      const vectorProxy = vectorBaseTransform
        ? getEditableVectorProxy(property, selectedItemKeyframes)
        : null
      if (surface === 'edit' && vectorProxy) {
        handleVectorValueCommit(vectorProxy.property, vectorProxy.axis, value, {
          allowCreate: options?.allowCreate !== false,
        })
        return
      }

      commitScalarPropertyValue({
        itemId: owner.id,
        property,
        value,
        relativeFrame,
        allowCreate: options?.allowCreate !== false,
        selectedKeyframes: selectedEditorKeyframes,
        propertyKeyframes: keyframesByProperty[property],
        selectKeyframe,
      })
    },
    [
      keyframesByProperty,
      handleVectorValueCommit,
      relativeFrame,
      selectKeyframe,
      selectedEditorKeyframes,
      selectedItemKeyframes,
      owner,
      surface,
      vectorBaseTransform,
    ],
  )

  const previewVectorPropertyValue = useCallback(
    (property: AnimatableProperty, value: number): boolean => {
      const proxy = getEditableVectorProxy(property, selectedItemKeyframes)
      if (!proxy || !owner || !vectorBaseTransform) return false
      if (isVectorFrameBlocked(relativeFrame)) return true

      const editorKeyframe = keyframesByProperty[property]?.find(
        (keyframe) => keyframe.frame === relativeFrame,
      )
      if (editorKeyframe) {
        const vector = ensureVectorKeyframeForLiveEdit({
          itemId: owner.id,
          property,
          keyframeId: editorKeyframe.id,
        })
        if (!vector) return true
        useKeyframesStore
          .getState()
          ._updateVectorKeyframe(owner.id, vector.property, vector.keyframe.id, {
            value: getNextVectorAxisValue(
              vector.property,
              vector.keyframe.value,
              vector.axis,
              value,
            ),
          })
        return true
      }

      const plan = buildVectorPromotionPlan({
        property: proxy.property,
        itemKeyframes: selectedItemKeyframes ?? undefined,
        baseTransform: vectorBaseTransform,
        includeFrame: relativeFrame,
      })
      const insertedKeyframe = plan.vectorProperty.keyframes.find(
        (keyframe) => keyframe.frame === relativeFrame,
      )
      if (!insertedKeyframe) return true
      plan.vectorProperty = {
        ...plan.vectorProperty,
        keyframes: plan.vectorProperty.keyframes.map((keyframe) =>
          keyframe.id === insertedKeyframe.id
            ? {
                ...keyframe,
                value: getNextVectorAxisValue(proxy.property, keyframe.value, proxy.axis, value),
              }
            : keyframe,
        ),
      }
      useKeyframesStore
        .getState()
        ._replaceScalarPropertiesWithVectorProperty(
          owner.id,
          plan.vectorProperty,
          plan.removeScalarProperties,
        )
      selectKeyframe({
        itemId: owner.id,
        property,
        keyframeId: getEditorVectorKeyframeId(insertedKeyframe.id, proxy.axis),
      })
      return true
    },
    [
      ensureVectorKeyframeForLiveEdit,
      getNextVectorAxisValue,
      isVectorFrameBlocked,
      keyframesByProperty,
      relativeFrame,
      selectKeyframe,
      owner,
      selectedItemKeyframes,
      vectorBaseTransform,
    ],
  )

  const handlePropertyValuePreview = useCallback(
    (property: AnimatableProperty, value: number) => {
      if (!owner) return
      if (surface === 'edit' && previewVectorPropertyValue(property, value)) return

      const selectedRefs = selectedEditorKeyframes
        .filter(({ ref }) => ref.property === property)
        .map(({ ref }) => ref)
      if (selectedRefs.length > 1) {
        for (const ref of selectedRefs) {
          _updateKeyframe(ref.itemId, ref.property, ref.keyframeId, { value })
        }
        return
      }

      const existing = keyframesByProperty[property]?.find(
        (keyframe) => keyframe.frame === relativeFrame,
      )
      let keyframeId = existing?.id ?? valueScrubCreatedKeyframesRef.current.get(property)
      if (!keyframeId) {
        keyframeId = _addKeyframe(owner.id, property, relativeFrame, value)
        valueScrubCreatedKeyframesRef.current.set(property, keyframeId)
        selectKeyframe({ itemId: owner.id, property, keyframeId })
      } else {
        _updateKeyframe(owner.id, property, keyframeId, { value })
      }
    },
    [
      _addKeyframe,
      _updateKeyframe,
      keyframesByProperty,
      previewVectorPropertyValue,
      relativeFrame,
      selectKeyframe,
      selectedEditorKeyframes,
      owner,
      surface,
      valueScrubCreatedKeyframesRef,
    ],
  )

  const handleResetPropertiesToDefault = useCallback(
    (properties: AnimatableProperty[]) => {
      if (!owner || properties.length === 0) return
      const resetPlan = buildClipPropertyResetPlan(owner.id, properties)
      if (!resetPlan) return
      const propertySet = new Set(resetPlan.resettableProperties)

      const hasKeyframes = hasKeyframesForProperties(owner.id, properties)
      const hasValueChanges = resetPlan.effectUpdates.length > 0
      if (!hasKeyframes && !hasValueChanges) return

      for (const property of resetPlan.resettableProperties) {
        _removeKeyframesForProperty(owner.id, property)
      }
      for (const update of resetPlan.effectUpdates) {
        useItemsStore.getState()._updateEffect(owner.id, update.effectId, {
          effect: update.effect,
        })
      }

      const compId = getActiveSessionCompositionId()
      const commands: EditorCommand[] = []
      if (hasValueChanges) {
        const updatedItem = useItemsStore.getState().itemById[owner.id]
        if (updatedItem) {
          commands.push({
            op: 'setItemEffects',
            composition_id: compId,
            item_id: owner.id,
            effects_json: JSON.stringify(updatedItem.effects ?? []),
          })
        }
      }
      if (hasKeyframes) {
        commands.push(...buildSetItemKeyframesCommands([owner.id], compId))
      }

      submitTyped('RESET_EFFECT_PROPERTIES', commands, {
        payload: { count: resetPlan.resettableProperties.length },
        optimisticApply: () => {
          selectKeyframes(selectedKeyframes.filter((ref) => !propertySet.has(ref.property)))
          useTimelineSettingsStore.getState().markDirty()
        },
      })
    },
    [_removeKeyframesForProperty, selectKeyframes, owner, selectedKeyframes],
  )

  return {
    propertyValues,
    handleSetPropertyExpression,
    handleRemovePropertyExpression,
    handlePropertyValueCommit,
    handlePropertyValuePreview,
    handleResetPropertiesToDefault,
  }
}
