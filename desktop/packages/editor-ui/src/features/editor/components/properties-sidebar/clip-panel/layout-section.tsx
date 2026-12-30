import { useCallback, useMemo, useRef, memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Move, RotateCcw, Link2, Link2Off, FlipHorizontal2, FlipVertical2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/shared/ui/cn'
import type { TimelineItem, VideoItem, CompositionItem } from '@/types/timeline'
import type { TransformProperties, CanvasSettings } from '@/types/transform'
import type { ItemKeyframes } from '@/types/keyframe'
import { useGizmoStore, useThrottledFrame } from '@/features/editor/deps/preview'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import {
  storeTypedTransforms,
  updateItemsTransformMap,
  useItemsStore,
  useKeyframesStore,
  type TypedTransform,
} from '@/features/editor/deps/timeline-store'
import { KeyedField } from '@/features/editor/deps/timeline-ui'
import { resolveTransform, getSourceDimensions } from '@/features/editor/deps/composition-runtime'
import type { EvaluatedItemAtFrame } from '@editor/host-bridge'
import {
  resolveAnimatedTransform,
  KeyframeToggle,
  useSessionEvaluatedItems,
} from '@/features/editor/deps/keyframes'
import { PropertySection, PropertyRow, NumberInput, SliderInput } from '../components'
import { isNullLayer } from '@/shared/timeline/null-layer'
import { MediaFitRow } from './media-fit-row'
import { useKeyframesByItemId } from './use-keyframes-by-item-id'
import { demixValue } from '../utils'

interface LayoutSectionProps {
  items: TimelineItem[]
  mediaTransformItems?: Array<VideoItem | CompositionItem>
  canvas: CanvasSettings
  onTransformChange: (ids: string[], updates: Partial<TransformProperties>) => void
  aspectLocked: boolean
  onAspectLockToggle: () => void
}

type MixedValue = number | 'mixed'
type PositionAxis = 'x' | 'y'

type TransformValues = {
  x: number
  y: number
  width: number
  height: number
  anchorX: number
  anchorY: number
  rotation: number
}

const RESET_TOLERANCE = 0.5

const MemoizedKeyframeToggle = memo(KeyframeToggle)

function useStableItemIds(items: readonly TimelineItem[]): string[] {
  const nextItemIds = useMemo(() => items.map((item) => item.id), [items])
  const itemIdsRef = useRef(nextItemIds)
  if (
    itemIdsRef.current.length !== nextItemIds.length ||
    itemIdsRef.current.some((itemId, index) => itemId !== nextItemIds[index])
  ) {
    itemIdsRef.current = nextItemIds
  }
  return itemIdsRef.current
}

interface PositionAxisControlProps {
  axis: PositionAxis
  itemIds: string[]
  canvas: CanvasSettings
  onChange: (value: number) => void
  onLiveChange: (value: number) => void
}

export function resolveMixedPositionValue({
  axis,
  itemIds,
  canvas,
  currentFrame,
  itemsById,
  keyframesByItemId,
  sessionEvaluatedById,
}: {
  axis: PositionAxis
  itemIds: readonly string[]
  canvas: CanvasSettings
  currentFrame: number
  itemsById: Readonly<Record<string, TimelineItem | undefined>>
  keyframesByItemId: Readonly<Record<string, ItemKeyframes | undefined>>
  sessionEvaluatedById?: ReadonlyMap<string, EvaluatedItemAtFrame>
}): MixedValue {
  const values = itemIds.flatMap((itemId) => {
    const item = itemsById[itemId]
    if (!item) return []
    const evaluatedLocal = sessionEvaluatedById?.get(item.id)?.local
    if (evaluatedLocal) {
      return [evaluatedLocal[axis]]
    }
    const baseResolved = resolveTransform(item, canvas, getSourceDimensions(item))
    const resolved = resolveAnimatedTransform(
      baseResolved,
      keyframesByItemId[item.id],
      currentFrame - item.from,
      {
        globalFrame: currentFrame,
        canvas,
        getItem: (candidateId) => itemsById[candidateId],
        getKeyframes: (candidateId) => keyframesByItemId[candidateId],
      },
    )
    return [resolved[axis]]
  })
  if (values.length === 0) return 0

  const firstValue = values[0]!
  return values.every((value) => Math.abs(value - firstValue) < 0.1) ? firstValue : 'mixed'
}

const PositionAxisControl = memo(function PositionAxisControl({
  axis,
  itemIds,
  canvas,
  onChange,
  onLiveChange,
}: PositionAxisControlProps) {
  const currentFrame = useThrottledFrame()
  const sessionEvaluatedById = useSessionEvaluatedItems(itemIds, currentFrame)
  const canonicalValueFromItems = useItemsStore(
    useCallback(
      (state) =>
        resolveMixedPositionValue({
          axis,
          itemIds,
          canvas,
          currentFrame,
          itemsById: state.itemById,
          keyframesByItemId: useKeyframesStore.getState().keyframesByItemId,
          sessionEvaluatedById,
        }),
      [axis, canvas, currentFrame, itemIds, sessionEvaluatedById],
    ),
  )
  const canonicalValueFromKeyframes = useKeyframesStore(
    useCallback(
      (state) =>
        resolveMixedPositionValue({
          axis,
          itemIds,
          canvas,
          currentFrame,
          itemsById: useItemsStore.getState().itemById,
          keyframesByItemId: state.keyframesByItemId,
          sessionEvaluatedById,
        }),
      [axis, canvas, currentFrame, itemIds, sessionEvaluatedById],
    ),
  )
  const selectedItemIdSet = useMemo(() => new Set(itemIds), [itemIds])
  const liveValue = useGizmoStore(
    useCallback(
      (state) => {
        if (
          !state.activeGizmo ||
          !state.previewTransform ||
          !selectedItemIdSet.has(state.activeGizmo.itemId)
        ) {
          return null
        }
        return state.previewTransform[axis]
      },
      [axis, selectedItemIdSet],
    ),
  )
  const canonicalValue =
    canonicalValueFromItems === canonicalValueFromKeyframes
      ? canonicalValueFromItems
      : resolveMixedPositionValue({
          axis,
          itemIds,
          canvas,
          currentFrame,
          itemsById: useItemsStore.getState().itemById,
          keyframesByItemId: useKeyframesStore.getState().keyframesByItemId,
          sessionEvaluatedById,
        })
  const currentValueRef = useRef(0)
  currentValueRef.current = demixValue(canonicalValue, 0)
  const getCurrentValue = useCallback(() => currentValueRef.current, [])
  const displayedValue = liveValue ?? canonicalValue

  return (
    <KeyedField
      itemIds={itemIds}
      property={axis}
      outerClassName="grow basis-32"
      className="flex items-center gap-0.5"
    >
      <NumberInput
        data-testid={`layout-position-${axis}`}
        value={displayedValue}
        onChange={onChange}
        onLiveChange={onLiveChange}
        label={axis.toUpperCase()}
        unit="px"
        step={1}
        className="flex-1 min-w-0"
      />
      <MemoizedKeyframeToggle
        itemIds={itemIds}
        property={axis}
        currentValue={0}
        getCurrentValue={getCurrentValue}
      />
    </KeyedField>
  )
})

export const LayoutSection = memo(function LayoutSection({
  items,
  mediaTransformItems = [],
  canvas,
  onTransformChange,
  aspectLocked,
  onAspectLockToggle,
}: LayoutSectionProps) {
  const { t } = useTranslation()
  const itemIds = useStableItemIds(items)
  const mediaTransformItemIds = useMemo(
    () => mediaTransformItems.map((item) => item.id),
    [mediaTransformItems],
  )
  const itemsById = useMemo(() => new Map(items.map((item) => [item.id, item])), [items])

  const currentFrame = useThrottledFrame()

  const keyframesByItemId = useKeyframesByItemId(itemIds)
  const sessionEvaluatedById = useSessionEvaluatedItems(itemIds, currentFrame)

  const setTransformPreview = useGizmoStore((s) => s.setTransformPreview)
  const clearPreview = useGizmoStore((s) => s.clearPreview)
  const clearInteraction = useGizmoStore((s) => s.clearInteraction)

  const clearTransformUiState = useCallback(() => {
    clearPreview()
    clearInteraction()
  }, [clearInteraction, clearPreview])

  const resolvedTransformsByItem = useMemo(() => {
    const resolved = new Map<string, TransformValues>()
    for (const item of items) {
      const evaluatedLocal = sessionEvaluatedById.get(item.id)?.local
      if (evaluatedLocal) {
        resolved.set(item.id, {
          x: evaluatedLocal.x,
          y: evaluatedLocal.y,
          width: evaluatedLocal.width,
          height: evaluatedLocal.height,
          anchorX: evaluatedLocal.anchorX,
          anchorY: evaluatedLocal.anchorY,
          rotation: evaluatedLocal.rotation,
        })
        continue
      }
      const sourceDimensions = getSourceDimensions(item)
      const baseResolved = resolveTransform(item, canvas, sourceDimensions)
      const itemKeyframes = keyframesByItemId.get(item.id) ?? undefined
      const transform = itemKeyframes
        ? resolveAnimatedTransform(baseResolved, itemKeyframes, currentFrame - item.from, {
            globalFrame: currentFrame,
            canvas,
            getItem: (candidateId) => itemsById.get(candidateId),
            getKeyframes: (candidateId) => keyframesByItemId.get(candidateId) ?? undefined,
          })
        : baseResolved

      resolved.set(item.id, {
        x: transform.x,
        y: transform.y,
        width: transform.width,
        height: transform.height,
        anchorX: transform.anchorX ?? transform.width / 2,
        anchorY: transform.anchorY ?? transform.height / 2,
        rotation: transform.rotation,
      })
    }
    return resolved
  }, [items, itemsById, canvas, keyframesByItemId, currentFrame, sessionEvaluatedById])

  const { width, height, rotation } = useMemo(() => {
    if (items.length === 0) {
      return { width: 0, height: 0, rotation: 0 }
    }

    const resolvedValues = items
      .map((item) => resolvedTransformsByItem.get(item.id))
      .filter((value): value is TransformValues => value !== undefined)

    if (resolvedValues.length === 0) {
      return { width: 0, height: 0, rotation: 0 }
    }

    const getValue = (getter: (resolved: TransformValues) => number): MixedValue => {
      const values = resolvedValues.map(getter)
      const firstValue = values[0]!
      return values.every((v) => Math.abs(v - firstValue) < 0.1) ? firstValue : 'mixed'
    }

    return {
      width: getValue((r) => r.width),
      height: getValue((r) => r.height),
      rotation: getValue((r) => r.rotation),
    }
  }, [items, resolvedTransformsByItem])

  const flipHorizontal = useMemo(() => {
    if (mediaTransformItems.length === 0) return false as boolean | 'mixed'
    const firstValue = mediaTransformItems[0]?.transform?.flipHorizontal ?? false
    return mediaTransformItems.every(
      (item) => (item.transform?.flipHorizontal ?? false) === firstValue,
    )
      ? firstValue
      : 'mixed'
  }, [mediaTransformItems])

  const flipVertical = useMemo(() => {
    if (mediaTransformItems.length === 0) return false as boolean | 'mixed'
    const firstValue = mediaTransformItems[0]?.transform?.flipVertical ?? false
    return mediaTransformItems.every(
      (item) => (item.transform?.flipVertical ?? false) === firstValue,
    )
      ? firstValue
      : 'mixed'
  }, [mediaTransformItems])

  const { mediaAnchorX, mediaAnchorY } = useMemo(() => {
    if (mediaTransformItems.length === 0) {
      return { mediaAnchorX: 0 as MixedValue, mediaAnchorY: 0 as MixedValue }
    }

    const resolvedValues = mediaTransformItems
      .map((item) => resolvedTransformsByItem.get(item.id))
      .filter((value): value is TransformValues => value !== undefined)

    if (resolvedValues.length === 0) {
      return { mediaAnchorX: 0 as MixedValue, mediaAnchorY: 0 as MixedValue }
    }

    const getValue = (getter: (resolved: TransformValues) => number): MixedValue => {
      const values = resolvedValues.map(getter)
      const firstValue = values[0]!
      return values.every((v) => Math.abs(v - firstValue) < 0.1) ? firstValue : 'mixed'
    }

    return {
      mediaAnchorX: getValue((r) => r.anchorX),
      mediaAnchorY: getValue((r) => r.anchorY),
    }
  }, [mediaTransformItems, resolvedTransformsByItem])

  const currentAspectRatio = useMemo(() => {
    if (width === 'mixed' || height === 'mixed') return 1
    return height > 0 ? width / height : 1
  }, [width, height])

  const storeTransforms = useCallback(
    (
      valuesById: ReadonlyMap<string, Partial<TransformValues>>,
      storeRest: (rest: Map<string, Partial<TransformProperties>>) => void = updateItemsTransformMap,
    ) => {
      const typed = new Map<string, TypedTransform>()
      for (const [id, values] of valuesById) {
        const item = itemsById.get(id)
        if (!item) continue
        typed.set(id, {
          values,
          shown: resolvedTransformsByItem.get(id) ?? {},
          base: resolveTransform(item, canvas, getSourceDimensions(item)),
        })
      }
      storeTypedTransforms(typed, storeRest)
    },
    [canvas, itemsById, resolvedTransformsByItem],
  )

  const changeTransform = useCallback(
    (ids: readonly string[], values: Partial<TransformValues>) => {
      storeTransforms(new Map(ids.map((id) => [id, values])))
      queueMicrotask(() => clearPreview())
    },
    [clearPreview, storeTransforms],
  )

  const resetTransform = useCallback(
    (
      targets: readonly TimelineItem[],
      getDefaults: (item: TimelineItem, shown: TransformValues) => Partial<TransformValues>,
      storeRest?: (rest: Map<string, Partial<TransformProperties>>) => void,
    ) => {
      const changed = new Map<string, Partial<TransformValues>>()
      for (const item of targets) {
        const shown = resolvedTransformsByItem.get(item.id)
        if (!shown) continue
        const values = Object.fromEntries(
          Object.entries(getDefaults(item, shown)).filter(
            ([key, value]) => Math.abs(shown[key as keyof TransformValues] - value) > RESET_TOLERANCE,
          ),
        )
        if (Object.keys(values).length > 0) changed.set(item.id, values)
      }
      storeTransforms(changed, storeRest)
      queueMicrotask(clearTransformUiState)
    },
    [clearTransformUiState, resolvedTransformsByItem, storeTransforms],
  )

  const handleXLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { x: number }> = {}
      items.forEach((item) => {
        previews[item.id] = { x: value }
      })
      setTransformPreview(previews)
    },
    [items, setTransformPreview],
  )

  const handleXChange = useCallback(
    (value: number) => changeTransform(itemIds, { x: value }),
    [changeTransform, itemIds],
  )

  const handleYLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { y: number }> = {}
      items.forEach((item) => {
        previews[item.id] = { y: value }
      })
      setTransformPreview(previews)
    },
    [items, setTransformPreview],
  )

  const handleYChange = useCallback(
    (value: number) => changeTransform(itemIds, { y: value }),
    [changeTransform, itemIds],
  )

  const handleWidthLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { width: number; height?: number }> = {}
      items.forEach((item) => {
        if (aspectLocked && height !== 'mixed') {
          const newHeight = Math.round(value / currentAspectRatio)
          previews[item.id] = { width: value, height: newHeight }
        } else {
          previews[item.id] = { width: value }
        }
      })
      setTransformPreview(previews)
    },
    [items, setTransformPreview, aspectLocked, height, currentAspectRatio],
  )

  const handleWidthChange = useCallback(
    (value: number) =>
      changeTransform(itemIds, {
        width: value,
        ...(aspectLocked && height !== 'mixed' && { height: Math.round(value / currentAspectRatio) }),
      }),
    [aspectLocked, changeTransform, currentAspectRatio, height, itemIds],
  )

  const handleHeightLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { width?: number; height: number }> = {}
      items.forEach((item) => {
        if (aspectLocked && width !== 'mixed') {
          const newWidth = Math.round(value * currentAspectRatio)
          previews[item.id] = { width: newWidth, height: value }
        } else {
          previews[item.id] = { height: value }
        }
      })
      setTransformPreview(previews)
    },
    [items, setTransformPreview, aspectLocked, width, currentAspectRatio],
  )

  const handleHeightChange = useCallback(
    (value: number) =>
      changeTransform(itemIds, {
        height: value,
        ...(aspectLocked && width !== 'mixed' && { width: Math.round(value * currentAspectRatio) }),
      }),
    [aspectLocked, changeTransform, currentAspectRatio, itemIds, width],
  )

  const handleRotationLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { rotation: number }> = {}
      items.forEach((item) => {
        previews[item.id] = { rotation: value }
      })
      setTransformPreview(previews)
    },
    [items, setTransformPreview],
  )

  const handleRotationChange = useCallback(
    (value: number) => changeTransform(itemIds, { rotation: value }),
    [changeTransform, itemIds],
  )

  const handleAnchorXLiveChange = useCallback(
    (value: number) => {
      if (mediaTransformItems.length === 0) return
      const previews: Record<string, { anchorX: number }> = {}
      mediaTransformItems.forEach((item) => {
        previews[item.id] = { anchorX: value }
      })
      setTransformPreview(previews)
    },
    [mediaTransformItems, setTransformPreview],
  )

  const handleAnchorXChange = useCallback(
    (value: number) => changeTransform(mediaTransformItemIds, { anchorX: value }),
    [changeTransform, mediaTransformItemIds],
  )

  const handleAnchorYLiveChange = useCallback(
    (value: number) => {
      if (mediaTransformItems.length === 0) return
      const previews: Record<string, { anchorY: number }> = {}
      mediaTransformItems.forEach((item) => {
        previews[item.id] = { anchorY: value }
      })
      setTransformPreview(previews)
    },
    [mediaTransformItems, setTransformPreview],
  )

  const handleAnchorYChange = useCallback(
    (value: number) => changeTransform(mediaTransformItemIds, { anchorY: value }),
    [changeTransform, mediaTransformItemIds],
  )

  const mediaById = useMediaLibraryStore((s) => s.mediaById)

  const handleResetScale = useCallback(
    () =>
      resetTransform(items, (item) => {
        const source = getSourceDimensions(item)
        if (item.type === 'shape' || item.type === 'text') {
          const base = resolveTransform(item, canvas, source)
          const size = Math.min(base.width, base.height)
          return { width: size, height: size }
        }
        const media = item.mediaId ? mediaById[item.mediaId] : undefined
        const { width: w, height: h } = source ?? media ?? {}
        return w && h ? { width: w, height: h } : {}
      }),
    [canvas, items, mediaById, resetTransform],
  )

  const handleResetPosition = useCallback(
    () => resetTransform(items, () => ({ x: 0, y: 0 })),
    [items, resetTransform],
  )

  const handleResetRotation = useCallback(
    () => resetTransform(items, () => ({ rotation: 0 })),
    [items, resetTransform],
  )

  const handleFlipHorizontalChange = useCallback(
    (checked: boolean) => {
      if (mediaTransformItemIds.length === 0) return
      onTransformChange(mediaTransformItemIds, { flipHorizontal: checked })
    },
    [mediaTransformItemIds, onTransformChange],
  )

  const handleFlipVerticalChange = useCallback(
    (checked: boolean) => {
      if (mediaTransformItemIds.length === 0) return
      onTransformChange(mediaTransformItemIds, { flipVertical: checked })
    },
    [mediaTransformItemIds, onTransformChange],
  )

  const handleResetAnchor = useCallback(
    () =>
      resetTransform(
        mediaTransformItems,
        (_, shown) => ({ anchorX: shown.width / 2, anchorY: shown.height / 2 }),
        // Without a value of its own the anchor stays in the middle when the size changes.
        (rest) =>
          updateItemsTransformMap(
            new Map(
              Array.from(rest, ([id, values]) => [
                id,
                Object.fromEntries(Object.keys(values).map((key) => [key, undefined])),
              ]),
            ),
          ),
      ),
    [mediaTransformItems, resetTransform],
  )

  // With the proportions locked, one size changes the other too.
  const sizeProperties = (own: 'width' | 'height') =>
    aspectLocked ? (['width', 'height'] as const) : own
  const allNullLayers = items.length > 0 && items.every((item) => isNullLayer(item))

  return (
    <PropertySection title={t('editor.layoutSection.transform')} icon={Move} defaultOpen={true}>
      {/* Position */}
      <PropertyRow label={t('editor.layoutSection.position')}>
        <div className="flex items-start gap-1 w-full">
          <div className="flex flex-1 min-w-0 flex-wrap gap-1">
            <PositionAxisControl
              axis="x"
              itemIds={itemIds}
              canvas={canvas}
              onChange={handleXChange}
              onLiveChange={handleXLiveChange}
            />
            <PositionAxisControl
              axis="y"
              itemIds={itemIds}
              canvas={canvas}
              onChange={handleYChange}
              onLiveChange={handleYLiveChange}
            />
          </div>
          <KeyedField itemIds={itemIds} property={['x', 'y']} outerClassName="shrink-0">
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetPosition}
              title={t('editor.layoutSection.resetPosition')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </div>
      </PropertyRow>

      {/* Dimensions */}
      {!allNullLayers && (
        <PropertyRow label={t('editor.layoutSection.size')}>
          <div className="flex flex-wrap gap-1 w-full">
            <div className="flex min-w-0 grow basis-40 items-center gap-1">
              <KeyedField itemIds={itemIds} property={sizeProperties('width')}>
                <NumberInput
                  value={width}
                  onChange={handleWidthChange}
                  onLiveChange={handleWidthLiveChange}
                  label="W"
                  unit="px"
                  min={1}
                  max={7680}
                  step={1}
                  className="flex-1 min-w-0"
                />
                <KeyframeToggle
                  itemIds={itemIds}
                  property="width"
                  currentValue={demixValue(width, 100)}
                />
              </KeyedField>
              <Button
                variant="ghost"
                size="icon"
                className={`h-7 w-7 flex-shrink-0 ${aspectLocked ? 'text-primary' : ''}`}
                onClick={onAspectLockToggle}
                title={
                  aspectLocked
                    ? t('editor.layoutSection.unlockAspect')
                    : t('editor.layoutSection.lockAspect')
                }
              >
                {aspectLocked ? (
                  <Link2 className="w-3.5 h-3.5" />
                ) : (
                  <Link2Off className="w-3.5 h-3.5" />
                )}
              </Button>
            </div>
            <div className="flex min-w-0 grow basis-40 items-center gap-1">
              <KeyedField itemIds={itemIds} property={sizeProperties('height')}>
                <NumberInput
                  value={height}
                  onChange={handleHeightChange}
                  onLiveChange={handleHeightLiveChange}
                  label="H"
                  unit="px"
                  min={1}
                  max={7680}
                  step={1}
                  className="flex-1 min-w-0"
                />
                <KeyframeToggle
                  itemIds={itemIds}
                  property="height"
                  currentValue={demixValue(height, 100)}
                />
              </KeyedField>
              <KeyedField itemIds={itemIds} property={['width', 'height']} outerClassName="shrink-0">
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-7 w-7 flex-shrink-0"
                  onClick={handleResetScale}
                  title={t('editor.layoutSection.resetSize')}
                >
                  <RotateCcw className="w-3.5 h-3.5" />
                </Button>
              </KeyedField>
            </div>
          </div>
        </PropertyRow>
      )}

      {!allNullLayers && <MediaFitRow items={items} />}

      {/* Rotation */}
      <PropertyRow label={t('editor.layoutSection.rotation')}>
        <KeyedField itemIds={itemIds} property="rotation">
          <SliderInput
            data-testid="layout-rotation"
            aria-label={t('editor.layoutSection.rotation')}
            value={rotation}
            onChange={handleRotationChange}
            onLiveChange={handleRotationLiveChange}
            min={-180}
            max={180}
            inputMin={-3600}
            inputMax={3600}
            unit="°"
            className="flex-1 min-w-0"
          />
          <KeyframeToggle itemIds={itemIds} property="rotation" currentValue={demixValue(rotation, 0)} />
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7 flex-shrink-0"
            onClick={handleResetRotation}
            title={t('editor.layoutSection.resetRotation')}
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </Button>
        </KeyedField>
      </PropertyRow>

      {mediaTransformItems.length > 0 && (
        <PropertyRow label={t('editor.layoutSection.anchor')}>
          <div className="flex items-start gap-1 w-full">
            <div className="flex flex-1 min-w-0 flex-wrap gap-1">
              <KeyedField
                itemIds={mediaTransformItemIds}
                property="anchorX"
                outerClassName="grow basis-32"
                className="flex items-center gap-0.5"
              >
                <NumberInput
                  value={mediaAnchorX}
                  onChange={handleAnchorXChange}
                  onLiveChange={handleAnchorXLiveChange}
                  label="X"
                  unit="px"
                  step={1}
                  className="flex-1 min-w-0"
                />
                <KeyframeToggle
                  itemIds={mediaTransformItemIds}
                  property="anchorX"
                  currentValue={demixValue(mediaAnchorX, 0)}
                />
              </KeyedField>
              <KeyedField
                itemIds={mediaTransformItemIds}
                property="anchorY"
                outerClassName="grow basis-32"
                className="flex items-center gap-0.5"
              >
                <NumberInput
                  value={mediaAnchorY}
                  onChange={handleAnchorYChange}
                  onLiveChange={handleAnchorYLiveChange}
                  label="Y"
                  unit="px"
                  step={1}
                  className="flex-1 min-w-0"
                />
                <KeyframeToggle
                  itemIds={mediaTransformItemIds}
                  property="anchorY"
                  currentValue={demixValue(mediaAnchorY, 0)}
                />
              </KeyedField>
            </div>
            <KeyedField
              itemIds={mediaTransformItemIds}
              property={['anchorX', 'anchorY']}
              outerClassName="shrink-0"
            >
              <Button
                variant="ghost"
                size="icon"
                className="h-7 w-7 flex-shrink-0"
                onClick={handleResetAnchor}
                title={t('editor.layoutSection.resetAnchor')}
              >
                <RotateCcw className="w-3.5 h-3.5" />
              </Button>
            </KeyedField>
          </div>
        </PropertyRow>
      )}

      {mediaTransformItems.length > 0 && (
        <PropertyRow label={t('editor.layoutSection.flip')}>
          <div className="flex items-center gap-1.5 w-full">
            <Button
              type="button"
              variant={demixValue(flipHorizontal, false) ? 'secondary' : 'outline'}
              size="sm"
              className={cn(
                'h-7 flex-1 gap-1 px-2 text-xs',
                demixValue(flipHorizontal, false) &&
                  'border-primary/50 bg-primary/15 text-primary hover:bg-primary/20',
              )}
              onClick={() => handleFlipHorizontalChange(!demixValue(flipHorizontal, false))}
              aria-pressed={flipHorizontal === 'mixed' ? 'mixed' : demixValue(flipHorizontal, false)}
              aria-label={t('editor.layoutSection.flipHorizontalAria')}
              data-testid="flip-horizontal-button"
              data-tooltip={
                flipHorizontal === 'mixed'
                  ? t('editor.layoutSection.horizontalMixed')
                  : t('editor.layoutSection.horizontal')
              }
              data-tooltip-side="top"
            >
              <FlipHorizontal2 className="h-3.5 w-3.5 shrink-0" />
              {flipHorizontal === 'mixed' && (
                <span className="h-1.5 w-1.5 rounded-full bg-amber-400" aria-hidden="true" />
              )}
            </Button>
            <Button
              type="button"
              variant={demixValue(flipVertical, false) ? 'secondary' : 'outline'}
              size="sm"
              className={cn(
                'h-7 flex-1 gap-1 px-2 text-xs',
                demixValue(flipVertical, false) &&
                  'border-primary/50 bg-primary/15 text-primary hover:bg-primary/20',
              )}
              onClick={() => handleFlipVerticalChange(!demixValue(flipVertical, false))}
              aria-pressed={flipVertical === 'mixed' ? 'mixed' : demixValue(flipVertical, false)}
              aria-label={t('editor.layoutSection.flipVerticalAria')}
              data-testid="flip-vertical-button"
              data-tooltip={
                flipVertical === 'mixed'
                  ? t('editor.layoutSection.verticalMixed')
                  : t('editor.layoutSection.vertical')
              }
              data-tooltip-side="top"
            >
              <FlipVertical2 className="h-3.5 w-3.5 shrink-0" />
              {flipVertical === 'mixed' && (
                <span className="h-1.5 w-1.5 rounded-full bg-amber-400" aria-hidden="true" />
              )}
            </Button>
          </div>
        </PropertyRow>
      )}
    </PropertySection>
  )
})
