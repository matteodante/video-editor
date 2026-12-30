import { useMemo, useCallback, useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Trash2, X } from 'lucide-react'
import {
  removeMarker,
  updateMarker,
  useMarkersStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { useSelectionStore } from '@/shared/state/selection'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { getMarkerOrdinals } from '@/shared/timeline/marker-names'
import { PropertyRow, NumberInput, ColorPicker } from '../components'

const DEFAULT_MARKER_COLOR = '#3B82F6'

const MARKER_PRESET_COLORS = [
  '#3B82F6',
  '#EF4444',
  '#22C55E',
  '#F59E0B',
  '#A855F7',
  '#06B6D4',
]

export function InlineMarkerEditor({ markerId, onClose }: { markerId: string; onClose: () => void }) {
  const { t } = useTranslation()
  const clearSelection = useSelectionStore((s) => s.clearSelection)
  const markers = useMarkersStore((s) => s.markers)
  const fps = useTimelineSettingsStore((s) => s.fps)
  const cardRef = useRef<HTMLDivElement>(null)

  const selectedMarker = useMemo(
    () => markers.find((m) => m.id === markerId),
    [markers, markerId],
  )

  const defaultName = useMemo(() => {
    const ordinal = getMarkerOrdinals(markers).get(markerId)
    return ordinal === undefined ? '' : t('timeline.markerName', { index: ordinal })
  }, [markers, markerId, t])

  useEffect(() => {
    cardRef.current?.scrollIntoView?.({ block: 'nearest' })
  }, [markerId, selectedMarker?.frame])

  const handleFrameChange = useCallback(
    (frame: number) => {
      updateMarker(markerId, { frame: Math.max(0, Math.round(frame)) })
    },
    [markerId],
  )

  const handleLabelChange = useCallback(
    (e: React.ChangeEvent<HTMLInputElement>) => {
      updateMarker(markerId, { label: e.target.value || undefined })
    },
    [markerId],
  )

  const handleColorChange = useCallback(
    (color: string) => {
      updateMarker(markerId, { color })
    },
    [markerId],
  )

  const handleDelete = useCallback(() => {
    removeMarker(markerId)
    clearSelection()
  }, [markerId, clearSelection])

  const handleResetColor = useCallback(() => {
    if (selectedMarker && selectedMarker.color !== DEFAULT_MARKER_COLOR) {
      updateMarker(markerId, { color: DEFAULT_MARKER_COLOR })
    }
  }, [markerId, selectedMarker])

  if (!selectedMarker) return null

  return (
    <div
      ref={cardRef}
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || event.defaultPrevented || !event.currentTarget.contains(event.target as Node)) return
        if ((event.target as HTMLElement).closest('input, textarea, [contenteditable]')) return
        event.stopPropagation()
        event.preventDefault()
        onClose()
      }}
      data-testid="inline-marker-editor"
      className="mt-1 mb-1.5 rounded-md border border-border/70 bg-secondary/25 p-2 space-y-1"
    >
      <div className="flex items-center justify-between gap-2 pb-1 mb-1 border-b border-border/50">
        <span className="text-[11px] font-medium text-foreground truncate">
          {t('editor.markerPanel.title')}
        </span>
        <div className="flex items-center gap-0.5 shrink-0">
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="h-5 w-5 text-muted-foreground hover:text-destructive"
            onClick={handleDelete}
            title={t('editor.markerPanel.deleteMarker')}
            aria-label={t('editor.markerPanel.deleteMarker')}
            data-testid="inline-marker-delete"
          >
            <Trash2 className="w-3 h-3" />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="h-5 w-5 text-muted-foreground hover:text-foreground"
            onClick={onClose}
            title={t('common.close')}
            aria-label={t('common.close')}
            data-testid="inline-marker-close"
          >
            <X className="w-3 h-3" />
          </Button>
        </div>
      </div>

      {/* Frame position */}
      <PropertyRow label={t('editor.markerPanel.frame')}>
        <NumberInput
          value={selectedMarker.frame}
          onChange={handleFrameChange}
          min={0}
          step={1}
          unit="fr"
          className="flex-1 min-w-0"
        />
      </PropertyRow>

      {/* Timecode (read-only) */}
      <PropertyRow label={t('editor.markerPanel.time')}>
        <span className="text-xs font-mono tabular-nums text-muted-foreground">
          {formatTimecodeCompact(selectedMarker.frame, fps)}
        </span>
      </PropertyRow>

      {/* Label */}
      <PropertyRow label={t('editor.markerPanel.label')}>
        <Input
          value={selectedMarker.label || ''}
          onChange={handleLabelChange}
          placeholder={defaultName}
          className="h-7 text-xs flex-1 min-w-0"
        />
      </PropertyRow>

      {/* Color */}
      <ColorPicker
        label={t('editor.markerPanel.color')}
        color={selectedMarker.color}
        onChange={handleColorChange}
        onReset={handleResetColor}
        defaultColor={DEFAULT_MARKER_COLOR}
        presets={MARKER_PRESET_COLORS}
      />
    </div>
  )
}
