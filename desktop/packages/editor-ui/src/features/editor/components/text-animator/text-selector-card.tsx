import { useTranslation } from 'react-i18next'
import { X } from 'lucide-react'
import type {
  TextRangeSelector,
  TextRangeShape,
  TextRangeUnits,
  TextSelector,
  TextSelectorBasis,
  TextSelectorMode,
  TextWigglySelector,
} from '@/types/text-animator'
import { SliderInput } from '@/shared/ui/property-controls'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { KeyframeToggle } from '@/features/editor/deps/keyframes'
import {
  RANGE_SHAPES,
  RANGE_UNITS,
  SELECTOR_BASES,
  SELECTOR_MODES,
  textSelectorParamKey,
} from './text-animator-model'
interface SelectorCardProps {
  animatorId: string
  selector: TextSelector
  index: number
  itemIds: string[]
  onChange: (next: TextSelector) => void
  onRemove: () => void
}

export function SelectorCard({
  animatorId,
  selector,
  index,
  itemIds,
  onChange,
  onRemove,
}: SelectorCardProps) {
  const { t } = useTranslation()
  const title =
    selector.type === 'range'
      ? t('textAnimator.rangeSelectorTitle', { index: index + 1 })
      : t('textAnimator.wigglySelectorTitle', { index: index + 1 })

  return (
    <div className="flex flex-col gap-1.5 rounded border border-border/50 bg-background/40 p-1.5">
      <div className="flex items-center justify-between gap-1">
        <span className="text-[10px] font-medium text-foreground">{title}</span>
        <button
          type="button"
          onClick={onRemove}
          aria-label={t('textAnimator.removeSelector')}
          className="rounded p-0.5 text-muted-foreground hover:bg-secondary/60 hover:text-foreground"
        >
          <X className="h-2.5 w-2.5" />
        </button>
      </div>

      {/* Mode & Based On */}
      <div className="grid grid-cols-2 gap-1.5">
        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">{t('textAnimator.selector.mode')}</span>
          <Select
            value={selector.mode}
            onValueChange={(v) => onChange({ ...selector, mode: v as TextSelectorMode })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SELECTOR_MODES.map((m) => (
                <SelectItem key={m} value={m} className="text-[11px]">
                  {t(`textAnimator.modes.${m}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">
            {t('textAnimator.selector.basedOn')}
          </span>
          <Select
            value={selector.basedOn}
            onValueChange={(v) => onChange({ ...selector, basedOn: v as TextSelectorBasis })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SELECTOR_BASES.map((b) => (
                <SelectItem key={b} value={b} className="text-[11px]">
                  {t(`textAnimator.basis.${b}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      {selector.type === 'range' ? (
        <RangeSelectorFields
          animatorId={animatorId}
          selector={selector}
          itemIds={itemIds}
          onChange={onChange}
        />
      ) : (
        <WigglySelectorFields
          animatorId={animatorId}
          selector={selector}
          itemIds={itemIds}
          onChange={onChange}
        />
      )}
    </div>
  )
}

function RangeSelectorFields({
  animatorId,
  selector,
  itemIds,
  onChange,
}: {
  animatorId: string
  selector: TextRangeSelector
  itemIds: string[]
  onChange: (next: TextRangeSelector) => void
}) {
  const { t } = useTranslation()
  const isPct = selector.units === 'percent'
  const unitSuffix = isPct ? '%' : ''
  const rangeMax = isPct ? 100 : 200

  return (
    <div className="flex flex-col gap-1.5">
      <div className="grid grid-cols-2 gap-1.5">
        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">
            {t('textAnimator.selector.units')}
          </span>
          <Select
            value={selector.units}
            onValueChange={(v) => onChange({ ...selector, units: v as TextRangeUnits })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {RANGE_UNITS.map((u) => (
                <SelectItem key={u} value={u} className="text-[11px]">
                  {t(`textAnimator.units.${u}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">
            {t('textAnimator.selector.shape')}
          </span>
          <Select
            value={selector.shape}
            onValueChange={(v) => onChange({ ...selector, shape: v as TextRangeShape })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {RANGE_SHAPES.map((s) => (
                <SelectItem key={s} value={s} className="text-[11px]">
                  {t(`textAnimator.shapes.${s}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      {(
        [
          ['start', 0, rangeMax, isPct ? 1 : 0.5, unitSuffix],
          ['end', 0, rangeMax, isPct ? 1 : 0.5, unitSuffix],
          ['offset', -rangeMax, rangeMax, isPct ? 1 : 0.5, unitSuffix],
          ['amount', -100, 100, 1, '%'],
          ['smoothness', 0, 100, 1, '%'],
          ['easeHigh', -100, 100, 1, '%'],
          ['easeLow', -100, 100, 1, '%'],
        ] as const
      ).map(([param, min, max, step, unit]) => (
        <div key={param} className="flex items-center gap-1">
          <SliderInput
            label={t(`textAnimator.selector.${param}`)}
            value={selector[param]}
            min={min}
            max={max}
            step={step}
            unit={unit}
            onChange={(v) => onChange({ ...selector, [param]: v })}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textSelectorParamKey(animatorId, selector.id, param)}
            currentValue={selector[param]}
          />
        </div>
      ))}

      <div className="flex items-center justify-between gap-2 pt-0.5">
        <label className="flex items-center gap-1.5 text-[10px] text-foreground cursor-pointer select-none">
          <input
            type="checkbox"
            checked={selector.randomizeOrder}
            onChange={(e) => onChange({ ...selector, randomizeOrder: e.target.checked })}
            className="h-3 w-3 rounded border-border accent-primary"
          />
          <span>{t('textAnimator.selector.randomizeOrder')}</span>
        </label>
        {selector.randomizeOrder && (
          <SliderInput
            label={t('textAnimator.selector.randomSeed')}
            value={selector.randomSeed}
            min={0}
            max={999}
            step={1}
            onChange={(v) => onChange({ ...selector, randomSeed: Math.round(v) })}
            className="w-28"
          />
        )}
      </div>
    </div>
  )
}

function WigglySelectorFields({
  animatorId,
  selector,
  itemIds,
  onChange,
}: {
  animatorId: string
  selector: TextWigglySelector
  itemIds: string[]
  onChange: (next: TextWigglySelector) => void
}) {
  const { t } = useTranslation()

  return (
    <div className="flex flex-col gap-1.5">
      {(
        [
          ['maxAmount', -100, 100, 1, '%'],
          ['minAmount', -100, 100, 1, '%'],
          ['wigglesPerSecond', 0, 20, 0.1, ''],
          ['correlation', 0, 100, 1, '%'],
          ['temporalPhase', -360, 360, 1, '°'],
          ['spatialPhase', -360, 360, 1, '°'],
        ] as const
      ).map(([param, min, max, step, unit]) => (
        <div key={param} className="flex items-center gap-1">
          <SliderInput
            label={t(`textAnimator.selector.${param}`)}
            value={selector[param]}
            min={min}
            max={max}
            step={step}
            unit={unit}
            onChange={(v) => onChange({ ...selector, [param]: v })}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textSelectorParamKey(animatorId, selector.id, param)}
            currentValue={selector[param]}
          />
        </div>
      ))}

      <div className="flex items-center justify-between gap-2 pt-0.5">
        <label className="flex items-center gap-1.5 text-[10px] text-foreground cursor-pointer select-none">
          <input
            type="checkbox"
            checked={selector.lockDimensions}
            onChange={(e) => onChange({ ...selector, lockDimensions: e.target.checked })}
            className="h-3 w-3 rounded border-border accent-primary"
          />
          <span>{t('textAnimator.selector.lockDimensions')}</span>
        </label>
        <SliderInput
          label={t('textAnimator.selector.randomSeed')}
          value={selector.randomSeed}
          min={0}
          max={999}
          step={1}
          onChange={(v) => onChange({ ...selector, randomSeed: Math.round(v) })}
          className="w-28"
        />
      </div>
    </div>
  )
}
