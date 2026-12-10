import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useSelectionStore } from '@/shared/state/selection'
import {
  refusedItemId,
  useItemsStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'

/**
 * Says, until dismissed, that the engine refused to open the project: its own reason, the clip it
 * names, what does not work without it and how to get it back. It goes once the session opens; a
 * new reason shows it again.
 */
export function SessionRefusalNotice() {
  const { t } = useTranslation()
  const reason = useSessionStore((s) => s.sessionRefusal)
  const [dismissed, setDismissed] = useState<string | null>(null)
  const itemId = reason ? refusedItemId(reason) : null
  const itemLabel = useItemsStore((s) => (itemId ? (s.itemById[itemId]?.label ?? null) : null))
  const itemExists = useItemsStore((s) => (itemId ? s.itemById[itemId] !== undefined : false))

  if (reason === null || reason === dismissed) return null

  return (
    <div
      role="alert"
      data-testid="session-refusal-notice"
      className="flex shrink-0 items-start gap-3 border-b border-amber-500/40 bg-amber-500/10 px-4 py-2 text-xs text-amber-100"
    >
      <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" aria-hidden />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="font-semibold text-amber-50">{t('sessionRefusal.notice.title')}</p>
        <p data-testid="session-refusal-reason">
          {itemLabel
            ? t('sessionRefusal.notice.reasonWithClip', { reason, clip: itemLabel })
            : t('sessionRefusal.notice.reason', { reason })}
        </p>
        <p>{t('sessionRefusal.notice.unavailable')}</p>
        <p>{t('sessionRefusal.notice.help')}</p>
      </div>
      {itemExists && itemId && (
        <Button
          variant="outline"
          size="sm"
          className="h-7 shrink-0 border-amber-500/50 bg-transparent text-amber-50 hover:bg-amber-500/20"
          onClick={() => useSelectionStore.getState().selectItems([itemId])}
        >
          {t('sessionRefusal.notice.selectClip')}
        </Button>
      )}
      <Button
        variant="ghost"
        size="icon"
        className="h-7 w-7 shrink-0 text-amber-100 hover:bg-amber-500/20"
        aria-label={t('sessionRefusal.notice.dismiss')}
        onClick={() => setDismissed(reason)}
      >
        <X className="h-4 w-4" />
      </Button>
    </div>
  )
}
