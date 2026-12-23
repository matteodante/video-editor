import { useCallback, useMemo, memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Droplet, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import type { TimelineItem } from '@/types/timeline'
import type { BlendMode } from '@/types/blend-modes'
import { BLEND_MODE_GROUPS, BLEND_MODE_LABELS } from '@/types/blend-modes'
import type { TransformProperties, CanvasSettings } from '@/types/transform'
import { useGizmoStore, useThrottledFrame } from '@/features/editor/deps/preview'
import {
  applyAutoKeyframeOperations,
  updateItems,
} from '@/features/editor/deps/timeline-store'
import { resolveTransform, getSourceDimensions } from '@/features/editor/deps/composition-runtime'
import {
  getAutoKeyframeOperation,
  type AutoKeyframeOperation,
  resolveAnimatedTransform,
  KeyframeToggle,
} from '@/features/editor/deps/keyframes'
import { PropertySection, PropertyRow, NumberInput, SliderInput } from '../components'
import { applyAutoKeyframedTransformChange } from './auto-keyframe-transform'
import { useKeyframesByItemId } from './use-keyframes-by-item-id'
import { demixValue } from '../utils'

interface FillSectionProps {
  items: TimelineItem[]
  canvas: CanvasSettings
  onTransformChange: (ids: string[], updates: Partial<TransformProperties>) => void
}

type MixedValue = number | 'mixed'

export const FillSection = memo(function FillSection({
  items,
  canvas,
  onTransformChange,
}: FillSectionProps) {
  const { t } = useTranslation()
  const itemIds = useMemo(() => items.map((item) => item.id), [items])
  // Text has no box to round: its background has its own radius.
  const roundableItems = useMemo<TimelineItem[]>(
    () => items.filter((item) => item.type !== 'text' && item.type !== 'subtitle'),
    [items],
  )
  const roundableIds = useMemo(() => roundableItems.map((item) => item.id), [roundableItems])
  const itemsById = useMemo(() => new Map(items.map((item) => [item.id, item])), [items])

  const currentFrame = useThrottledFrame()

  const keyframesByItemId = useKeyframesByItemId(itemIds)

  const setTransformPreview = useGizmoStore((s) => s.setTransformPreview)
  const clearPreview = useGizmoStore((s) => s.clearPreview)

  const { opacityRaw, cornerRadius } = useMemo(() => {
    if (items.length === 0) {
      return { opacityRaw: 1 as MixedValue, cornerRadius: 0 as MixedValue }
    }

    const resolvedValues = items.map((item) => {
      const sourceDimensions = getSourceDimensions(item)
      const baseResolved = resolveTransform(item, canvas, sourceDimensions)

      const itemKeyframes = keyframesByItemId.get(item.id) ?? undefined
      if (itemKeyframes) {
        const relativeFrame = currentFrame - item.from
        return resolveAnimatedTransform(baseResolved, itemKeyframes, relativeFrame)
      }

      return baseResolved
    })

    const getVal = (
      getter: (r: ReturnType<typeof resolveTransform>) => number,
      from = resolvedValues,
    ): MixedValue => {
      if (from.length === 0) return 0
      const values = from.map(getter)
      const firstValue = values[0]!
      return values.every((v) => Math.abs(v - firstValue) < 0.01) ? firstValue : 'mixed'
    }

    return {
      opacityRaw: getVal((r) => r.opacity),
      cornerRadius: getVal(
        (r) => r.cornerRadius,
        resolvedValues.filter((_, index) => roundableItems.includes(items[index]!)),
      ),
    }
  }, [items, roundableItems, canvas, keyframesByItemId, currentFrame])

  const opacity = opacityRaw === 'mixed' ? 'mixed' : Math.round(opacityRaw * 100)

  const autoKeyframeOpacity = useCallback(
    (itemId: string, value: number): AutoKeyframeOperation | null => {
      const item = itemsById.get(itemId)
      if (!item) return null

      const itemKeyframes = keyframesByItemId.get(itemId) ?? undefined
      return getAutoKeyframeOperation(item, itemKeyframes, 'opacity', value, currentFrame)
    },
    [currentFrame, itemsById, keyframesByItemId],
  )

  const autoKeyframeCornerRadius = useCallback(
    (itemId: string, value: number): AutoKeyframeOperation | null => {
      const item = itemsById.get(itemId)
      if (!item) return null

      const itemKeyframes = keyframesByItemId.get(itemId) ?? undefined
      return getAutoKeyframeOperation(item, itemKeyframes, 'cornerRadius', value, currentFrame)
    },
    [currentFrame, itemsById, keyframesByItemId],
  )

  const handleOpacityLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { opacity: number }> = {}
      items.forEach((item) => {
        previews[item.id] = { opacity: value / 100 }
      })
      setTransformPreview(previews)
    },
    [items, setTransformPreview],
  )

  const handleOpacityChange = useCallback(
    (value: number) => {
      const opacityValue = value / 100

      applyAutoKeyframedTransformChange({
        itemIds,
        updates: { opacity: opacityValue },
        getOperation: (itemId) => autoKeyframeOpacity(itemId, opacityValue),
        applyAutoKeyframeOperations,
        onTransformChange,
      })
      queueMicrotask(() => clearPreview())
    },
    [itemIds, onTransformChange, clearPreview, autoKeyframeOpacity],
  )

  const handleCornerRadiusLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { cornerRadius: number }> = {}
      roundableItems.forEach((item) => {
        previews[item.id] = { cornerRadius: value }
      })
      setTransformPreview(previews)
    },
    [roundableItems, setTransformPreview],
  )

  const handleCornerRadiusChange = useCallback(
    (value: number) => {
      applyAutoKeyframedTransformChange({
        itemIds: roundableIds,
        updates: { cornerRadius: value },
        getOperation: (itemId) => autoKeyframeCornerRadius(itemId, value),
        applyAutoKeyframeOperations,
        onTransformChange,
      })
      queueMicrotask(() => clearPreview())
    },
    [
      roundableIds,
      onTransformChange,
      clearPreview,
      autoKeyframeCornerRadius,
    ],
  )

  const blendMode = useMemo(() => {
    if (items.length === 0) return 'normal' as BlendMode
    const first = items[0]!.blendMode ?? 'normal'
    const allSame = items.every((item) => (item.blendMode ?? 'normal') === first)
    return allSame ? first : ('mixed' as string)
  }, [items])
  const hasShapeMask = useMemo(
    () => items.some((item) => item.type === 'shape' && item.isMask),
    [items],
  )

  const handleBlendModeChange = useCallback(
    (value: string) => {
      updateItems(
        items
          .filter((item) => !(item.type === 'shape' && item.isMask))
          .map(({ id }) => ({ id, updates: { blendMode: value as BlendMode } })),
      )
    },
    [items],
  )

  const handleResetOpacity = useCallback(() => {
    const tolerance = 0.01
    const needsUpdate = items.some((item) => {
      const sourceDimensions = getSourceDimensions(item)
      const resolved = resolveTransform(item, canvas, sourceDimensions)
      return Math.abs(resolved.opacity - 1) > tolerance
    })
    if (needsUpdate) {
      onTransformChange(itemIds, { opacity: 1 })
    }
  }, [items, itemIds, onTransformChange, canvas])

  const handleResetCornerRadius = useCallback(() => {
    const tolerance = 0.5
    const needsUpdate = roundableItems.some((item) => {
      const sourceDimensions = getSourceDimensions(item)
      const resolved = resolveTransform(item, canvas, sourceDimensions)
      return resolved.cornerRadius > tolerance
    })
    if (needsUpdate) {
      onTransformChange(roundableIds, { cornerRadius: 0 })
    }
  }, [roundableItems, roundableIds, onTransformChange, canvas])

  return (
    <PropertySection title={t('editor.fillSection.composite')} icon={Droplet} defaultOpen={true}>
      {/* Opacity */}
      <PropertyRow label={t('editor.fillSection.opacity')}>
        <div className="flex items-center gap-1 w-full">
          <SliderInput
            value={opacity}
            onChange={handleOpacityChange}
            onLiveChange={handleOpacityLiveChange}
            min={0}
            max={100}
            step={1}
            unit="%"
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property="opacity"
            currentValue={demixValue(opacityRaw, 1)}
          />
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7 flex-shrink-0"
            onClick={handleResetOpacity}
            title={t('editor.fillSection.resetOpacity')}
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </Button>
        </div>
      </PropertyRow>

      {/* Blend Mode */}
      <PropertyRow label={t('editor.fillSection.blend')}>
        <Select
          value={hasShapeMask ? 'normal' : demixValue(blendMode, undefined)}
          onValueChange={handleBlendModeChange}
          disabled={hasShapeMask}
        >
          <SelectTrigger className="h-7 text-xs flex-1 min-w-0">
            <SelectValue
              placeholder={
                hasShapeMask || blendMode !== 'mixed'
                  ? t('editor.fillSection.blendNormal')
                  : t('editor.fillSection.blendMixed')
              }
            />
          </SelectTrigger>
          <SelectContent>
            {BLEND_MODE_GROUPS.map((group) => (
              <SelectGroup key={group.label}>
                <SelectLabel className="text-[10px] text-muted-foreground">
                  {group.label}
                </SelectLabel>
                {group.modes.map((mode) => (
                  <SelectItem key={mode} value={mode} className="text-xs">
                    {BLEND_MODE_LABELS[mode]}
                  </SelectItem>
                ))}
              </SelectGroup>
            ))}
          </SelectContent>
        </Select>
      </PropertyRow>

      {/* Corner Radius */}
      {roundableItems.length > 0 && (
      <PropertyRow label={t('editor.fillSection.radius')}>
        <div className="flex items-center gap-1 w-full">
          <NumberInput
            value={cornerRadius}
            onChange={handleCornerRadiusChange}
            onLiveChange={handleCornerRadiusLiveChange}
            min={0}
            max={1000}
            step={1}
            unit="px"
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={roundableIds}
            property="cornerRadius"
            currentValue={demixValue(cornerRadius, 0)}
          />
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7 flex-shrink-0"
            onClick={handleResetCornerRadius}
            title={t('editor.fillSection.resetRadius')}
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </Button>
        </div>
      </PropertyRow>
      )}
    </PropertySection>
  )
})
