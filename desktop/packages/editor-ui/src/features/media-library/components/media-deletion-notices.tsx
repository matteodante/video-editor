import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { CloudSun } from 'lucide-react'
import { findSkyScopesUsingMedia } from '@/features/media-library/deps/timeline-stores'
import { SubclipDeletionNotice } from '@/studio/subclips/library/subclip-deletion-notice'

/** What else changes in the project when these library files are deleted. */
export function MediaDeletionNotices({ mediaIds }: { mediaIds: readonly string[] }) {
  const { t } = useTranslation()
  const usedAsSky = useMemo(() => findSkyScopesUsingMedia(mediaIds).length > 0, [mediaIds])

  return (
    <>
      <SubclipDeletionNotice mediaIds={mediaIds} />
      {usedAsSky ? (
        <div className="flex items-start gap-2 p-3 bg-yellow-500/10 border border-yellow-500/30 rounded-md">
          <CloudSun className="w-4 h-4 text-yellow-500 flex-shrink-0 mt-0.5" />
          <p className="text-sm text-yellow-600 dark:text-yellow-400" data-testid="sky-deletion-notice">
            {t('media.deleteDialog.skyReset')}
          </p>
        </div>
      ) : null}
    </>
  )
}
