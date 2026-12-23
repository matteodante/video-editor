import { useTranslation } from 'react-i18next'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'

interface OverlapMenuProps {
  x: number
  y: number
  items: readonly TimelineItem[]
  tracks: readonly TimelineTrack[]
  onSelect: (itemId: string) => void
}

/** The layers under the pointer, to pick one that another covers. */
export function OverlapMenu({ x, y, items, tracks, onSelect }: OverlapMenuProps) {
  const { t } = useTranslation()
  return (
    <div
      data-testid="preview-overlap-menu"
      className="fixed z-[9999] min-w-[160px] rounded-md border border-border bg-popover py-1 shadow-lg"
      style={{ left: x, top: y }}
      onClick={(e) => e.stopPropagation()}
    >
      <div className="mb-1 border-b border-border px-2 py-1.5 text-xs text-muted-foreground">
        {t('preview.stage.selectLayer')}
      </div>
      {items.map((item) => (
        <button
          key={item.id}
          className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm hover:bg-accent hover:text-accent-foreground"
          onClick={() => onSelect(item.id)}
        >
          <span className="text-xs text-muted-foreground">
            {tracks.find((track) => track.id === item.trackId)?.name ?? item.type}
          </span>
          <span className="truncate">{item.label || item.type}</span>
        </button>
      ))}
    </div>
  )
}
