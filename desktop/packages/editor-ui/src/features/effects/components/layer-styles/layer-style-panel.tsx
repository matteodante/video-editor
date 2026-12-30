import { memo, useCallback, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronDown, ChevronRight, Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Switch } from '@/components/ui/switch'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { ColorPicker, PropertyRow, SliderInput } from '@/shared/ui/property-controls'
import {
  KeyframeToggle,
  getScalarPropertyDisplayValue,
} from '@/features/effects/deps/keyframes-contract'
import { KeyedField, removeLayerStyle, updateLayerStyle } from '@/features/effects/deps/timeline-contract'
import { commitLayerStyleNumber } from '../../utils/layer-style-edits'
import type { ItemKeyframes } from '@/types/keyframe'
import {
  LAYER_STYLE_FIELDS,
  LAYER_STYLE_KIND_LABELS,
  LAYER_STYLE_NUMBER_RANGES,
  LAYER_STYLE_POSITIONS,
  buildLayerStyleAnimatableProperty,
  getLayerStyleNumber,
  type LayerStyle,
  type LayerStyleNumberParam,
  type LayerStylePosition,
} from '@/types/layer-style'
import type { TimelineItem } from '@/types/timeline'

const HEADER_CLASS =
  'flex min-w-0 items-center justify-between gap-1 bg-muted/35 px-1.5 py-1'

/**
 * Sliders commit on release only: the engine draws layer styles, and it sees committed edits
 * alone, so intermediate drag values would only add undo steps.
 */
function ignoreLiveChange(): void {}

function formatPercent(value: number): string {
  return `${formatPercentInput(value)}%`
}

function formatPercentInput(value: number): string {
  return String(Number((value * 100).toFixed(2)))
}

function parsePercentInput(raw: string): number {
  return Number.parseFloat(raw) / 100
}

interface LayerStylePanelProps {
  item: TimelineItem
  style: LayerStyle
  itemKeyframes: ItemKeyframes | null
  currentFrame: number
}

export const LayerStylePanel = memo(function LayerStylePanel({
  item,
  style,
  itemKeyframes,
  currentFrame,
}: LayerStylePanelProps) {
  const { t } = useTranslation()
  const [collapsed, setCollapsed] = useState(false)
  const kindLabel = t(`layerStyles.kinds.${style.kind}`, {
    defaultValue: LAYER_STYLE_KIND_LABELS[style.kind],
  })
  const relativeFrame = currentFrame - item.from
  const itemIds = useMemo(() => [item.id], [item.id])

  const handleNumberChange = useCallback(
    (param: LayerStyleNumberParam, value: number) =>
      commitLayerStyleNumber(item, style, param, value),
    [item, style],
  )

  return (
    <div
      className="overflow-hidden rounded-md border border-border/60 bg-secondary/15"
      data-testid={`layer-style-${style.kind}`}
    >
      <div className={`${HEADER_CLASS} ${collapsed ? '' : 'border-b border-border/50'}`}>
        <button
          type="button"
          onClick={() => setCollapsed((value) => !value)}
          aria-expanded={!collapsed}
          title={kindLabel}
          className="flex flex-1 items-center gap-1 min-w-0 text-left text-xs font-medium text-foreground/90 hover:text-foreground"
        >
          {collapsed ? (
            <ChevronRight className="w-3.5 h-3.5 flex-shrink-0 text-muted-foreground" />
          ) : (
            <ChevronDown className="w-3.5 h-3.5 flex-shrink-0 text-muted-foreground" />
          )}
          <span className="truncate">{kindLabel}</span>
        </button>
        <div className="flex items-center gap-0.5 shrink-0 justify-end">
          <Switch
            checked={style.enabled}
            onCheckedChange={(enabled) => updateLayerStyle(item.id, style.id, { enabled })}
            aria-label={t('layerStyles.toggle', { name: kindLabel })}
            className="scale-75"
          />
          <Button
            variant="ghost"
            size="icon"
            className="h-5 w-5 flex-shrink-0"
            onClick={() => removeLayerStyle(item.id, style.id)}
            title={t('layerStyles.remove', { name: kindLabel })}
            aria-label={t('layerStyles.remove', { name: kindLabel })}
          >
            <Trash2 className="w-3 h-3" />
          </Button>
        </div>
      </div>

      {collapsed ? null : (
        <div className="px-2 py-1.5 space-y-0.5">
          {LAYER_STYLE_FIELDS[style.kind].map((field) => {
            const label = t(field.labelKey)
            const rowClass = style.enabled ? undefined : 'opacity-50'

            if (field.control === 'color') {
              return (
                <PropertyRow key={field.labelKey} label={label} className={rowClass}>
                  <ColorPicker
                    ariaLabel={label}
                    color={style[field.param]}
                    onChange={(value) => updateLayerStyle(item.id, style.id, { [field.param]: value })}
                    allowAlpha
                  />
                </PropertyRow>
              )
            }

            if (field.control === 'position') {
              return (
                <PropertyRow key={field.labelKey} label={label} className={rowClass}>
                  <Select
                    value={style.position}
                    onValueChange={(value) =>
                      updateLayerStyle(item.id, style.id, { position: value as LayerStylePosition })
                    }
                  >
                    <SelectTrigger className="h-6 text-xs flex-1 min-w-0">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {LAYER_STYLE_POSITIONS.map((position) => (
                        <SelectItem key={position} value={position}>
                          {t(`layerStyles.positions.${position}`)}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </PropertyRow>
              )
            }

            const range = LAYER_STYLE_NUMBER_RANGES[field.param]
            const property = buildLayerStyleAnimatableProperty(style.kind, style.id, field.param)
            const value = getScalarPropertyDisplayValue(
              itemKeyframes,
              property,
              relativeFrame,
              getLayerStyleNumber(style, field.param),
            )
            const percent = range.displayScale === 100
            return (
              <PropertyRow key={field.labelKey} label={label} className={rowClass}>
                <KeyedField itemIds={itemIds} property={property}>
                  <SliderInput
                    value={value}
                    onChange={(next) => handleNumberChange(field.param, next)}
                    onLiveChange={ignoreLiveChange}
                    min={range.min}
                    max={range.max}
                    step={range.step}
                    typedStep={range.step / 100}
                    unit={percent ? undefined : range.unit}
                    formatValue={percent ? formatPercent : undefined}
                    formatInputValue={percent ? formatPercentInput : undefined}
                    parseInputValue={percent ? parsePercentInput : undefined}
                    className="flex-1 min-w-0"
                  />
                  <KeyframeToggle itemIds={itemIds} property={property} currentValue={value} />
                </KeyedField>
              </PropertyRow>
            )
          })}
        </div>
      )}
    </div>
  )
})
