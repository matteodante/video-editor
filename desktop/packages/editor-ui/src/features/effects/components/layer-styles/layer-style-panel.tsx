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
import { removeLayerStyle, updateLayerStyle } from '@/features/effects/deps/timeline-contract'
import { commitLayerStyleNumber } from '../../utils/layer-style-edits'
import type { ItemKeyframes } from '@/types/keyframe'
import {
  LAYER_STYLE_FIELDS,
  LAYER_STYLE_KIND_LABELS,
  LAYER_STYLE_NUMBER_RANGES,
  LAYER_STYLE_POSITIONS,
  applyLayerStyleUpdate,
  buildLayerStyleAnimatableProperty,
  getLayerStyleNumber,
  type LayerStyle,
  type LayerStyleColorParam,
  type LayerStyleNumberParam,
  type LayerStylePosition,
} from '@/types/layer-style'
import type { TimelineItem } from '@/types/timeline'

const HEADER_CLASS =
  'flex min-w-0 items-center justify-between gap-2 border-y border-border/60 bg-muted/35 px-2 py-1'

/**
 * Sliders commit on release only: the engine draws layer styles, and it sees committed edits
 * alone, so intermediate drag values would only add undo steps.
 */
function ignoreLiveChange(): void {}

function formatPercent(value: number): string {
  return `${Math.round(value * 100)}%`
}

function formatPercentInput(value: number): string {
  return String(Math.round(value * 100))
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
      commitLayerStyleNumber(item, style, param, value, itemKeyframes, currentFrame),
    [currentFrame, item, itemKeyframes, style],
  )

  const handleColorChange = useCallback(
    (param: LayerStyleColorParam, value: string) => {
      if (applyLayerStyleUpdate(style, { [param]: value })[param] === style[param]) return
      updateLayerStyle(item.id, style.id, { [param]: value })
    },
    [item.id, style],
  )

  return (
    <div className="space-y-0" data-testid={`layer-style-${style.kind}`}>
      <div className={HEADER_CLASS}>
        <button
          type="button"
          onClick={() => setCollapsed((value) => !value)}
          aria-expanded={!collapsed}
          className="flex flex-1 items-center gap-1 min-w-0 text-left text-xs text-muted-foreground hover:text-foreground"
        >
          {collapsed ? (
            <ChevronRight className="w-3.5 h-3.5 flex-shrink-0" />
          ) : (
            <ChevronDown className="w-3.5 h-3.5 flex-shrink-0" />
          )}
          <span className="truncate">{kindLabel}</span>
        </button>
        <div className="flex items-center gap-1 min-w-0 justify-end">
          <Switch
            checked={style.enabled}
            onCheckedChange={(enabled) => updateLayerStyle(item.id, style.id, { enabled })}
            aria-label={t('layerStyles.toggle', { name: kindLabel })}
            className="scale-75"
          />
          <Button
            variant="ghost"
            size="icon"
            className="h-6 w-6 flex-shrink-0"
            onClick={() => removeLayerStyle(item.id, style.id)}
            title={t('layerStyles.remove', { name: kindLabel })}
            aria-label={t('layerStyles.remove', { name: kindLabel })}
          >
            <Trash2 className="w-3 h-3" />
          </Button>
        </div>
      </div>

      {collapsed
        ? null
        : LAYER_STYLE_FIELDS[style.kind].map((field) => {
            const label = t(field.labelKey)
            const rowClass = style.enabled ? undefined : 'opacity-50'

            if (field.control === 'color') {
              return (
                <PropertyRow key={field.labelKey} label={label} className={rowClass}>
                  <ColorPicker
                    color={style[field.param]}
                    onChange={(value) => handleColorChange(field.param, value)}
                    label={label}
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
                <SliderInput
                  value={value}
                  onChange={(next) => handleNumberChange(field.param, next)}
                  onLiveChange={ignoreLiveChange}
                  min={range.min}
                  max={range.max}
                  step={range.step}
                  unit={percent ? undefined : range.unit}
                  formatValue={percent ? formatPercent : undefined}
                  formatInputValue={percent ? formatPercentInput : undefined}
                  parseInputValue={percent ? parsePercentInput : undefined}
                  className="flex-1 min-w-0"
                />
                <KeyframeToggle itemIds={itemIds} property={property} currentValue={value} />
              </PropertyRow>
            )
          })}
    </div>
  )
})
