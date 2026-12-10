import { memo, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import type { TimelineTrack } from '@/types/timeline'
import { useCompositionNavigationStore, useTimelineZoomContext } from '../deps/timeline'
import { buildLanePath } from '../model/lane-path'
import type { AutomationLane } from '../model/mixer-model'
import { useMixerStore } from '../stores/mixer-store'

/** The flat tail after the last keyframe runs this far (px); the row clips it. */
const TAIL_PX = 100_000

const LANE_COLOURS: Record<AutomationLane, string> = {
  volume: '#f5c542',
  pan: '#5fb8ff',
}

/** A track's volume and pan automation drawn over its row, frame-aligned; shown when its lane toggle is on. */
export const AutomationLaneOverlay = memo(function AutomationLaneOverlay({
  track,
}: {
  track: TimelineTrack
}) {
  const visible = useMixerStore((s) => !!s.visibleLanes[track.id])
  const onMainTimeline = useCompositionNavigationStore((s) => s.activeCompositionId === null)
  if (!visible || !onMainTimeline) return null
  return <LaneDrawing track={track} />
})

const LaneDrawing = memo(function LaneDrawing({ track }: { track: TimelineTrack }) {
  const { t } = useTranslation()
  const { frameToPixels } = useTimelineZoomContext()
  const volume = track.automation?.volume
  const pan = track.automation?.pan
  const height = track.height

  const lanes = useMemo(
    () =>
      (
        [
          ['volume', volume],
          ['pan', pan],
        ] as const
      ).flatMap(([lane, keyframes]) => {
        const path = keyframes ? buildLanePath(lane, keyframes, frameToPixels, height) : null
        return path ? [{ lane, path }] : []
      }),
    [frameToPixels, height, pan, volume],
  )

  if (lanes.length === 0) return null

  return (
    <div
      className="pointer-events-none absolute inset-0 z-[5] overflow-hidden"
      data-automation-lanes={track.id}
      aria-hidden="true"
    >
      <svg className="absolute inset-0 h-full w-full">
        {lanes.map(({ lane, path }) => (
          <g key={lane} stroke={LANE_COLOURS[lane]} strokeWidth={1.5} fill="none">
            <line
              x1={0}
              x2={path.firstX}
              y1={path.firstY}
              y2={path.firstY}
              strokeOpacity={0.5}
              strokeDasharray="3 3"
            />
            <polyline points={path.points} strokeLinejoin="round" />
            <line
              x1={path.lastX}
              x2={path.lastX + TAIL_PX}
              y1={path.lastY}
              y2={path.lastY}
              strokeOpacity={0.5}
              strokeDasharray="3 3"
            />
          </g>
        ))}
      </svg>
      <div className="absolute left-1 top-0.5 flex gap-1.5 text-[9px] font-medium leading-none">
        {lanes.map(({ lane }) => (
          <span key={lane} style={{ color: LANE_COLOURS[lane] }}>
            {lane === 'volume' ? t('audioMixer.automation.volumeLane') : t('audioMixer.automation.panLane')}
          </span>
        ))}
      </div>
    </div>
  )
})
