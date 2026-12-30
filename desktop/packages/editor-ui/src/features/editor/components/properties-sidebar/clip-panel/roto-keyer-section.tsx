import { memo, useCallback, useMemo } from 'react'
import type { TimelineItem } from '@/types/timeline'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { usePlaybackStore } from '@/shared/state/playback'
import { useGizmoStore } from '@/features/editor/deps/preview'
import { resolveEffectStackForPreview } from '@/features/editor/deps/keyframes-contract'
import { updateEffect, useKeyframesStore } from '@/features/editor/deps/timeline-store'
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

  const handleChange = useCallback(
    (entry: (ItemEffect & { effect: GpuEffect }) | null, settings: Partial<ChromaKeySettings> | Partial<LumaKeySettings>, preview: boolean) => {
      if (!primary || !entry) return
      // The matte controls do not own the sampled key color or tolerance.
      const params: GpuEffect['params'] = {}
      for (const [key, value] of Object.entries(settings)) {
        if (key !== 'keyColor' && key !== 'tolerance' && value !== undefined) params[key] = value
      }
      const gizmo = useGizmoStore.getState()
      // Crossing the other threshold can clamp a drag back to its starting value.
      // Remove the previous sample even when the normalized edit has no changes.
      if (!Object.keys(params).length) {
        gizmo.clearPreviewForItems([primary.id])
        return
      }
      if (preview) {
        const stack = resolveEffectStackForPreview(
          primary, useKeyframesStore.getState().keyframesByItemId[primary.id], usePlaybackStore.getState().currentFrame,
        )
        gizmo.setEffectsPreviewNew({ [primary.id]: stack.map(candidate =>
          candidate.id === entry.id && candidate.effect.type === 'gpu-effect'
            ? { ...candidate, effect: { ...candidate.effect, params: { ...candidate.effect.params, ...params } } }
            : candidate,
        ) })
        return
      }
      updateEffect(primary.id, entry.id, {
        effect: { ...entry.effect, params: { ...entry.effect.params, ...params } },
      })
      gizmo.clearPreviewForItems([primary.id])
    },
    [primary],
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
          onChange={(settings, preview = false) => handleChange(chromaKeyEffect, settings, preview)}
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
          onChange={(settings, preview = false) => handleChange(lumaKeyEffect, settings, preview)}
        />
      )}
    </div>
  )
})
