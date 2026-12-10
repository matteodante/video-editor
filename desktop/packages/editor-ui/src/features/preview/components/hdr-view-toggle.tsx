import { useSyncExternalStore, type CSSProperties } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { usePlaybackStore } from '@/shared/state/playback'
import { useHdrCapabilities } from '../deps/settings'

const HIGH_DYNAMIC_RANGE = '(dynamic-range: high)'

function dynamicRangeQuery(): MediaQueryList | undefined {
  return typeof window === 'undefined' ? undefined : window.matchMedia?.(HIGH_DYNAMIC_RANGE)
}

function displayHasHeadroom(): boolean {
  return dynamicRangeQuery()?.matches === true
}

/** Calls `onChange` whenever the display gains or loses HDR headroom, as when the window moves to another screen. */
export function subscribeDisplayHeadroom(onChange: () => void): () => void {
  const query = dynamicRangeQuery()
  query?.addEventListener('change', onChange)
  return () => query?.removeEventListener('change', onChange)
}

interface HdrViewToggleProps {
  buttonStyle?: CSSProperties
}

/**
 * Switches the viewer between the project's SDR and HDR views; present only when the project's
 * config has a Rec.2100 PQ display. `data-headroom` reports the display; on a display without
 * HDR headroom the HDR view is tinted amber and its tooltip says values above SDR white clip.
 */
export function HdrViewToggle({ buttonStyle }: HdrViewToggleProps) {
  const { t } = useTranslation()
  const { pq } = useHdrCapabilities()
  const hdrView = usePlaybackStore((s) => s.hdrView)
  const toggleHdrView = usePlaybackStore((s) => s.toggleHdrView)
  const headroom = useSyncExternalStore(subscribeDisplayHeadroom, displayHasHeadroom, displayHasHeadroom)
  if (!pq) return null

  const action = hdrView ? t('colorManagement.viewer.showSdr') : t('colorManagement.viewer.showHdr')
  const clipped = hdrView && !headroom
  return (
    <Button
      variant="ghost"
      size="icon"
      style={buttonStyle}
      className={`flex-shrink-0 ${
        clipped
          ? 'text-amber-400 hover:text-amber-300 hover:bg-amber-500/10'
          : hdrView
            ? 'text-green-500 hover:text-green-400 hover:bg-green-500/10'
            : 'text-muted-foreground hover:text-foreground'
      }`}
      onClick={toggleHdrView}
      data-testid="hdr-view-toggle"
      data-headroom={headroom ? 'high' : 'none'}
      data-tooltip={clipped ? t('colorManagement.viewer.noHeadroom') : action}
      aria-label={action}
      aria-pressed={hdrView}
    >
      <span className="rounded-[3px] border border-current px-0.5 text-[9px] font-semibold leading-3">
        {t('colorManagement.viewer.hdr')}
      </span>
    </Button>
  )
}
