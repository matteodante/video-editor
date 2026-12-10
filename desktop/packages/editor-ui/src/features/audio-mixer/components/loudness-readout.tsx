import { memo, useRef } from 'react'
import type { AudioTelemetry } from '@editor/host-bridge'
import { latestMixerTelemetry, useMixerTelemetryListener } from '../hooks/mixer-telemetry'
import { formatLoudness } from '../model/mixer-model'

/** Readouts change at most this often (ms), so the digits stay legible. */
const REFRESH_MS = 100

export interface LoudnessField {
  key: string
  label: string
  title: string
  unit: string
  read: (telemetry: AudioTelemetry) => number | undefined
}

/** Rows of loudness values (LUFS, dB TP) that follow the telemetry without re-rendering. */
export const LoudnessReadout = memo(function LoudnessReadout({
  fields,
  className,
}: {
  fields: readonly LoudnessField[]
  className?: string
}) {
  const valueRefs = useRef<Record<string, HTMLSpanElement | null>>({})
  const lastWriteRef = useRef(0)

  useMixerTelemetryListener(({ telemetry, atMs }) => {
    if (telemetry.playing && atMs - lastWriteRef.current < REFRESH_MS) return
    lastWriteRef.current = atMs
    for (const field of fields) {
      const el = valueRefs.current[field.key]
      if (el) el.textContent = formatLoudness(field.read(telemetry))
    }
  })

  const latest = latestMixerTelemetry()?.telemetry

  return (
    <dl className={className}>
      {fields.map((field) => (
        <div key={field.key} className="flex items-baseline justify-between gap-1" title={field.title}>
          <dt className="text-muted-foreground/70">{field.label}</dt>
          <dd className="font-mono tabular-nums text-foreground/90">
            <span
              ref={(el) => {
                valueRefs.current[field.key] = el
                if (el && el.textContent === '') {
                  el.textContent = formatLoudness(latest && field.read(latest))
                }
              }}
            />
            <span className="ml-0.5 text-muted-foreground/60">{field.unit}</span>
          </dd>
        </div>
      ))}
    </dl>
  )
})
