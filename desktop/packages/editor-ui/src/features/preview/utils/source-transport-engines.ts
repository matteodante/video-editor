import type { MediaViewerBridge, MediaViewerKey } from '@editor/host-bridge'
import type { SourceClockController } from '../components/source-clock'
import {
  SOURCE_TRANSPORT_PAUSED,
  boundSourceTransport,
  stepSourceTransport,
  type SourceTransportAction,
  type SourceTransportBounds,
  type SourceTransportState,
  type SourceViewerCall,
} from './source-transport'

export type SourceEngineEvent =
  /** The engine showed `frame`. */
  | { readonly type: 'frame'; readonly frame: number }
  /** The picture was (re)built and shows nothing yet. */
  | { readonly type: 'attach' }
  /** The engine can no longer play (the viewer went offline or failed to open). */
  | { readonly type: 'lost' }

/**
 * Which engine plays a media type in the Source Monitor: the native media viewer for video (it says so when the host has
 * none or the file is offline) and for audio when the host has viewers and the file is on disk, so J plays the sound
 * backwards; the rAF clock for images, Lottie and any other audio (it plays from a blob URL).
 */
export function sourceMonitorEngineKind(
  mediaType: 'video' | 'audio' | 'image' | 'lottie',
  host: { readonly viewers: boolean; readonly fileOnDisk: boolean },
): 'viewer' | 'clock' {
  if (mediaType === 'video') return 'viewer'
  return mediaType === 'audio' && host.viewers && host.fileOnDisk ? 'viewer' : 'clock'
}

/** What the Source Monitor transport drives: the native media viewer for video and audio, the rAF clock otherwise. */
export interface SourceTransportEngine {
  /** False while nothing can play; the transport then refuses to leave the paused state. */
  canPlay(): boolean
  /** The frame count the engine accepts, or `null` when it takes any frame of the monitor's window. */
  frameLimit(): number | null
  apply(calls: readonly SourceViewerCall[]): void
  subscribe(listener: (event: SourceEngineEvent) => void): () => void
}

/** The rAF clock that plays images, Lottie, and audio without native viewers. It answers synchronously and never shows a stale frame. */
export function createClockTransportEngine(clock: SourceClockController): SourceTransportEngine {
  return {
    canPlay: () => true,
    frameLimit: () => null,
    apply(calls) {
      for (const call of calls) {
        clock.pause()
        switch (call.type) {
          case 'play':
            clock.setPlaybackRate(call.rate)
            clock.seekToFrame(call.from)
            clock.play()
            break
          case 'playReverse':
            clock.setPlaybackRate(-call.speed)
            clock.seekToFrame(call.from)
            clock.play()
            break
          case 'seek':
            clock.setPlaybackRate(1)
            clock.seekToFrame(call.frame)
            break
          case 'stop':
            clock.setPlaybackRate(1)
            break
        }
      }
    },
    subscribe: (listener) => clock.onFrameChange((frame) => listener({ type: 'frame', frame })),
  }
}

export interface SourceViewerTarget {
  /** The viewer's frame count (`MediaViewerInfo.frames`). */
  readonly frames: number
  /** Switches the viewport's presenter between paced playback (`true`) and showing each frame on arrival. */
  setPlaying(playing: boolean): void
}

export interface SourceViewerEngine extends SourceTransportEngine {
  /** A viewport drawing the viewer is ready (again, after a reopen or a device loss). */
  attach(target: SourceViewerTarget): void
  /** The viewport is gone: `reopening` keeps playback possible, `unavailable` refuses it until the next attach. */
  detach(reason: 'reopening' | 'unavailable'): void
  /** The viewport presented frame `n` of request `request`. */
  presented(presented: { readonly n: number; readonly request: number }): void
}

type ViewerDiagnostics = (event: string, data: Record<string, unknown>) => void

/** The frames the last viewer call can present: a play only shows `[from, end)`, a reverse play only `from` and below. */
type ViewerSpan =
  | { readonly kind: 'any' }
  | { readonly kind: 'forward'; readonly from: number; readonly end: number }
  | { readonly kind: 'reverse'; readonly from: number }

/** How long a seek may wait for its frame before the latest waiting seek is sent anyway. */
export const SOURCE_SEEK_TIMEOUT_MS = 1000

function inSpan(span: ViewerSpan, n: number): boolean {
  if (span.kind === 'forward') return n >= span.from && n < span.end
  if (span.kind === 'reverse') return n <= span.from
  return true
}

/**
 * The native media viewer on `key` (unavailable for good when the host has no viewers). Calls made while no viewport is
 * attached are dropped (the transport re-issues its state on attach); frame arguments are clamped to the viewer's frame
 * count, which the engine enforces; and a seek to the frame the last call already asked for is skipped. A presented
 * frame is dropped when its request is no newer than the newest seen before the latest call, or when the latest call
 * could not have shown it, so a frame of a superseded play can never end the new one.
 *
 * One seek is in flight at a time: a seek asked for while another has not presented its frame waits, and only the
 * latest waiting one is sent once that frame arrives (or after `SOURCE_SEEK_TIMEOUT_MS` if it never does). A scrub
 * faster than the engine decodes, as a backward scrub over long-GOP media is, so keeps showing frames instead of
 * superseding every request before its frame lands.
 */
export function createSourceViewerEngine(
  viewers: MediaViewerBridge | undefined,
  key: MediaViewerKey,
  emit?: ViewerDiagnostics,
): SourceViewerEngine {
  let status: 'pending' | 'attached' | 'unavailable' = viewers ? 'pending' : 'unavailable'
  let target: SourceViewerTarget | null = null
  let frames: number | null = null
  let lastSeek: number | null = null
  let newestRequest = -1
  let staleThrough = -1
  let span: ViewerSpan = { kind: 'any' }
  let seekInFlight = false
  let heldSeek: number | null = null
  let seekTimer: ReturnType<typeof setTimeout> | null = null
  const listeners = new Set<(event: SourceEngineEvent) => void>()
  const notify = (event: SourceEngineEvent) => {
    for (const listener of listeners) listener(event)
  }
  const clamp = (frame: number, count: number) => Math.max(0, Math.min(count - 1, Math.round(frame)))
  const clearSeekTimer = () => {
    if (seekTimer !== null) clearTimeout(seekTimer)
    seekTimer = null
  }
  const dropHeldSeek = () => {
    seekInFlight = false
    heldSeek = null
    clearSeekTimer()
  }
  const sendSeek = (frame: number) => {
    if (status !== 'attached' || !target || !viewers) return
    staleThrough = newestRequest
    span = { kind: 'any' }
    target.setPlaying(false)
    viewers.seek(key, frame)
    emit?.('source_viewer.seek', { frame })
    seekInFlight = true
    clearSeekTimer()
    seekTimer = setTimeout(() => {
      seekTimer = null
      seekInFlight = false
      sendHeldSeek()
    }, SOURCE_SEEK_TIMEOUT_MS)
  }
  const sendHeldSeek = () => {
    if (heldSeek === null) return
    const frame = heldSeek
    heldSeek = null
    sendSeek(frame)
  }

  return {
    canPlay: () => status !== 'unavailable',
    frameLimit: () => frames,
    apply(calls) {
      if (status !== 'attached' || !target || !viewers) return
      const count = target.frames
      for (const call of calls) {
        if (call.type === 'seek') {
          const frame = clamp(call.frame, count)
          if (frame === lastSeek) continue
          lastSeek = frame
          if (seekInFlight) heldSeek = frame
          else sendSeek(frame)
          continue
        }
        dropHeldSeek()
        lastSeek = null
        staleThrough = newestRequest
        if (call.type === 'play') {
          const from = clamp(call.from, count)
          const end = Math.max(from + 1, Math.min(count, Math.round(call.end)))
          span = { kind: 'forward', from, end }
          target.setPlaying(true)
          viewers.play(key, from, call.rate === 1 ? { end } : { end, rate: { num: call.rate, den: 1 } })
          emit?.('source_viewer.play', { from, end, rate: call.rate })
        } else if (call.type === 'playReverse') {
          const from = clamp(call.from, count)
          span = { kind: 'reverse', from }
          target.setPlaying(false)
          viewers.playReverse(key, from, call.speed)
          emit?.('source_viewer.play_reverse', { from, speed: call.speed })
        } else {
          span = { kind: 'any' }
          target.setPlaying(false)
          viewers.stop(key)
          emit?.('source_viewer.stop', {})
        }
      }
    },
    subscribe(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    attach(next) {
      if (!viewers) return
      target = next
      frames = next.frames
      status = 'attached'
      lastSeek = null
      dropHeldSeek()
      span = { kind: 'any' }
      emit?.('source_viewer.attach', { frames: next.frames })
      notify({ type: 'attach' })
    },
    detach(reason) {
      target = null
      lastSeek = null
      dropHeldSeek()
      const wasUnavailable = status === 'unavailable'
      status = viewers && reason === 'reopening' ? 'pending' : 'unavailable'
      if (status === 'unavailable' && !wasUnavailable) notify({ type: 'lost' })
    },
    presented({ n, request }) {
      if (request <= staleThrough || !inSpan(span, n)) return
      newestRequest = Math.max(newestRequest, request)
      notify({ type: 'frame', frame: n })
      if (seekInFlight) {
        seekInFlight = false
        clearSeekTimer()
        if (heldSeek === n) heldSeek = null
        sendHeldSeek()
      }
    },
  }
}

export interface SourceTransportRunner {
  dispatch(action: SourceTransportAction): void
  state(): SourceTransportState
  /** `listener` runs after each step that changed the mode or the frame. */
  subscribe(
    listener: (state: SourceTransportState, previous: SourceTransportState) => void,
  ): () => void
  /** Feeds the engine's frames, attaches and losses back in as actions until the returned function runs. */
  connect(): () => void
}

/**
 * Runs each action through `stepSourceTransport` and hands the resulting calls to `engine`, with the window cut to the
 * frames the engine accepts. A step that would play is dropped while the engine cannot play. Actions raised while a
 * step runs (the clock answers synchronously) queue behind it.
 */
export function createSourceTransportRunner(
  engine: SourceTransportEngine,
  getBounds: () => SourceTransportBounds,
): SourceTransportRunner {
  let current: SourceTransportState = { mode: SOURCE_TRANSPORT_PAUSED, frame: 0 }
  const listeners = new Set<(state: SourceTransportState, previous: SourceTransportState) => void>()
  const queue: SourceTransportAction[] = []
  let running = false

  const dispatch = (action: SourceTransportAction) => {
    queue.push(action)
    if (running) return
    running = true
    try {
      for (let next = queue.shift(); next; next = queue.shift()) {
        const previous = current
        const step = stepSourceTransport(previous, next, boundSourceTransport(getBounds(), engine.frameLimit()))
        if (step.state.mode.kind !== 'paused' && !engine.canPlay()) continue
        current = step.state
        engine.apply(step.calls)
        if (current.mode !== previous.mode || current.frame !== previous.frame) {
          for (const listener of listeners) listener(current, previous)
        }
      }
    } finally {
      running = false
      queue.length = 0
    }
  }

  return {
    dispatch,
    state: () => current,
    subscribe(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    connect: () =>
      engine.subscribe((event) => {
        if (event.type === 'frame') dispatch({ type: 'presented', frame: event.frame })
        else if (event.type === 'attach') dispatch({ type: 'attached' })
        else dispatch({ type: 'stop' })
      }),
  }
}
