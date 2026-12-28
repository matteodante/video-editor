import { useTranslation } from 'react-i18next'
import { AlertTriangle } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useSelectionStore } from '@/shared/state/selection'
import { refusedItemId, useItemsStore, useSessionStore } from '@/features/preview/deps/timeline-store'

/**
 * Overlay rendered inside the Program Monitor when the engine refused to open the project,
 * explaining why there is no picture and offering to select the offending clip.
 */
export function ProgramMonitorRefusalOverlay() {
  const { t } = useTranslation()
  const reason = useSessionStore((s) => s.sessionRefusal)
  const itemId = reason ? refusedItemId(reason) : null
  const itemLabel = useItemsStore((s) => (itemId ? (s.itemById[itemId]?.label ?? null) : null))
  const itemExists = useItemsStore((s) => (itemId ? s.itemById[itemId] !== undefined : false))

  if (reason === null) return null

  return (
    <div
      role="alert"
      data-testid="program-monitor-refusal"
      onClick={(e) => e.stopPropagation()}
      className="absolute inset-0 z-30 flex items-center justify-center bg-black/85 p-4 text-center"
    >
      <div className="flex max-w-md flex-col items-center gap-2 rounded-lg border border-amber-500/40 bg-background/95 px-5 py-4 text-xs text-amber-100 shadow-xl">
        <AlertTriangle className="h-6 w-6 text-amber-400" aria-hidden />
        <p className="text-sm font-semibold text-amber-50">{t('sessionRefusal.notice.title')}</p>
        <p className="text-amber-100/90" data-testid="program-monitor-refusal-reason">
          {itemLabel
            ? t('sessionRefusal.notice.reasonWithClip', { reason, clip: itemLabel })
            : t('sessionRefusal.notice.reason', { reason })}
        </p>
        <p className="text-muted-foreground">{t('sessionRefusal.notice.help')}</p>
        {itemExists && itemId && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="mt-1 h-7 border-amber-500/50 bg-transparent text-amber-50 hover:bg-amber-500/20"
            onClick={() => useSelectionStore.getState().selectItems([itemId])}
          >
            {t('sessionRefusal.notice.selectClip')}
          </Button>
        )}
      </div>
    </div>
  )
}
