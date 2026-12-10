import { useEffect, useRef } from 'react'
import type { AudioTelemetry } from '@editor/host-bridge'
import { subscribeNativeAudioTelemetry } from '@/shared/state/playback/store'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useMixerStore } from '../stores/mixer-store'
import type { AudioClockSample } from '../model/touch-pass'

/** One telemetry reading and the wall time (ms since the epoch) it arrived. */
export interface MixerTelemetrySample {
  telemetry: AudioTelemetry
  atMs: number
}

type Listener = (sample: MixerTelemetrySample) => void

const listeners = new Set<Listener>()
let latest: MixerTelemetrySample | null = null

/** Wall time in the clock of `MixerTelemetrySample.atMs`. */
export function nowMs(): number {
  return performance.timeOrigin + performance.now()
}

function broadcast(sample: MixerTelemetrySample): void {
  latest = sample
  for (const listener of [...listeners]) listener(sample)
}

export function latestMixerTelemetry(): MixerTelemetrySample | null {
  return latest
}

export function clockSample(sample: MixerTelemetrySample): AudioClockSample {
  return {
    timeSeconds: sample.telemetry.timeSeconds,
    playing: sample.telemetry.playing,
    atMs: sample.atMs,
  }
}

/** Polls the engine's audio telemetry (~30 Hz) while `active` and fans it out to the mixer's controls. */
export function useMixerTelemetryFeed(active: boolean): void {
  useEffect(() => {
    const audio = getHostBridge()?.audio
    if (!active || !audio) return
    const unsubscribe = subscribeNativeAudioTelemetry(
      audio,
      (telemetry, atAbs) => {
        if (telemetry.strips.length > 0) {
          useMixerStore.getState().setSignalOrder(telemetry.strips.map((strip) => strip.id))
        }
        broadcast({ telemetry, atMs: atAbs })
      },
      33,
    )
    return () => {
      unsubscribe()
      // Polling stops with playback: the controls and meters hear it stop instead of freezing lit.
      if (latest?.telemetry.playing) broadcast({ telemetry: { ...latest.telemetry, playing: false }, atMs: nowMs() })
    }
  }, [active])
}

/** Calls `listener` with every telemetry reading while mounted; it reads DOM refs, not React state. */
export function useMixerTelemetryListener(listener: Listener): void {
  const ref = useRef(listener)
  ref.current = listener
  useEffect(() => {
    const forward: Listener = (sample) => ref.current(sample)
    listeners.add(forward)
    return () => {
      listeners.delete(forward)
    }
  }, [])
}
