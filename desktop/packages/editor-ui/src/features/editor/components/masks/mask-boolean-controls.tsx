import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { MASK_EXPANSION_LIMIT_PX, MASK_MODES, type MaskMode } from '@/types/masks'
import type { ShapeItem } from '@/types/timeline'
import { useThrottledFrame } from '@/features/editor/deps/preview'
import { PropertyRow, PropertySliderControl } from '../properties-sidebar/components'
import { demixValue } from '../properties-sidebar/utils'
import { useKeyframesByItemId } from '../properties-sidebar/clip-panel/use-keyframes-by-item-id'
import {
  commitMaskExpansion,
  getMaskExpansionAt,
  getSharedMaskMode,
  setMaskMode,
} from './mask-edits'

interface MaskBooleanControlsProps {
  masks: ShapeItem[]
  disabled: boolean
}

/** Mask Mode and keyframable Mask Expansion rows for the selected mask shapes. */
export function MaskBooleanControls({ masks, disabled }: MaskBooleanControlsProps) {
  const { t } = useTranslation()
  const itemIds = useMemo(() => masks.map((mask) => mask.id), [masks])
  const keyframesByItemId = useKeyframesByItemId(itemIds)
  const currentFrame = useThrottledFrame()

  const mode = getSharedMaskMode(masks)
  const expansionByItemId = Object.fromEntries(
    masks.map((mask) => [mask.id, getMaskExpansionAt(mask, keyframesByItemId.get(mask.id), currentFrame)]),
  )
  const expansions = new Set(Object.values(expansionByItemId))
  const expansion = expansions.size === 1 ? [...expansions][0]! : 'mixed'
  const commitExpansion = (value: number) =>
    commitMaskExpansion(masks, value, keyframesByItemId, currentFrame)

  return (
    <>
      <PropertyRow label={t('masks.mode')}>
        <Select
          value={mode}
          onValueChange={(value) => setMaskMode(masks, value as MaskMode)}
          disabled={disabled}
        >
          <SelectTrigger className="h-7 text-xs flex-1 min-w-0" data-testid="mask-mode-select">
            <SelectValue placeholder={t('editor.shapeSection.mixed')} />
          </SelectTrigger>
          <SelectContent>
            {MASK_MODES.map((value) => (
              <SelectItem key={value} value={value} className="text-xs">
                {t(`masks.modes.${value}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </PropertyRow>

      <PropertyRow label={t('masks.expansion')}>
        <PropertySliderControl
          value={expansion}
          onChange={commitExpansion}
          min={-MASK_EXPANSION_LIMIT_PX}
          max={MASK_EXPANSION_LIMIT_PX}
          step={1}
          unit="px"
          disabled={disabled}
          data-testid="mask-expansion-slider"
          keyframe={{
            itemIds,
            property: 'maskExpansion',
            currentValue: demixValue(expansion, 0),
            currentValuesByItemId: expansionByItemId,
            disabled,
          }}
          onReset={() => commitExpansion(0)}
          resetLabel={t('editor.shapeSection.resetToDefault')}
        />
      </PropertyRow>
    </>
  )
}
