import { useCallback, useEffect, useRef } from 'react'
import { commitStripValue, commitTouchPass, releaseStripLive, setStripLive } from '../mixer-commands'
import {
  controlMode,
  playedValue,
  stripTelemetryById,
  type AutomationLane,
  type AutomationMode,
  type ControlMode,
} from '../model/mixer-model'
import { TouchPass } from '../model/touch-pass'
import {
  clockSample,
  latestMixerTelemetry,
  nowMs,
  useMixerTelemetryListener,
  type MixerTelemetrySample,
} from './mixer-telemetry'

interface Gesture {
  value: number
  touch: boolean
  pass: TouchPass | null
}

export interface LaneControl {
  mode: ControlMode
  /** The value to draw on render; telemetry and drags move the control through `display` in between. */
  displayValue: number
  begin: (value: number) => void
  move: (value: number) => void
  end: () => void
  /** Sets the static value at once (double-click, keyboard); only in `free` mode. */
  commit: (value: number) => void
}

/**
 * One fader or pan control of a strip. In `free` mode a drag plays live and commits the static value on
 * release; in `touch` mode it plays live and writes a touch pass stamped from the audio clock; in `lane`
 * mode the lane drives it and it follows what the strip played.
 */
export function useLaneControl(params: {
  stripId: string
  lane: AutomationLane
  committed: number
  hasLane: boolean
  automationMode: AutomationMode
  playing: boolean
  fps: number
  display: (value: number) => void
}): LaneControl {
  const { stripId, lane, committed, hasLane, automationMode, playing, fps, display } = params
  const mode = controlMode({ hasLane, automationMode, playing })
  const follows = mode !== 'free'

  const gestureRef = useRef<Gesture | null>(null)
  const pendingRef = useRef<number | null>(null)
  /** The value the last commit applied, until the store's `committed` catches up with it. */
  const appliedRef = useRef<number | null>(null)
  const lastPlayedRef = useRef<number | null>(null)
  const liveFrameRef = useRef<number | null>(null)
  const stateRef = useRef({ stripId, lane, fps, display, committed, follows })
  stateRef.current = { stripId, lane, fps, display, committed, follows }

  useEffect(() => {
    appliedRef.current = null
  }, [committed])

  /** What the strip's static value is or is about to be. */
  const staticValue = useCallback(
    () => pendingRef.current ?? appliedRef.current ?? stateRef.current.committed,
    [],
  )

  const restingValue = useCallback(() => {
    const s = stateRef.current
    return pendingRef.current ?? (s.follows ? (lastPlayedRef.current ?? s.committed) : s.committed)
  }, [])

  const startPass = useCallback((sample: MixerTelemetrySample, value: number) => {
    const pass = new TouchPass(clockSample(sample), stateRef.current.fps)
    pass.stamp(value, nowMs())
    return pass
  }, [])

  const commitPass = useCallback((pass: TouchPass | null) => {
    const { stripId: id, lane: l } = stateRef.current
    return pass ? commitTouchPass(id, l, pass.points) : Promise.resolve(false)
  }, [])

  const applyStatic = useCallback(
    (value: number) => {
      const { stripId: id, lane: l } = stateRef.current
      pendingRef.current = value
      return commitStripValue(id, l, value).then((applied) => {
        pendingRef.current = null
        if (applied) appliedRef.current = value
        else stateRef.current.display(restingValue())
      })
    },
    [restingValue],
  )

  const finish = useCallback(() => {
    const gesture = gestureRef.current
    if (!gesture) return
    gestureRef.current = null
    if (liveFrameRef.current !== null) {
      cancelAnimationFrame(liveFrameRef.current)
      liveFrameRef.current = null
    }
    const { stripId: id, lane: l } = stateRef.current
    if (gesture.touch) {
      gesture.pass?.stamp(gesture.value, nowMs())
      void commitPass(gesture.pass).finally(() => releaseStripLive(id))
      return
    }
    if (gesture.value === staticValue()) {
      releaseStripLive(id)
      return
    }
    setStripLive(id, l, gesture.value)
    void applyStatic(gesture.value).then(() => releaseStripLive(id))
  }, [applyStatic, commitPass, staticValue])

  useMixerTelemetryListener((sample) => {
    const gesture = gestureRef.current
    if (gesture?.touch) {
      if (!sample.telemetry.playing) {
        finish()
        return
      }
      if (!gesture.pass) {
        gesture.pass = startPass(sample, gesture.value)
      } else if (!gesture.pass.sync(clockSample(sample))) {
        // A seek or loop mid-grab: the pass so far stands, and a new one starts where playback went.
        void commitPass(gesture.pass)
        gesture.pass = startPass(sample, gesture.value)
      }
      return
    }
    if (gesture) return
    const played = playedValue(stripTelemetryById(sample.telemetry).get(stateRef.current.stripId), lane)
    if (played === null) return
    lastPlayedRef.current = played
    if (stateRef.current.follows && pendingRef.current === null) stateRef.current.display(played)
  })

  // Playback stopping (or the mode changing under a drag) ends a touch pass where it stands.
  useEffect(() => {
    if (gestureRef.current?.touch && mode !== 'touch') finish()
  }, [finish, mode])

  useEffect(() => () => finish(), [finish])

  const begin = useCallback(
    (value: number) => {
      if (mode === 'lane') return
      const touch = mode === 'touch'
      const sample = latestMixerTelemetry()
      gestureRef.current = {
        value,
        touch,
        pass: touch && sample?.telemetry.playing ? startPass(sample, value) : null,
      }
      stateRef.current.display(value)
      setStripLive(stripId, lane, value)
    },
    [lane, mode, startPass, stripId],
  )

  const move = useCallback((value: number) => {
    const gesture = gestureRef.current
    if (!gesture) return
    gesture.value = value
    stateRef.current.display(value)
    gesture.pass?.stamp(value, nowMs())
    if (liveFrameRef.current === null) {
      liveFrameRef.current = requestAnimationFrame(() => {
        liveFrameRef.current = null
        const current = gestureRef.current
        if (current) setStripLive(stateRef.current.stripId, stateRef.current.lane, current.value)
      })
    }
  }, [])

  const commit = useCallback(
    (value: number) => {
      if (mode !== 'free' || value === staticValue()) return
      stateRef.current.display(value)
      void applyStatic(value)
    },
    [applyStatic, mode, staticValue],
  )

  return {
    mode,
    displayValue: gestureRef.current?.value ?? restingValue(),
    begin,
    move,
    end: finish,
    commit,
  }
}
