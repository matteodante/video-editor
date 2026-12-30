import { memo, useEffect, useRef } from 'react'
import { useMixerTelemetryListener } from '../hooks/mixer-telemetry'
import { levelToMeterFraction } from '../model/mixer-model'

/** Seconds a peak marker holds before it falls, and how fast (meter fractions per second) it falls. */
const PEAK_HOLD_SECONDS = 1.5
const PEAK_FALL_PER_SECOND = 0.4
/** How fast (fractions per second) the bar falls when the level drops; it rises at once. */
const BAR_FALL_PER_SECOND = 1.6

const SEGMENTS =
  'repeating-linear-gradient(to top, black 0px, black 3px, transparent 3px, transparent 4px)'

export function peakHoldBottom(fraction: number): string {
  return `max(0px, calc(${fraction * 100}% - 2px))`
}

interface Channel {
  target: number
  bar: number
  peak: number
  heldFor: number
}

const freshChannel = (): Channel => ({ target: 0, bar: 0, peak: 0, heldFor: 0 })

/** A stereo peak meter (-60..0 dBFS) with peak hold, for one strip or (no `stripId`) the master. */
export const PeakMeter = memo(function PeakMeter({
  stripId,
  className = 'w-[14px]',
}: {
  stripId?: string
  className?: string
}) {
  const barRefs = [useRef<HTMLDivElement | null>(null), useRef<HTMLDivElement | null>(null)]
  const peakRefs = [useRef<HTMLDivElement | null>(null), useRef<HTMLDivElement | null>(null)]
  const channelsRef = useRef<[Channel, Channel]>([freshChannel(), freshChannel()])
  const frameRef = useRef<number | null>(null)
  const lastTickRef = useRef(0)

  const tick = (time: number) => {
    const dt = lastTickRef.current ? Math.min(0.1, (time - lastTickRef.current) / 1000) : 0
    lastTickRef.current = time
    let moving = false
    channelsRef.current.forEach((ch, i) => {
      ch.bar = ch.target >= ch.bar ? ch.target : Math.max(ch.target, ch.bar - BAR_FALL_PER_SECOND * dt)
      if (ch.bar >= ch.peak) {
        ch.peak = ch.bar
        ch.heldFor = 0
      } else if ((ch.heldFor += dt) > PEAK_HOLD_SECONDS) {
        ch.peak = Math.max(ch.bar, ch.peak - PEAK_FALL_PER_SECOND * dt)
      }
      const bar = barRefs[i]?.current
      const peak = peakRefs[i]?.current
      if (bar) bar.style.transform = `scaleY(${ch.bar})`
      if (peak) peak.style.bottom = peakHoldBottom(ch.peak)
      if (ch.bar > 0.001 || ch.peak > 0.001) moving = true
    })
    if (moving) {
      frameRef.current = requestAnimationFrame(tick)
    } else {
      frameRef.current = null
      lastTickRef.current = 0
    }
  }

  const ensureTicking = () => {
    if (frameRef.current === null) frameRef.current = requestAnimationFrame(tick)
  }

  useMixerTelemetryListener(({ telemetry }) => {
    const source = stripId ? telemetry.strips.find((strip) => strip.id === stripId) : telemetry
    const live = telemetry.playing ? source : undefined
    channelsRef.current[0].target = live ? levelToMeterFraction(live.peakL) : 0
    channelsRef.current[1].target = live ? levelToMeterFraction(live.peakR) : 0
    ensureTicking()
  })

  useEffect(
    () => () => {
      if (frameRef.current !== null) cancelAnimationFrame(frameRef.current)
    },
    [],
  )

  return (
    <div className={`flex shrink-0 gap-[2px] ${className}`} aria-hidden="true">
      {[0, 1].map((i) => (
        <div key={i} className="relative flex-1 overflow-hidden rounded-[2px] bg-[#08090b]">
          <div
            className="absolute inset-0"
            style={{ maskImage: SEGMENTS, WebkitMaskImage: SEGMENTS }}
          >
            <div
              ref={barRefs[i]}
              className="absolute inset-0 origin-bottom bg-gradient-to-t from-[#1be255] via-[#f5e146] to-[#ff6633]"
              style={{ transform: 'scaleY(0)', willChange: 'transform' }}
            />
          </div>
          <div
            ref={peakRefs[i]}
            className="absolute inset-x-0 h-[2px] bg-white/85"
            style={{ bottom: '0%' }}
          />
        </div>
      ))}
    </div>
  )
})
