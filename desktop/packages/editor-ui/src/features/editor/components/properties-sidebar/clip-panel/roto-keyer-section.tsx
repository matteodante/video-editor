import { memo, useCallback, useMemo } from 'react'
import type { TimelineItem } from '@/types/timeline'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { updateEffect } from '@/features/editor/deps/timeline-store'
import {
  KeyerMatteControls,
  LumaKeyPanel,
  type ChromaKeySettings,
  type KeyerViewMode,
  type LumaKeySettings,
} from '../../roto'

interface RotoKeyerSectionProps {
  readonly items: readonly TimelineItem[]
  readonly hideLumaKey?: boolean
}

function asNumber(val: number | boolean | string | undefined, fallback: number): number {
  return typeof val === 'number' && Number.isFinite(val) ? val : fallback
}

function asViewMode(val: number | boolean | string | undefined): KeyerViewMode {
  if (val === 'screenMatte' || val === 'status') return val
  return 'final'
}

export const RotoKeyerSection = memo(function RotoKeyerSection({
  items,
  hideLumaKey = false,
}: RotoKeyerSectionProps) {
  const primary = items[0]

  const effects = primary?.effects ?? []
  const chromaKeyEffect = useMemo(
    () =>
      effects.find(
        (entry): entry is ItemEffect & { effect: GpuEffect } =>
          entry.effect.type === 'gpu-effect' && entry.effect.gpuEffectType === 'gpu-chroma-key',
      ) ?? null,
    [effects],
  )
  const lumaKeyEffect = useMemo(
    () =>
      effects.find(
        (entry): entry is ItemEffect & { effect: GpuEffect } =>
          entry.effect.type === 'gpu-effect' && entry.effect.gpuEffectType === 'gpu-luma-key',
      ) ?? null,
    [effects],
  )

  const handleChromaKeyChange = useCallback(
    (next: ChromaKeySettings) => {
      if (!primary || !chromaKeyEffect) return
      updateEffect(primary.id, chromaKeyEffect.id, {
        effect: {
          ...chromaKeyEffect.effect,
          params: {
            ...chromaKeyEffect.effect.params,
            viewMode: next.viewMode,
            screenSoftness: next.screenSoftness,
            clipBlack: next.clipBlack,
            clipWhite: next.clipWhite,
            spillSuppression: next.spillSuppression,
            edgeChoke: next.edgeChoke,
          },
        },
      })
    },
    [chromaKeyEffect, primary],
  )

  const handleLumaKeyChange = useCallback(
    (next: LumaKeySettings) => {
      if (!primary || !lumaKeyEffect) return
      updateEffect(primary.id, lumaKeyEffect.id, {
        effect: {
          ...lumaKeyEffect.effect,
          params: {
            ...lumaKeyEffect.effect.params,
            thresholdLow: next.thresholdLow,
            thresholdHigh: next.thresholdHigh,
            softness: next.softness,
            invert: next.invert,
            clipBlack: next.clipBlack,
            clipWhite: next.clipWhite,
            edgeChoke: next.edgeChoke,
            viewMode: next.viewMode,
          },
        },
      })
    },
    [lumaKeyEffect, primary],
  )

  const showLumaKey = !hideLumaKey && lumaKeyEffect !== null
  if (!primary || (!chromaKeyEffect && !showLumaKey)) return null

  return (
    <div className="space-y-2" data-testid="clip-roto-keyer-section">
      {chromaKeyEffect && (
        <KeyerMatteControls
          settings={{
            viewMode: asViewMode(chromaKeyEffect.effect.params.viewMode),
            screenSoftness: asNumber(chromaKeyEffect.effect.params.screenSoftness, 0.2),
            clipBlack: asNumber(chromaKeyEffect.effect.params.clipBlack, 0),
            clipWhite: asNumber(chromaKeyEffect.effect.params.clipWhite, 1),
            spillSuppression: asNumber(chromaKeyEffect.effect.params.spillSuppression, 0.5),
            edgeChoke: asNumber(chromaKeyEffect.effect.params.edgeChoke, 0),
          }}
          disabled={!chromaKeyEffect.enabled}
          onChange={handleChromaKeyChange}
        />
      )}

      {showLumaKey && lumaKeyEffect && (
        <LumaKeyPanel
          settings={{
            thresholdLow: asNumber(lumaKeyEffect.effect.params.thresholdLow, 0.1),
            thresholdHigh: asNumber(lumaKeyEffect.effect.params.thresholdHigh, 0.4),
            softness: asNumber(lumaKeyEffect.effect.params.softness, 0.1),
            invert: Boolean(lumaKeyEffect.effect.params.invert),
            clipBlack: asNumber(lumaKeyEffect.effect.params.clipBlack, 0),
            clipWhite: asNumber(lumaKeyEffect.effect.params.clipWhite, 1),
            edgeChoke: asNumber(lumaKeyEffect.effect.params.edgeChoke, 0),
            viewMode: asViewMode(lumaKeyEffect.effect.params.viewMode),
          }}
          disabled={!lumaKeyEffect.enabled}
          onChange={handleLumaKeyChange}
        />
      )}
    </div>
  )
})
