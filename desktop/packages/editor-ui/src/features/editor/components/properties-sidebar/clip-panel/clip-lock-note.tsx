import { useTranslation } from 'react-i18next'
import { Lock } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { updateTracks } from '@/features/editor/deps/timeline-store'
import type { TimelineTrack } from '@/types/timeline'

/** Says which locked tracks keep the selected clips from being changed, and unlocks them. */
export function ClipLockNote({ locks }: { locks: readonly TimelineTrack[] }) {
  const { t } = useTranslation()
  return (
    <div
      role="status"
      data-testid="clip-locked-note"
      className="mt-2 flex items-center gap-2 rounded border border-border bg-secondary/60 px-2 py-1.5 text-xs text-muted-foreground"
    >
      <Lock aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
      <span className="min-w-0 flex-1 break-words">
        {t('editor.clipLock.note', { tracks: locks.map((track) => track.name).join(', ') })}
      </span>
      <Button
        type="button"
        variant="secondary"
        size="sm"
        className="h-6 shrink-0 px-2 text-xs"
        data-testid="clip-unlock-track"
        onClick={() => updateTracks(new Set(locks.map((track) => track.id)), { locked: false })}
      >
        {t('editor.clipLock.unlock')}
      </Button>
    </div>
  )
}
