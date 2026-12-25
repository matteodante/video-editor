import { memo } from 'react'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { MINI_TIMELINE_RULER_HEIGHT } from './constants'

const RULER_RATIOS = [0, 0.25, 0.5, 0.75, 1] as const

export const MiniTimelineRuler = memo(function MiniTimelineRuler({
  labelWidth,
  maxFrame,
  fps,
  height = MINI_TIMELINE_RULER_HEIGHT,
  formatTime = formatTimecodeCompact,
}: {
  labelWidth: number
  maxFrame: number
  fps: number
  height?: number
  formatTime?: (frame: number, fps: number) => string
}) {
  return (
    <div className="relative border-b border-black/40" style={{ height }}>
      <div className="absolute inset-y-0 right-0" style={{ left: labelWidth }}>
        {RULER_RATIOS.map((ratio) => {
          const isEnd = ratio === 1
          return (
            <div
              key={ratio}
              className={
                isEnd
                  ? 'absolute top-0 right-0 h-full whitespace-nowrap border-r border-zinc-500/45 pr-1 pt-0.5 font-mono text-[10px] tabular-nums text-zinc-500'
                  : 'absolute top-0 h-full whitespace-nowrap border-l border-zinc-500/45 pl-1 pt-0.5 font-mono text-[10px] tabular-nums text-zinc-500'
              }
              style={isEnd ? undefined : { left: `${ratio * 100}%` }}
            >
              {formatTime(Math.round(ratio * maxFrame), fps)}
            </div>
          )
        })}
      </div>
    </div>
  )
})
