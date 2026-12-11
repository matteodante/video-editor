import { memo, useCallback, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Camera, RotateCcw, Wand2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { KeyframeToggle } from '@/features/effects/deps/keyframes-contract'
import { useItemsStore } from '@/features/effects/deps/timeline-contract'
import { useProjectStore } from '@/features/effects/deps/projects-contract'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useColorMatchReferenceStore } from '@/features/effects/stores/color-match-reference-store'
import { PropertyRow, SliderInput } from '@/shared/ui/property-controls'
import { cn } from '@/shared/ui/cn'
import { getEffectDefinitionName, getEffectParamLabel } from '@/features/effects/utils/effect-i18n'
import {
  fromLayerSelectValue,
  getLayerPickerOptions,
  NO_LAYER_VALUE,
  toLayerSelectValue,
} from '@/features/effects/utils/layer-picker'
import {
  computeShotColorMatchFromFrames,
  shotColorMatchToParams,
  type ShotColorMatchFrame,
  type ShotColorMatchOutput,
} from '@/features/effects/utils/shot-color-match'
import { EffectPanelHeaderRow } from './effect-panel-header-actions'
import { ParamResetButton } from './param-reset-button'
import type { GpuKeyframePanelProps, GpuParamUpdates } from './panel-props'

export interface GpuColorMatchPanelProps extends GpuKeyframePanelProps {
  onParamsBatchChange: (effectId: string, updates: GpuParamUpdates) => void
  onParamsBatchLiveChange: (effectId: string, updates: GpuParamUpdates) => void
  /** Optional bridge/engine match solver override (for native addon or tests). */
  onComputeMatch?: (
    referenceClipId: string,
    referenceFrame: ShotColorMatchFrame | null,
  ) => Promise<ShotColorMatchOutput | null> | ShotColorMatchOutput | null
}

const FINE_TUNE_KEYS = ['strength', 'saturation', 'lift', 'gamma', 'gain'] as const

function readNumberParam(
  params: Record<string, number | boolean | string>,
  key: string,
  fallback: number,
): number {
  const value = params[key]
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback
}

function formatTriple(a: number, b: number, c: number): string {
  return `${a.toFixed(2)} / ${b.toFixed(2)} / ${c.toFixed(2)}`
}

export const GpuColorMatchPanel = memo(function GpuColorMatchPanel({
  itemIds,
  effect,
  gpuEffect,
  definition,
  collapsible = false,
  onEditInColor,
  getKeyframeProperty,
  onParamChange,
  onParamLiveChange,
  onParamsBatchChange,
  onReset,
  onToggle,
  onRemove,
  onMove,
  canMoveUp,
  canMoveDown,
  onComputeMatch,
}: GpuColorMatchPanelProps) {
  const { t } = useTranslation()
  const [collapsed, setCollapsed] = useState(collapsible)
  const [matching, setMatching] = useState(false)
  const currentProjectId = useProjectStore((s) => s.currentProject?.id ?? null)
  const referenceFrame = useColorMatchReferenceStore(
    (s) => s.referenceFramesByProject[currentProjectId ?? '__default__'] ?? null,
  )
  const setStoredReferenceFrame = useColorMatchReferenceStore((s) => s.setReferenceFrame)
  const [statusMessage, setStatusMessage] = useState<string | null>(null)

  const timelineItems = useItemsStore((s) => s.items)
  const referenceOptions = useMemo(
    () => getLayerPickerOptions(timelineItems, itemIds),
    [itemIds, timelineItems],
  )
  const referenceClipId =
    typeof gpuEffect.params.referenceClipId === 'string' ? gpuEffect.params.referenceClipId : ''
  const selectValue = toLayerSelectValue(referenceClipId, referenceOptions)

  const paramEntries = Object.entries(definition.params)
  const isDefault = paramEntries.every(([key, param]) => {
    const val = gpuEffect.params[key]
    if (val === undefined) return true
    if (typeof val === 'number' && typeof param.default === 'number') {
      return Math.abs(val - param.default) < 1e-4
    }
    return val === param.default
  })

  const slopeR = readNumberParam(gpuEffect.params, 'slopeR', 1)
  const slopeG = readNumberParam(gpuEffect.params, 'slopeG', 1)
  const slopeB = readNumberParam(gpuEffect.params, 'slopeB', 1)
  const offsetR = readNumberParam(gpuEffect.params, 'offsetR', 0)
  const offsetG = readNumberParam(gpuEffect.params, 'offsetG', 0)
  const offsetB = readNumberParam(gpuEffect.params, 'offsetB', 0)
  const powerR = readNumberParam(gpuEffect.params, 'powerR', 1)
  const powerG = readNumberParam(gpuEffect.params, 'powerG', 1)
  const powerB = readNumberParam(gpuEffect.params, 'powerB', 1)

  const handleCaptureReference = useCallback(async () => {
    const capture = usePreviewBridgeStore.getState().captureFrameImageData
    if (!capture) {
      setStatusMessage(t('effects.colorMatch.captureUnavailable'))
      return
    }
    const frame = await capture({ width: 128, height: 72 })
    if (!frame) {
      setStatusMessage(t('effects.colorMatch.captureUnavailable'))
      return
    }
    setStoredReferenceFrame(currentProjectId, {
      data: frame.data,
      width: frame.width,
      height: frame.height,
    })
    setStatusMessage(t('effects.colorMatch.referenceCaptured'))
  }, [currentProjectId, setStoredReferenceFrame, t])

  const handleMatchColor = useCallback(async () => {
    if (!effect.enabled || matching) return
    setMatching(true)
    setStatusMessage(null)
    try {
      if (onComputeMatch) {
        const result = await onComputeMatch(referenceClipId, referenceFrame)
        if (!result) {
          setStatusMessage(
            referenceFrame || referenceClipId
              ? t('effects.colorMatch.matchFailed')
              : t('effects.colorMatch.captureReferenceFirst'),
          )
          return
        }
        onParamsBatchChange(effect.id, shotColorMatchToParams(result))
        setStatusMessage(t('effects.colorMatch.matched'))
        return
      }

      const capture = usePreviewBridgeStore.getState().captureFrameImageData
      if (!capture) {
        setStatusMessage(t('effects.colorMatch.captureUnavailable'))
        return
      }
      if (!referenceFrame) {
        setStatusMessage(t('effects.colorMatch.captureReferenceFirst'))
        return
      }
      const sourceFrame = await capture({ width: 128, height: 72 })
      if (!sourceFrame) {
        setStatusMessage(t('effects.colorMatch.captureUnavailable'))
        return
      }
      const computed = computeShotColorMatchFromFrames(
        { data: sourceFrame.data, width: sourceFrame.width, height: sourceFrame.height },
        referenceFrame,
      )
      onParamsBatchChange(effect.id, shotColorMatchToParams(computed))
      setStatusMessage(t('effects.colorMatch.matched'))
    } finally {
      setMatching(false)
    }
  }, [effect.enabled, effect.id, matching, onComputeMatch, onParamsBatchChange, referenceClipId, referenceFrame, t])

  const handleResetAll = useCallback(() => {
    setStatusMessage(null)
    onReset(effect.id)
  }, [effect.id, onReset])

  const renderNumberRow = (key: (typeof FINE_TUNE_KEYS)[number]) => {
    const param = definition.params[key]
    if (!param || param.type !== 'number') return null
    const defaultValue = typeof param.default === 'number' ? param.default : 0
    const value = readNumberParam(gpuEffect.params, key, defaultValue)
    const label = getEffectParamLabel(t, definition, key)
    const keyframeProperty = getKeyframeProperty(effect.id, key)
    return (
      <PropertyRow key={key} label={label} className={!effect.enabled ? 'opacity-50' : undefined}>
        <div className="flex w-full min-w-0 items-center gap-1">
          <SliderInput
            value={value}
            min={param.min ?? 0}
            max={param.max ?? 1}
            step={param.step ?? 0.01}
            onChange={(next) => onParamChange(effect.id, key, next)}
            onLiveChange={(next) => onParamLiveChange(effect.id, key, next)}
            disabled={!effect.enabled}
            className="min-w-0 flex-1"
          />
          {keyframeProperty ? (
            <KeyframeToggle
              itemIds={itemIds}
              property={keyframeProperty}
              currentValue={value}
              disabled={!effect.enabled}
            />
          ) : null}
          <ParamResetButton
            effectId={effect.id}
            paramKey={key}
            label={label}
            value={value}
            defaultValue={defaultValue}
            onParamChange={onParamChange}
          />
        </div>
      </PropertyRow>
    )
  }

  return (
    <div className="space-y-0">
      <EffectPanelHeaderRow
        label={getEffectDefinitionName(t, definition)}
        effectId={effect.id}
        enabled={effect.enabled}
        isDefault={isDefault}
        onReset={handleResetAll}
        onToggle={onToggle}
        onRemove={onRemove}
        onMove={onMove}
        canMoveUp={canMoveUp}
        canMoveDown={canMoveDown}
        collapsed={collapsible ? collapsed : undefined}
        onToggleCollapsed={collapsible ? () => setCollapsed((v) => !v) : undefined}
        onEditInColor={onEditInColor}
      />

      {collapsible && collapsed ? null : (
        <div className={cn('space-y-1.5 pb-1', !effect.enabled && 'opacity-50')}>
          {/* Reference clip selector */}
          <PropertyRow label={t('effects.colorMatch.referenceClip')}>
            <Select
              value={selectValue}
              onValueChange={(value) =>
                onParamChange(effect.id, 'referenceClipId', fromLayerSelectValue(value))
              }
              disabled={!effect.enabled}
            >
              <SelectTrigger className="h-7 w-full text-xs" aria-label={t('effects.colorMatch.referenceClip')}>
                <SelectValue placeholder={t('effects.colorMatch.noReferenceClip')} />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={NO_LAYER_VALUE}>
                  {t('effects.colorMatch.noReferenceClip')}
                </SelectItem>
                {referenceOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </PropertyRow>

          {/* Reference frame capture + Match Color + Reset actions */}
          <div className="flex flex-wrap items-center gap-1 px-2">
            <Button
              variant="outline"
              size="sm"
              className="h-7 flex-1 gap-1 px-2 text-xs"
              onClick={() => void handleCaptureReference()}
              disabled={!effect.enabled || matching}
            >
              <Camera className="h-3 w-3" />
              <span className="truncate">{t('effects.colorMatch.captureReference')}</span>
            </Button>
            <Button
              variant="default"
              size="sm"
              className="h-7 flex-1 gap-1 px-2 text-xs"
              onClick={() => void handleMatchColor()}
              disabled={!effect.enabled || matching}
              data-testid="shot-color-match-apply"
            >
              <Wand2 className="h-3 w-3" />
              <span className="truncate">{t('effects.colorMatch.matchColor')}</span>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              className="h-7 gap-1 px-2 text-xs"
              onClick={handleResetAll}
              disabled={!effect.enabled || isDefault}
              title={t('effects.colorMatch.reset')}
              aria-label={t('effects.colorMatch.reset')}
            >
              <RotateCcw className="h-3 w-3" />
              <span>{t('effects.colorMatch.reset')}</span>
            </Button>
          </div>

          {statusMessage ? (
            <div
              role="status"
              className="px-2 text-[10px] text-muted-foreground"
              data-testid="shot-color-match-status"
            >
              {statusMessage}
            </div>
          ) : null}

          {/* CDL summary readout */}
          <div className="mx-2 rounded-sm border border-border/60 bg-secondary/25 px-2 py-1 text-[10px] font-mono text-muted-foreground">
            <div className="flex justify-between">
              <span>{t('effects.colorMatch.cdlSlope')}</span>
              <span>{formatTriple(slopeR, slopeG, slopeB)}</span>
            </div>
            <div className="flex justify-between">
              <span>{t('effects.colorMatch.cdlOffset')}</span>
              <span>{formatTriple(offsetR, offsetG, offsetB)}</span>
            </div>
            <div className="flex justify-between">
              <span>{t('effects.colorMatch.cdlPower')}</span>
              <span>{formatTriple(powerR, powerG, powerB)}</span>
            </div>
          </div>

          {/* Fine-tune sliders */}
          <div className="px-2 pt-0.5 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
            {t('effects.colorMatch.fineTune')}
          </div>
          {FINE_TUNE_KEYS.map(renderNumberRow)}
        </div>
      )}
    </div>
  )
})
