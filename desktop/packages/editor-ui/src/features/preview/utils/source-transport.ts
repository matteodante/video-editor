import { getNextShuttleRate } from '@/shared/state/playback/shuttle'
import type { SourceWindow } from '@/shared/state/source-player'

/** Shuttle speeds the native viewer plays at both ways (the J/K/L ladder). */
export type SourceShuttleSpeed = 1 | 2 | 4

export type SourceTransportMode =
  | { readonly kind: 'paused' }
  /** Plays `[from, end)` forward at `rate`; `shuttle` is true when L started it. */
  | {
      readonly kind: 'forward'
      readonly rate: SourceShuttleSpeed
      readonly from: number
      readonly end: number
      readonly shuttle: boolean
    }
  /** Plays backwards from the current frame at `speed` down to the window start. */
  | { readonly kind: 'reverse'; readonly speed: SourceShuttleSpeed }

export interface SourceTransportState {
  readonly mode: SourceTransportMode
  /** The frame on screen: the last one presented while playing, the requested one while paused. */
  readonly frame: number
}

export interface SourceTransportBounds {
  /** The playable frames `[start, end)`: the open subclip, else the whole file. */
  readonly window: SourceWindow
  readonly inPoint: number | null
  /** Exclusive, like the monitor's Out mark. */
  readonly outPoint: number | null
}

export type SourceTransportAction =
  /** Space or the play button: play forward at 1x when paused, stop when playing. */
  | { readonly type: 'toggle' }
  /** Play forward at 1x when paused; nothing while playing. */
  | { readonly type: 'play' }
  /** K: stop where the picture is. */
  | { readonly type: 'stop' }
  /** L: forward shuttle, one step up the ladder per press. */
  | { readonly type: 'shuttleForward' }
  /** J: reverse shuttle, one step up the ladder per press. */
  | { readonly type: 'shuttleReverse' }
  | { readonly type: 'seek'; readonly frame: number }
  | { readonly type: 'step'; readonly frames: number }
  /** Play from In (else the window start) to Out (else the window end). */
  | { readonly type: 'playInToOut' }
  /** A scrub or mark drag shows `frame` without committing it; `null` returns to the committed frame. */
  | { readonly type: 'preview'; readonly frame: number | null }
  /** The engine showed `frame`. */
  | { readonly type: 'presented'; readonly frame: number }
  /** The picture was (re)built and shows nothing yet: re-establish the current mode. */
  | { readonly type: 'attached' }

export type SourceViewerCall =
  | {
      readonly type: 'play'
      readonly from: number
      readonly end: number
      readonly rate: SourceShuttleSpeed
    }
  | { readonly type: 'playReverse'; readonly from: number; readonly speed: SourceShuttleSpeed }
  | { readonly type: 'seek'; readonly frame: number }
  | { readonly type: 'stop' }

export interface SourceTransportStep {
  readonly state: SourceTransportState
  readonly calls: readonly SourceViewerCall[]
}

export const SOURCE_TRANSPORT_PAUSED: SourceTransportMode = { kind: 'paused' }

type ForwardMode = Extract<SourceTransportMode, { kind: 'forward' }>

/**
 * The last frame a forward play shows. At 2x and 4x the native viewer steps `rate` frames at a time from `from`
 * and stops before `end`, so it can stop short of `end - 1`; reaching this frame is reaching the end of the span.
 */
export function lastSpanFrame(mode: ForwardMode): number {
  return mode.from + Math.floor((mode.end - 1 - mode.from) / mode.rate) * mode.rate
}

/** `bounds` with the window cut to the `frameLimit` frames the engine accepts, so every span end is reachable. */
export function boundSourceTransport(
  bounds: SourceTransportBounds,
  frameLimit: number | null,
): SourceTransportBounds {
  if (frameLimit === null || bounds.window.end <= frameLimit) return bounds
  const end = Math.max(1, frameLimit)
  return { ...bounds, window: { start: Math.min(bounds.window.start, end - 1), end } }
}

function lastFrame(bounds: SourceTransportBounds): number {
  return Math.max(bounds.window.start, bounds.window.end - 1)
}

function clampToWindow(frame: number, bounds: SourceTransportBounds): number {
  return Math.max(bounds.window.start, Math.min(lastFrame(bounds), Math.round(frame)))
}

function toSpeed(rate: number): SourceShuttleSpeed {
  const magnitude = Math.abs(rate)
  return magnitude >= 4 ? 4 : magnitude >= 2 ? 2 : 1
}

function signedRate(mode: SourceTransportMode): number {
  if (mode.kind === 'forward') return mode.rate
  if (mode.kind === 'reverse') return -mode.speed
  return 0
}

/** Where forward play starts: the current frame, or the window start once the picture sits on the last frame. */
function forwardStart(frame: number, bounds: SourceTransportBounds): number {
  const at = clampToWindow(frame, bounds)
  return at >= lastFrame(bounds) ? bounds.window.start : at
}

const unchanged = (state: SourceTransportState): SourceTransportStep => ({ state, calls: [] })

/** Stop (when playing) and show `frame`; a seek after the stop keeps the picture on exactly that frame. */
function settle(
  state: SourceTransportState,
  frame: number,
  bounds: SourceTransportBounds,
): SourceTransportStep {
  const at = clampToWindow(frame, bounds)
  const seek: SourceViewerCall = { type: 'seek', frame: at }
  return {
    state: { mode: SOURCE_TRANSPORT_PAUSED, frame: at },
    calls: state.mode.kind === 'paused' ? [seek] : [{ type: 'stop' }, seek],
  }
}

function playForward(
  state: SourceTransportState,
  from: number,
  end: number,
  rate: SourceShuttleSpeed,
  shuttle: boolean,
  bounds: SourceTransportBounds,
): SourceTransportStep {
  if (end - from <= 1) return settle(state, from, bounds)
  const mode: ForwardMode = { kind: 'forward', rate, from, end, shuttle }
  // A span that would show only `from` (2x or 4x within `rate` frames of `end`) never fills the
  // viewer's preroll of two frames, so it would stall instead of ending; settle as its end does.
  if (lastSpanFrame(mode) === from) return settle(state, end - 1, bounds)
  return {
    state: { mode, frame: from },
    calls: [{ type: 'play', from, end, rate }],
  }
}

function playBackward(
  state: SourceTransportState,
  speed: SourceShuttleSpeed,
  bounds: SourceTransportBounds,
): SourceTransportStep {
  const from = clampToWindow(state.frame, bounds)
  if (from <= bounds.window.start) {
    return state.mode.kind === 'paused' ? unchanged(state) : settle(state, from, bounds)
  }
  return {
    state: { mode: { kind: 'reverse', speed }, frame: from },
    calls: [{ type: 'playReverse', from, speed }],
  }
}

function startPlay(state: SourceTransportState, bounds: SourceTransportBounds): SourceTransportStep {
  return playForward(
    state,
    forwardStart(state.frame, bounds),
    bounds.window.end,
    1,
    false,
    bounds,
  )
}

/**
 * One Source Monitor transport decision: the next state and the viewer calls that make the picture match it.
 * Pure, so the native viewer and the rAF clock share one set of rules.
 */
export function stepSourceTransport(
  state: SourceTransportState,
  action: SourceTransportAction,
  bounds: SourceTransportBounds,
): SourceTransportStep {
  const { mode } = state
  switch (action.type) {
    case 'toggle':
      return mode.kind === 'paused' ? startPlay(state, bounds) : settle(state, state.frame, bounds)
    case 'play':
      return mode.kind === 'paused' ? startPlay(state, bounds) : unchanged(state)
    case 'stop':
      return mode.kind === 'paused' ? unchanged(state) : settle(state, state.frame, bounds)
    case 'shuttleForward': {
      const rate = toSpeed(getNextShuttleRate(signedRate(mode), 1))
      if (mode.kind === 'forward') {
        if (mode.rate === rate && mode.shuttle) return unchanged(state)
        return playForward(state, clampToWindow(state.frame, bounds), mode.end, rate, true, bounds)
      }
      const from =
        mode.kind === 'paused'
          ? forwardStart(state.frame, bounds)
          : clampToWindow(state.frame, bounds)
      return playForward(state, from, bounds.window.end, rate, true, bounds)
    }
    case 'shuttleReverse': {
      const speed = toSpeed(getNextShuttleRate(signedRate(mode), -1))
      if (mode.kind === 'reverse' && mode.speed === speed) return unchanged(state)
      return playBackward(state, speed, bounds)
    }
    case 'seek':
      return settle(state, action.frame, bounds)
    case 'step':
      return settle(state, state.frame + action.frames, bounds)
    case 'playInToOut': {
      if (bounds.inPoint === null && bounds.outPoint === null) return unchanged(state)
      const from =
        bounds.inPoint === null ? bounds.window.start : clampToWindow(bounds.inPoint, bounds)
      const end =
        bounds.outPoint === null
          ? bounds.window.end
          : Math.max(bounds.window.start + 1, Math.min(bounds.window.end, bounds.outPoint))
      return playForward(state, from, end, 1, false, bounds)
    }
    case 'preview':
      if (mode.kind !== 'paused') return unchanged(state)
      return {
        state,
        calls: [
          {
            type: 'seek',
            frame: clampToWindow(action.frame ?? state.frame, bounds),
          },
        ],
      }
    case 'presented': {
      if (mode.kind === 'forward') {
        if (action.frame >= lastSpanFrame(mode)) return settle(state, mode.end - 1, bounds)
        return { state: { mode, frame: action.frame }, calls: [] }
      }
      if (mode.kind === 'reverse') {
        if (action.frame <= bounds.window.start) return settle(state, bounds.window.start, bounds)
        return { state: { mode, frame: action.frame }, calls: [] }
      }
      return unchanged(state)
    }
    case 'attached':
      if (mode.kind === 'forward') {
        const end = Math.min(mode.end, bounds.window.end)
        return playForward(state, clampToWindow(state.frame, bounds), end, mode.rate, mode.shuttle, bounds)
      }
      if (mode.kind === 'reverse') return playBackward(state, mode.speed, bounds)
      return settle(state, state.frame, bounds)
  }
}
