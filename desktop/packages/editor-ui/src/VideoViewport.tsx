/**
 * `<VideoViewport/>`: the one component that receives the engine's frames and owns the canvas they are drawn on
 * (Master Plan v8, section 5.4, the second boundary). The rest of the editor passes it state and sizes and never
 * learns how pixels reach the screen; overlays (the gizmo) sit above it in the DOM.
 *
 * The canvas is drawn by a dedicated worker (`viewport/presenter.ts`), which owns it as an `OffscreenCanvas` and holds
 * the queue, the vsync grid and the WebGPU device; this component makes the worker, forwards each frame to it as it
 * arrives (the frame's picture transferred, never copied) and reports what it did. Since M3 (27 Nov 2026): on the
 * page's thread a play lost frames to the editor's own pauses there (Blink's collector sweeping a big DOM for 46-140 ms
 * after the first play of a 500-clip project), while its frames were already 120 ms ahead in the queue. The worker is
 * made from a `blob:` URL, so the page's Content-Security-Policy allows `worker-src blob:` (as studio's does).
 *
 * Frames are presented on the display's own animation frames from a short queue, never on arrival (Gate A3, run on
 * the M4: frames drawn as they arrive judder at 59.94; frames presented on the vsync from a queue keep the cadence).
 * While playing, the clock starts once the queue holds the stream's pre-roll (or every frame left); each frame is due
 * at its tick of the play, the first queued at the start and each tick a period after the one before, so a play from
 * frame 200 starts at once, and a play at another rate or looping (whose frames are not in their own order) keeps its
 * cadence. Presentation is locked to a regular vsync grid fitted to the animation frames by least squares (time = a + b k,
 * k counted from the grid's first animation frame, over a sliding window of the last 240): frame n belongs to the vsync
 * nearest its due time, and each animation frame (its timestamp rounded to the grid gives its vsync k) draws the newest
 * queued frame whose vsync has come, closing the ones it passes over. Deciding on the grid, not on the raw timestamps,
 * keeps a frame whose due time falls near a decision threshold from flapping between two vsyncs with the animation
 * frames' jitter (measured on the M4's 120 Hz display, 26 Nov 2026: frames that had arrived 127 ms early were drawn a
 * vsync late). An animation frame more than a quarter period off the grid (the display changed its rate, or the window
 * moved to another display) starts the fit again.
 *
 * Each frame carries the number of the request that made it: the first frame of a newer request (a new play, a seek)
 * empties the queue and restarts the clock. When not playing (paused, scrubbing), a frame is drawn as soon as it
 * arrives; stopping closes every queued frame at once (their memory goes back to the engine) and keeps the last
 * picture drawn. A frame's picture is closed as soon as it has been drawn.
 *
 * A resize changes the canvas's size only (the WebGPU device, the stream and the vsync fit stay). The resized canvas is
 * empty until the next frame: a paused editor asks for the current frame again.
 *
 * Each frame is drawn into a texture the presenter keeps, then copied to the canvas, so the picture on screen can be
 * read back (`captureRef`: the project's cover on a save, the scopes, the eyedropper) after the frame itself was closed.
 */
import { useCallback, useEffect, useRef, useState } from 'react'
import type { EngineFrame, HostBridge, StreamInfo } from '@editor/host-bridge'
import { subscribeNativeAudioTelemetry } from '@/shared/state/playback/store'
import { presenterMain, type FromPresenter, type ToPresenter } from './viewport/presenter'

/** One frame drawn, for whoever measures the viewport. */
export interface Presented {
  /** The output frame's index. */
  n: number
  /** The document's revision it was drawn at. */
  revision: number
  /** The number of the request that made it. */
  request: number
  /** The vsync it was drawn for, on the fitted grid (page clock, ms). */
  at: number
  /** The animation frame's own timestamp (page clock, ms; jitters around the grid). */
  atRaw: number
  /** When it was due (page clock, ms). */
  due: number
  /** When it reached the viewport (page clock, ms). */
  arrived: number
}

export interface VideoViewportProps {
  host: HostBridge
  /** The viewport's size in CSS pixels. */
  width: number
  height: number
  /**
   * Playing: frames are presented on the vsync grid once the pre-roll is queued. Not playing (paused, scrubbing): each
   * frame is drawn as it arrives, the newest winning.
   */
  playing: boolean
  /** Called with every frame drawn. */
  onPresented?: (presented: Presented) => void
  /** Called once the clock starts: frame `first` is due at `at`. */
  onStart?: (at: number, first: number, info: StreamInfo) => void
  /** Called with every frame the clock passed over without drawing it. */
  onSkipped?: (n: number) => void
  /** Called when the vsync fit starts again (an animation frame far off the grid). */
  onRefit?: (at: number) => void
  /** Called once the viewport takes frames (its presenter is set up and it listens to the stream). */
  onReady?: () => void
  /** Called with an error the viewport could not recover from. */
  onError?: (message: string) => void
  /** Set to a function that reads back the picture on screen (straight RGBA at the canvas's size), or null before the first frame. */
  captureRef?: { current: (() => Promise<ImageData | null>) | null }
  /** Imperative synchronous playing-state setter so stop()/seek() updates the presenter before still frames arrive. */
  playingControlRef?: { current: ((playing: boolean) => void) | null }
  /** Called when the canvas backing pixel size changes. */
  onResized?: () => void
  /** Called once per play request when non-cached live frames fall behind audio or starve. */
  onRealtimeFallbehind?: (info: { request: number; frame: number; audioFrame: number; errFrames: number }) => void
  /** Current timeline playback rate (e.g. 1 for normal realtime, 2 for shuttle). */
  playbackRate?: number
  /** Dynamic total frame count for the active composition/project. */
  totalFrames?: number
}

/** The presenter's script: `presenterMain` alone, run on the worker's global scope. */
const PRESENTER = `(${presenterMain.toString()})(self)`

export function VideoViewport({
  host,
  width,
  height,
  playing,
  onPresented,
  onStart,
  onSkipped,
  onRefit,
  onReady,
  onError,
  captureRef,
  playingControlRef,
  onResized,
  onRealtimeFallbehind,
  playbackRate = 1,
  totalFrames,
}: VideoViewportProps) {
  const holderRef = useRef<HTMLDivElement | null>(null)
  const presenter = useRef<Worker | null>(null)
  const playingRef = useRef(playing)
  playingRef.current = playing
  const lastSentPlayingRef = useRef<boolean | null>(null)
  const rateRef = useRef(playbackRate)
  rateRef.current = playbackRate
  const lastSentRateRef = useRef<number | null>(null)
  const totalFramesRef = useRef(totalFrames)
  totalFramesRef.current = totalFrames
  const lastSentFramesRef = useRef<number | null>(null)
  const sizeRef = useRef({ width, height })
  sizeRef.current = { width, height }
  const lastSentSizeRef = useRef<{ width: number; height: number } | null>(null)
  // a presenter whose device was lost (Chromium's GPU process restarted) is replaced by a new one on a new canvas
  const [presenterGeneration, setPresenterGeneration] = useState(0)
  const callbacks = useRef({ onPresented, onStart, onSkipped, onRefit, onReady, onError, onResized, onRealtimeFallbehind })
  callbacks.current = { onPresented, onStart, onSkipped, onRefit, onReady, onError, onResized, onRealtimeFallbehind }
  const backing = (w: number, h: number) => ({ width: Math.max(1, Math.round(w * devicePixelRatio)), height: Math.max(1, Math.round(h * devicePixelRatio)) })
  const send = useCallback((message: ToPresenter) => presenter.current?.postMessage(message), [])
  const syncPlaying = useCallback(
    (value: boolean) => {
      playingRef.current = value
      if (lastSentPlayingRef.current === value) return
      lastSentPlayingRef.current = value
      send({ type: 'playing', value })
    },
    [send],
  )

  useEffect(() => {
    if (!playingControlRef) return
    playingControlRef.current = syncPlaying
    return () => {
      playingControlRef.current = null
    }
  }, [playingControlRef, syncPlaying])

  useEffect(() => {
    syncPlaying(playing)
    if (!playing || !host.audio) return
    return subscribeNativeAudioTelemetry(
      host.audio,
      (t, atAbs) => {
        if (!t.playing) return
        send({
          type: 'audioClock',
          frame: t.frame,
          timeSeconds: t.timeSeconds,
          playing: t.playing,
          atAbs,
        })
      },
      50,
    )
  }, [playing, host, send, syncPlaying])

  useEffect(() => {
    rateRef.current = playbackRate
    if (lastSentRateRef.current === playbackRate) return
    lastSentRateRef.current = playbackRate
    send({ type: 'rate', rate: playbackRate })
  }, [playbackRate, send])

  useEffect(() => {
    totalFramesRef.current = totalFrames
    if (typeof totalFrames !== 'number' || lastSentFramesRef.current === totalFrames) return
    lastSentFramesRef.current = totalFrames
    send({ type: 'frames', frames: totalFrames })
  }, [totalFrames, send])

  // the canvas's backing size follows the viewport's; the device, the stream and the vsync fit stay
  useEffect(() => {
    const next = backing(width, height)
    if (
      lastSentSizeRef.current &&
      lastSentSizeRef.current.width === next.width &&
      lastSentSizeRef.current.height === next.height
    ) {
      return
    }
    lastSentSizeRef.current = next
    send({ type: 'size', ...next })
    callbacks.current.onResized?.()
  }, [width, height, send])

  useEffect(() => {
    const holder = holderRef.current
    if (!holder) return
    // a canvas of its own each time: a canvas handed to a worker cannot be handed again
    const canvas = document.createElement('canvas')
    canvas.style.cssText = 'width: 100%; height: 100%; display: block; background: #000'
    const size = backing(sizeRef.current.width, sizeRef.current.height)
    canvas.width = size.width
    canvas.height = size.height
    lastSentSizeRef.current = size
    holder.appendChild(canvas)
    const offscreen = canvas.transferControlToOffscreen()
    const url = URL.createObjectURL(new Blob([PRESENTER], { type: 'text/javascript' }))
    const worker = new Worker(url)
    presenter.current = worker
    let stopped = false
    let unsubscribe: (() => void) | null = null
    let info: StreamInfo | null = null
    const captures = new Map<number, (image: ImageData | null) => void>()
    let nextCapture = 1
    const page = (absolute: number) => absolute - performance.timeOrigin
    const fail = (message: string) => callbacks.current.onError?.(message)

    const onFrame = (frame: EngineFrame) => {
      const picture = frame.open()
      if (stopped) {
        picture.close()
        return
      }
      const arrivedAbs = performance.timeOrigin + performance.now()
      worker.postMessage(
        {
          type: 'frame',
          n: frame.n,
          tick: frame.tick,
          revision: frame.revision,
          request: frame.request,
          picture,
          arrivedAbs,
          fromCache: Boolean(frame.fromCache),
        } satisfies ToPresenter,
        [picture],
      )
    }
    worker.onmessage = (event: MessageEvent<FromPresenter>) => {
      const m = event.data
      switch (m.type) {
        case 'ready':
          if (stopped) return
          unsubscribe = host.frames.subscribe(onFrame)
          host.diagnostics?.emit?.('presenter', 'ready')
          callbacks.current.onReady?.()
          break
        case 'presented':
          callbacks.current.onPresented?.({ n: m.n, revision: m.revision, request: m.request, at: page(m.atAbs), atRaw: page(m.atRawAbs), due: page(m.dueAbs), arrived: page(m.arrivedAbs) })
          break
        case 'start':
          void host.engine?.startAudio?.(m.request, m.first)
          host.diagnostics?.emit?.('presenter', 'start', { first: m.first, request: m.request, at: page(m.atAbs) })
          if (info) callbacks.current.onStart?.(page(m.atAbs), m.first, info)
          break
        case 'realtimeFallbehind':
          host.diagnostics?.emit?.(
            'presenter',
            'realtimeFallbehind',
            { request: m.request, frame: m.frame, audioFrame: m.audioFrame, errFrames: m.errFrames },
            'warn',
          )
          callbacks.current.onRealtimeFallbehind?.({
            request: m.request,
            frame: m.frame,
            audioFrame: m.audioFrame,
            errFrames: m.errFrames,
          })
          break
        case 'skipped':
          callbacks.current.onSkipped?.(m.n)
          break
        case 'refit':
          host.diagnostics?.emit?.('presenter', 'refit', { at: page(m.atAbs) }, 'warn')
          callbacks.current.onRefit?.(page(m.atAbs))
          break
        case 'diag':
          host.diagnostics?.emit?.('presenter', m.event, m.data, m.level)
          break
        case 'error':
          host.diagnostics?.emit?.('presenter', 'error', { message: m.message }, 'error')
          fail(m.message)
          break
        case 'captured': {
          const resolve = captures.get(m.id)
          captures.delete(m.id)
          resolve?.(m.image ? new ImageData(new Uint8ClampedArray(m.image.data), m.image.width, m.image.height) : null)
          break
        }
        case 'closed':
          worker.terminate()
          break
        case 'lost':
          host.diagnostics?.emit?.('presenter', 'device_lost', { reason: m.reason, generation: presenterGeneration }, 'warn')
          if (!stopped) setPresenterGeneration((g) => g + 1)
          break
      }
    }
    worker.onerror = (event) => fail(`the viewport's presenter: ${event.message}`)
    if (captureRef) {
      captureRef.current = () =>
        new Promise<ImageData | null>((resolve) => {
          const id = nextCapture++
          captures.set(id, resolve)
          worker.postMessage({ type: 'capture', id } satisfies ToPresenter)
        })
    }
    host.frames
      .info()
      .then((stream) => {
        if (stopped) return
        info = stream
        worker.postMessage({ type: 'init', canvas: offscreen, info: { frames: stream.frames, rate: stream.rate, preroll: stream.preroll } } satisfies ToPresenter, [offscreen])
        lastSentPlayingRef.current = playingRef.current
        worker.postMessage({ type: 'playing', value: playingRef.current } satisfies ToPresenter)
        lastSentRateRef.current = rateRef.current
        worker.postMessage({ type: 'rate', rate: rateRef.current } satisfies ToPresenter)
        if (typeof totalFramesRef.current === 'number') {
          lastSentFramesRef.current = totalFramesRef.current
          worker.postMessage({ type: 'frames', frames: totalFramesRef.current } satisfies ToPresenter)
        }
      })
      .catch((error: unknown) => fail(String(error instanceof Error ? error.stack : error)))

    return () => {
      stopped = true
      host.diagnostics?.emit?.('presenter', 'unmount')
      unsubscribe?.()
      if (captureRef) captureRef.current = null
      for (const resolve of captures.values()) resolve(null)
      captures.clear()
      presenter.current = null
      lastSentPlayingRef.current = null
      lastSentRateRef.current = null
      lastSentFramesRef.current = null
      lastSentSizeRef.current = null
      // the presenter closes its queued pictures (their slots go back to the engine), then the worker ends; a worker
      // that never answers is ended anyway
      worker.postMessage({ type: 'close' } satisfies ToPresenter)
      setTimeout(() => worker.terminate(), 2000)
      URL.revokeObjectURL(url)
      canvas.remove()
    }
  }, [host, presenterGeneration])

  return <div ref={holderRef} style={{ width, height, display: 'block', background: '#000' }} />
}
