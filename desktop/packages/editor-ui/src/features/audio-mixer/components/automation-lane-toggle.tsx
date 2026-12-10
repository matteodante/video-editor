import { memo, type CSSProperties } from 'react'
import { useTranslation } from 'react-i18next'
import { Spline } from 'lucide-react'
import { Button } from '@/components/ui/button'
import type { TimelineTrack } from '@/types/timeline'
import { useCompositionNavigationStore } from '../deps/timeline'
import { hasLane } from '../model/mixer-model'
import { useMixerStore } from '../stores/mixer-store'

/** The track header button that shows or hides the track's automation lanes; only on tracks that have one. */
export const AutomationLaneToggle = memo(function AutomationLaneToggle({
  track,
  style,
}: {
  track: TimelineTrack
  style?: CSSProperties
}) {
  const { t } = useTranslation()
  const visible = useMixerStore((s) => !!s.visibleLanes[track.id])
  const onMainTimeline = useCompositionNavigationStore((s) => s.activeCompositionId === null)
  if (!onMainTimeline || (!hasLane(track, 'volume') && !hasLane(track, 'pan'))) return null
  const label = visible ? t('audioMixer.automation.hideLane') : t('audioMixer.automation.showLane')

  return (
    <Button
      variant="ghost"
      size="icon"
      className="rounded hover:bg-secondary"
      style={style}
      onClick={(e) => {
        e.stopPropagation()
        useMixerStore.getState().toggleLane(track.id)
      }}
      onMouseDown={(e) => e.stopPropagation()}
      aria-pressed={visible}
      aria-label={label}
      data-tooltip={label}
    >
      <Spline className={`w-3 h-3 ${visible ? 'text-amber-400' : 'opacity-70'}`} />
    </Button>
  )
})
