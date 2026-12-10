import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Layers } from 'lucide-react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { TRACK_MATTE_MODES, type TrackMatteMode } from '@/types/masks'
import type { TimelineItem } from '@/types/timeline'
import { NO_LAYER_VALUE } from '@/features/editor/deps/effects-contract'
import { useItemsStore } from '@/features/editor/deps/timeline-store'
import { PropertyRow, PropertySection } from '../properties-sidebar/components'
import {
  getMattedTargets,
  getSharedTrackMatteLayer,
  getSharedTrackMatteMode,
  getTrackMatteLayerOptions,
  isTrackMatteLayer,
  setTrackMatteLayer,
  setTrackMatteMode,
} from './track-matte'

/**
 * Track Matte for the selected visual non-mask layers: the matte layer of the same timeline or
 * composition (or None), and how the layer shows through it.
 */
export function TrackMatteSection({ items }: { items: TimelineItem[] }) {
  const { t } = useTranslation()
  const scopeItems = useItemsStore((state) => state.items)
  const targets = useMemo(() => items.filter(isTrackMatteLayer), [items])
  const options = useMemo(() => getTrackMatteLayerOptions(scopeItems, targets), [scopeItems, targets])

  if (targets.length === 0) return null

  const layer = getSharedTrackMatteLayer(targets, options)
  const matted = getMattedTargets(targets, options)
  const mode = getSharedTrackMatteMode(matted)

  return (
    <PropertySection title={t('masks.trackMatte.title')} icon={Layers} defaultOpen={true}>
      <PropertyRow label={t('masks.trackMatte.layer')}>
        <Select
          value={layer}
          onValueChange={(value) => setTrackMatteLayer(targets, value === NO_LAYER_VALUE ? null : value)}
        >
          <SelectTrigger className="h-7 text-xs flex-1 min-w-0" data-testid="track-matte-layer-select">
            <SelectValue placeholder={t('editor.shapeSection.mixed')} />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NO_LAYER_VALUE} className="text-xs">
              {t('masks.trackMatte.none')}
            </SelectItem>
            {options.map((option) => (
              <SelectItem key={option.value} value={option.value} className="text-xs">
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </PropertyRow>

      {matted.length > 0 && (
        <>
          <PropertyRow label={t('masks.trackMatte.mode')}>
            <Select
              value={mode}
              onValueChange={(value) => setTrackMatteMode(matted, value as TrackMatteMode)}
            >
              <SelectTrigger className="h-7 text-xs flex-1 min-w-0" data-testid="track-matte-mode-select">
                <SelectValue placeholder={t('editor.shapeSection.mixed')} />
              </SelectTrigger>
              <SelectContent>
                {TRACK_MATTE_MODES.map((value) => (
                  <SelectItem key={value} value={value} className="text-xs">
                    {t(`masks.trackMatte.modes.${value}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </PropertyRow>
          {mode && (
            <p className="px-1 text-[11px] leading-snug text-muted-foreground" data-testid="track-matte-hint">
              {t(`masks.trackMatte.hints.${mode}`)}
            </p>
          )}
        </>
      )}
    </PropertySection>
  )
}
