import { memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'

import { Separator } from '@/components/ui/separator'
import { cn } from '@/shared/ui/cn'
import { useGizmoStore } from '@/features/editor/deps/preview'
import { updateItems } from '@/features/editor/deps/timeline-store'
import type { SubtitleSegmentItem, TextItem } from '@/types/timeline'

import { ColorPicker, PropertyRow, SliderInput } from '../components'
import {
  CAPTION_STYLE_PRESETS,
  type CaptionStylePreset,
  detectActiveCaptionPreset,
  resolveCaptionStylePatch,
} from '@/shared/typography/caption-style-presets'

type CaptionStylableItem = SubtitleSegmentItem | TextItem

type CaptionPatch = Partial<CaptionStylableItem>
export type CaptionPatchFactory = (transform: CaptionStylableItem['transform']) => CaptionPatch

interface CaptionStyleControlsProps {
  items: CaptionStylableItem[]
  canvasWidth: number
  canvasHeight: number
  onPreviewPatch?: (resolve: CaptionPatchFactory) => void
  onApplyPatch?: (resolve: CaptionPatchFactory) => void
}

export const CaptionStyleControls = memo(function CaptionStyleControls({
  items,
  canvasWidth,
  canvasHeight,
  onApplyPatch,
  onPreviewPatch,
}: CaptionStyleControlsProps) {
  const { t } = useTranslation()

  const applyPatch = useCallback(
    (patch: CaptionPatch | CaptionPatchFactory) => {
      useGizmoStore.getState().clearPreview()
      const resolve = typeof patch === 'function' ? patch : () => patch
      if (onApplyPatch) {
        onApplyPatch(resolve)
        return
      }
      updateItems(items.map(({ id, transform }) => ({ id, updates: resolve(transform) })))
    },
    [items, onApplyPatch],
  )

  const applyPreset = useCallback(
    (preset: CaptionStylePreset) => {
      applyPatch((transform) => resolveCaptionStylePatch(preset, canvasWidth, canvasHeight, transform))
    },
    [applyPatch, canvasHeight, canvasWidth],
  )

  const sample = items[0]
  const activePreset = useMemo(() => (sample ? detectActiveCaptionPreset(sample) : null), [sample])

  if (!sample) return null

  const sampleColor = sample.color ?? '#ffffff'
  const sampleFontSize = sample.fontSize ?? Math.max(36, Math.round(canvasHeight * 0.045))
  const sampleTextPadding = sample.textPadding ?? 16
  const verticalY = Math.round(sample.transform?.y ?? 0)
  const hasBackground = !!sample.backgroundColor
  const verticalRange = Math.max(1, Math.round(canvasHeight / 2))

  const previewStyle = (patch: { fontSize?: number; textPadding?: number }) => {
    if (onPreviewPatch) return onPreviewPatch(() => patch)
    useGizmoStore.getState().setPropertiesPreviewNew(Object.fromEntries(items.map(({ id }) => [id, patch])))
  }

  const verticalPatch = (y: number): CaptionPatchFactory => (transform) => ({
    transform: {
      ...(transform ?? { x: 0, width: 0, height: 0, rotation: 0, opacity: 1 }),
      y,
    },
  })

  const previewVertical = (y: number) => {
    if (onPreviewPatch) return onPreviewPatch(verticalPatch(y))
    useGizmoStore.getState().setTransformPreview(Object.fromEntries(items.map(({ id }) => [id, { y }])))
  }

  return (
    <div className="space-y-1">
      <div>
        <p className="text-[10px] font-semibold uppercase tracking-wide text-muted-foreground pb-1.5">
          {t('editor.captionStyleControls.stylePreset')}
        </p>
        <div className="grid grid-cols-3 gap-1.5">
          {CAPTION_STYLE_PRESETS.map((preset) => (
            <button
              key={preset.id}
              type="button"
              title={t(preset.hintKey)}
              onClick={() => applyPreset(preset)}
              className={cn(
                'rounded border px-2 py-1.5 text-[11px] text-center transition-colors',
                activePreset?.id === preset.id
                  ? 'border-border/70 bg-secondary/60 text-foreground'
                  : 'border-border hover:bg-secondary/40 text-muted-foreground',
              )}
            >
              {preset.label}
            </button>
          ))}
        </div>
      </div>

      <Separator className="my-1" />

      <ColorPicker
        label={t('editor.captionStyleControls.color')}
        color={sampleColor}
        onChange={(color) => applyPatch({ color })}
        onLiveChange={(color) => applyPatch({ color })}
        onReset={() => applyPatch({ color: '#ffffff' })}
        defaultColor="#ffffff"
      />

      <PropertyRow label={t('editor.captionStyleControls.size')}>
        <SliderInput
          value={sampleFontSize}
          onChange={(fontSize) => applyPatch({ fontSize })}
          onLiveChange={(fontSize) => previewStyle({ fontSize })}
          min={8}
          max={400}
          step={1}
          unit="px"
          className="flex-1 min-w-0"
        />
      </PropertyRow>

      <PropertyRow label={t('editor.captionStyleControls.vertical')}>
        <SliderInput
          value={verticalY}
          onChange={(y) => applyPatch(verticalPatch(y))}
          onLiveChange={previewVertical}
          min={-verticalRange}
          max={verticalRange}
          step={1}
          unit="px"
          className="flex-1 min-w-0"
        />
      </PropertyRow>

      <PropertyRow label={t('editor.captionStyleControls.background')}>
        <div className="flex flex-1 min-w-0">
          <button
            type="button"
            onClick={() =>
              applyPatch({
                backgroundColor: hasBackground ? undefined : 'rgba(0, 0, 0, 0.55)',
              })
            }
            className={cn(
              'h-7 w-full rounded border text-xs transition-colors',
              hasBackground
                ? 'border-border/70 bg-secondary/60 text-foreground'
                : 'border-border hover:bg-secondary/40 text-muted-foreground',
            )}
          >
            {hasBackground
              ? t('editor.captionStyleControls.on')
              : t('editor.captionStyleControls.off')}
          </button>
        </div>
      </PropertyRow>

      {hasBackground && (
        <PropertyRow label={t('editor.captionStyleControls.padding')}>
          <SliderInput
            value={sampleTextPadding}
            onChange={(textPadding) => applyPatch({ textPadding })}
            onLiveChange={(textPadding) => previewStyle({ textPadding })}
            min={0}
            max={80}
            step={1}
            unit="px"
            className="flex-1 min-w-0"
          />
        </PropertyRow>
      )}
    </div>
  )
})
