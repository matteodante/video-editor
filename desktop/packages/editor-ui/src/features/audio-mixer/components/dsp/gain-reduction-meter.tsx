import { memo, useEffect, useRef } from 'react'
import { useMixerTelemetryListener } from '../../hooks/mixer-telemetry'
import { gainReductionToFraction, readStripGainReductionDb } from '../../model/dsp-model'

const FALL_DB_PER_SECOND = 28

/**
 * Live compressor/limiter gain-reduction meter driven by audio telemetry via DOM refs
 * (zero React re-renders during playback).
 */
export const GainReductionMeter = memo(function GainReductionMeter({
  stripId,
  compact = false,
}: {
  stripId: string
  compact?: boolean
}) {
  const barRef = useRef<HTMLDivElement | null>(null)
  const textRef = useRef<HTMLSpanElement | null>(null)
  const stateRef = useRef({ target: 0, shown: 0 })
  const rafRef = useRef<number | null>(null)
  const lastTimeRef = useRef(0)

  const tick = (time: number) => {
    const dt = lastTimeRef.current ? Math.min(0.1, (time - lastTimeRef.current) / 1000) : 0
    lastTimeRef.current = time
    const s = stateRef.current
    s.shown = s.target >= s.shown ? s.target : Math.max(s.target, s.shown - FALL_DB_PER_SECOND * dt)

    const frac = gainReductionToFraction(s.shown)
    if (barRef.current) {
      barRef.current.style.transform = `scaleX(${frac})`
    }
    if (textRef.current) {
      textRef.current.textContent = s.shown > 0.05 ? `-${s.shown.toFixed(1)} dB` : '0.0 dB'
    }
    if (s.shown > 0.02) {
      rafRef.current = requestAnimationFrame(tick)
    } else {
      rafRef.current = null
      lastTimeRef.current = 0
    }
  }

  useMixerTelemetryListener(({ telemetry }) => {
    stateRef.current.target = readStripGainReductionDb(telemetry, stripId)
    if (rafRef.current === null) {
      rafRef.current = requestAnimationFrame(tick)
    }
  })

  useEffect(
    () => () => {
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current)
    },
    [],
  )

  if (compact) {
    return (
      <div
        className="h-1.5 w-full overflow-hidden rounded-[2px] bg-[#08090b]"
        aria-hidden="true"
        data-dsp-gr-compact={stripId}
      >
        <div
          ref={barRef}
          className="h-full origin-right bg-gradient-to-l from-amber-500 to-orange-500"
          style={{ transform: 'scaleX(0)', willChange: 'transform' }}
        />
      </div>
    )
  }

  return (
    <div className="flex items-center gap-2" data-dsp-gr-meter={stripId}>
      <div className="h-2 flex-1 overflow-hidden rounded-[2px] bg-[#08090b]">
        <div
          ref={barRef}
          className="h-full origin-right bg-gradient-to-l from-amber-400 via-orange-500 to-red-500"
          style={{ transform: 'scaleX(0)', willChange: 'transform' }}
        />
      </div>
      <span
        ref={textRef}
        className="w-12 text-right font-mono text-[10px] tabular-nums text-amber-400"
      >
        0.0 dB
      </span>
    </div>
  )
})
