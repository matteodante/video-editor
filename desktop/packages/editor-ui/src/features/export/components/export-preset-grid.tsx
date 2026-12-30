import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import type { PresetNumbers } from '@/studio/export/presets'
import type { ExportPresetChoice, ExportPresetId } from '../utils/export-options'

const CODEC_LABELS: Partial<Record<PresetNumbers['codec'], string>> = { h265: 'H.265', prores: 'ProRes' }

export type ExportPresetCategory = 'all' | 'web' | 'master' | 'alpha' | 'sequence'

const CATEGORY_ORDER: readonly ExportPresetCategory[] = ['all', 'web', 'master', 'alpha', 'sequence']

const CATEGORY_LABELS: Record<ExportPresetCategory, string> = {
  all: 'export.settings.categoryAll',
  web: 'export.settings.categoryWeb',
  master: 'export.settings.categoryMaster',
  alpha: 'export.settings.categoryAlpha',
  sequence: 'export.settings.categorySequence',
}

export function classifyExportPresetCategory(
  id: ExportPresetId,
): Exclude<ExportPresetCategory, 'all'> {
  switch (id) {
    case 'prores-4444-alpha':
    case 'webm-vp9-alpha':
      return 'alpha'
    case 'openexr-16f':
    case 'openexr-32f':
    case 'png-sequence-16':
      return 'sequence'
    case 'master-prores':
    case 'master-hevc-10bit':
    case 'dnxhr-hq':
    case 'dnxhr-hqx':
    case 'dnxhr-444':
      return 'master'
    default:
      return 'web'
  }
}

export interface ExportPresetGridProps {
  presets: readonly ExportPresetChoice[]
  activePresetId: ExportPresetId | null
  onApplyPreset: (preset: ExportPresetChoice) => void
  numbers?: PresetNumbers
  limitNote?: string
}

export function ExportPresetGrid({
  presets,
  activePresetId,
  onApplyPreset,
  numbers,
  limitNote,
}: ExportPresetGridProps) {
  const { t } = useTranslation()
  const [category, setCategory] = useState<ExportPresetCategory>('all')

  const social = activePresetId === 'instagram-reel' || activePresetId === 'tiktok' || activePresetId === 'youtube-shorts'

  const availableCategories = useMemo(() => {
    const present = new Set<Exclude<ExportPresetCategory, 'all'>>()
    for (const preset of presets) {
      present.add(classifyExportPresetCategory(preset.id))
    }
    if (present.size <= 1) return []
    return CATEGORY_ORDER.filter((cat) => cat === 'all' || present.has(cat))
  }, [presets])

  const effectiveCategory =
    availableCategories.length > 0 && availableCategories.includes(category) ? category : 'all'

  const visiblePresets = useMemo(
    () =>
      effectiveCategory === 'all'
        ? presets
        : presets.filter((preset) => classifyExportPresetCategory(preset.id) === effectiveCategory),
    [effectiveCategory, presets],
  )

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Label>{t('export.settings.presetLabel')}</Label>
          {activePresetId === null && (
            <span className="text-xs text-muted-foreground">{t('export.settings.presetCustom')}</span>
          )}
        </div>
        {availableCategories.length > 0 && (
          <div
            className="flex flex-wrap items-center gap-1"
            role="tablist"
            aria-label={t('export.settings.presetLabel')}
            data-testid="export-preset-categories"
          >
            {availableCategories.map((cat) => {
              const selected = effectiveCategory === cat
              const labelKey = CATEGORY_LABELS[cat]
              return (
                <button
                  key={cat}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  data-testid={`export-preset-category-${cat}`}
                  onClick={() => setCategory(cat)}
                  className={`rounded-full px-2 py-0.5 text-[11px] font-medium transition-colors ${
                    selected
                      ? 'bg-primary text-primary-foreground'
                      : 'bg-muted/40 text-muted-foreground hover:bg-muted hover:text-foreground'
                  }`}
                >
                  {t(labelKey)}
                </button>
              )
            })}
          </div>
        )}
      </div>
      <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,150px),1fr))] gap-1.5" data-testid="export-preset-grid">
        {visiblePresets.map((preset) => {
          const isActive = activePresetId === preset.id
          return (
            <button
              key={preset.id}
              type="button"
              onClick={() => onApplyPreset(preset)}
              aria-pressed={isActive}
              className={`min-w-0 whitespace-normal [overflow-wrap:anywhere] rounded-md border px-2 py-1.5 text-left text-xs font-medium transition-colors ${
                isActive
                  ? 'border-primary bg-primary/10 text-foreground'
                  : 'border-border bg-muted/20 text-muted-foreground hover:border-primary/50 hover:text-foreground'
              }`}
              title={t(preset.labelKey)}
            >
              {t(preset.labelKey)}
            </button>
          )
        })}
      </div>
      {numbers && (
        <p className="text-xs text-muted-foreground" data-testid="export-preset-numbers" aria-live="polite">
          <strong className="font-medium text-foreground">
            {numbers.width === numbers.height
              ? t('export.settings.outputSquare')
              : numbers.width > numbers.height
                ? t('export.settings.outputLandscape')
                : t('export.settings.outputPortrait')}
          </strong>
          {' · '}
          {t('export.settings.presetNumbers', {
            width: numbers.width,
            height: numbers.height,
            fps: Number(numbers.fps.toFixed(2)),
            codec: CODEC_LABELS[numbers.codec] ?? numbers.codec.toUpperCase(),
            bitrate: (numbers.bitrate / 1_000_000).toFixed(1),
            bitDepth: numbers.bitDepth,
          })}
        </p>
      )}
      {social && numbers && (
        <p className="text-xs leading-relaxed text-foreground" role="status">
          {t('export.settings.socialNoCrop')}
          {numbers.width * 16 !== numbers.height * 9 && (
            <> {t('export.settings.socialVertical', { edit: t('projects.card.editSettings') })}</>
          )}
        </p>
      )}
      {limitNote && <p className="text-xs text-muted-foreground">{limitNote}</p>}
    </div>
  )
}
