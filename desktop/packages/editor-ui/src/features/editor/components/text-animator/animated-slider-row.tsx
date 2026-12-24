import type { ReactNode } from 'react'
import { SliderInput } from '@/shared/ui/property-controls'
import type { AnimatableProperty } from '@/types/keyframe'
import {
  KeyframeToggle,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
} from '@/features/editor/deps/keyframes'
import { useThrottledFrame } from '@/features/editor/deps/preview'
import {
  storeTypedValue,
  useItemsStore,
  useKeyframesStore,
} from '@/features/editor/deps/timeline-store'
import { KeyedField } from '@/features/editor/deps/timeline-ui'

interface AnimatedSliderRowProps {
  itemIds: string[]
  property: AnimatableProperty
  label: string
  /** The stored value, shown where the property has no keys. */
  value: number
  min: number
  max: number
  step: number
  unit: string
  /** Stores the value where the property has no keys, so not in the clips that animate it. */
  onChange: (value: number, animatedIds: readonly string[]) => void
  children?: ReactNode
}

/** A slider for a value that can have keys: it shows the value under the playhead, and changes it there. */
export function AnimatedSliderRow({
  itemIds,
  property,
  value,
  onChange,
  children,
  ...slider
}: AnimatedSliderRowProps) {
  const itemId = itemIds[0]
  const from = useItemsStore((s) => (itemId ? s.itemById[itemId]?.from : undefined)) ?? 0
  const lanes = useKeyframesStore((s) => (itemId ? s.keyframesByItemId[itemId] : undefined))
  const frame = useThrottledFrame()
  const shown = resolveKeyframedScalarValue(getPropertyKeyframes(lanes, property), frame - from, value, {
    itemId,
    property,
    globalFrame: frame,
  })
  return (
    <div className="flex items-center gap-1">
      <KeyedField itemIds={itemIds} property={property}>
        <SliderInput
          {...slider}
          value={shown}
          onChange={(next) =>
            storeTypedValue(itemIds, property, next, (rest) =>
              onChange(
                next,
                itemIds.filter((id) => !rest.includes(id)),
              ),
            )
          }
          className="flex-1 min-w-0"
        />
        <KeyframeToggle itemIds={itemIds} property={property} currentValue={shown} />
      </KeyedField>
      {children}
    </div>
  )
}
