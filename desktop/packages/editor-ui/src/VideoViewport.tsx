import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { EngineFrame, HostBridge, MediaViewerKey, StreamInfo } from '@editor/host-bridge'
import { subscribeNativeAudioTelemetry } from '@/shared/state/playback/store'
import { presenterMain, type FromPresenter, type ToPresenter } from './viewport/presenter'
import { resolveViewportStream } from './viewport/stream'

export interface Presented {
  n: number
  revision: number
  request: number
  at: number
  atRaw: number
  due: number
  arrived: number
}

/** A capture of an extended-range viewport: RGB floats in extended sRGB, SDR white at 1.0. */
export interface ExtendedCapture {
  width: number
  height: number
  rgb: Float32Array
}

type CapturedImage = Extract<FromPresenter, { type: 'captured' }>['image']

export interface VideoViewportProps {
  host: HostBridge
  width: number
  height: number
  playing: boolean
  onPresented?: (presented: Presented) => void
  onStart?: (at: number, first: number, info: StreamInfo) => void
  onSkipped?: (n: number) => void
  onRefit?: (at: number) => void
  onReady?: () => void
  onError?: (message: string) => void
  captureRef?: { current: (() => Promise<ImageData | null>) | null }
  /** Reads the extended-range picture as floats; resolves `null` while the viewport shows SDR frames. */
  captureExtendedRef?: { current: (() => Promise<ExtendedCapture | null>) | null }
  playingControlRef?: { current: ((playing: boolean) => void) | null }
  onResized?: () => void
  /** Returns `false` to hear about it again when playback still lags after `FALLBEHIND_GRACE_MS`. */
  onRealtimeFallbehind?: (info: { request: number; frame: number; audioFrame: number; errFrames: number }) => boolean | void
  playbackRate?: number
  totalFrames?: number
  /**
   * Draw this keyed media viewer instead of the program: frames, stream info, audio start and the
   * audio clock come from `host.viewers`. Mount after `viewers.open` resolves and key the component
   * on the viewer's generation, because the stream info is read once at mount.
   */
  viewerKey?: MediaViewerKey
  /** Subscribe to the clean second-monitor transmit stream (video-only, no duplicate audio clock). */
  streamKey?: 'second-monitor'
}

/** Playback stalls for a moment after an edit; within this time that is not a slow computer. */
export const FALLBEHIND_GRACE_MS = 2000

const PRESENTER = `(${presenterMain.toString()})(self)`

function readDevicePixelRatio(): number {
  if (typeof window !== 'undefined' && Number.isFinite(window.devicePixelRatio) && window.devicePixelRatio > 0) {
    return window.devicePixelRatio
  }
  return 1
}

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
  captureExtendedRef,
  playingControlRef,
  onResized,
  onRealtimeFallbehind,
  playbackRate = 1,
  totalFrames,
  viewerKey,
  streamKey,
}: VideoViewportProps) {
  const stream = useMemo(
    () => resolveViewportStream(host, viewerKey, streamKey),
    [host, viewerKey, streamKey],
  )
  const emitPresenter = useCallback(
    (event: string, data?: Record<string, unknown>, level?: 'info' | 'warn' | 'error') =>
      host.diagnostics?.emit?.('presenter', event, viewerKey ? { ...data, viewportKey: viewerKey } : data, level),
    [host, viewerKey],
  )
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
  const [dpr, setDpr] = useState(readDevicePixelRatio)
  const [presenterGeneration, setPresenterGeneration] = useState(0)
  const callbacks = useRef({ onPresented, onStart, onSkipped, onRefit, onReady, onError, onResized, onRealtimeFallbehind })
  callbacks.current = { onPresented, onStart, onSkipped, onRefit, onReady, onError, onResized, onRealtimeFallbehind }
  const backing = (w: number, h: number, ratio = dpr) => ({
    width: Math.max(1, Math.round(w * ratio)),
    height: Math.max(1, Math.round(h * ratio)),
  })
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
    if (!playing || !stream.audio) return
    return subscribeNativeAudioTelemetry(
      stream.audio,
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
  }, [playing, stream, send, syncPlaying])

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

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return
    let disposed = false
    let mql: MediaQueryList | null = null
    let onChange: (() => void) | null = null

    const cleanup = () => {
      if (mql && onChange) {
        if (typeof mql.removeEventListener === 'function') {
          mql.removeEventListener('change', onChange)
        } else {
          mql.removeListener(onChange)
        }
      }
      mql = null
      onChange = null
    }

    const watchCurrentDpr = () => {
      cleanup()
      if (disposed) return
      const current = readDevicePixelRatio()
      setDpr((prev) => (prev === current ? prev : current))
      const nextMql = window.matchMedia(`(resolution: ${current}dppx)`)
      const handler = () => {
        watchCurrentDpr()
      }
      mql = nextMql
      onChange = handler
      if (typeof nextMql.addEventListener === 'function') {
        nextMql.addEventListener('change', handler, { once: true })
      } else {
        nextMql.addListener(handler)
      }
    }

    watchCurrentDpr()
    return () => {
      disposed = true
      cleanup()
    }
  }, [])

  useEffect(() => {
    const next = backing(width, height, dpr)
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
  }, [width, height, dpr, send])

  useEffect(() => {
    const holder = holderRef.current
    if (!holder) return
    const canvas = document.createElement('canvas')
    canvas.style.cssText = 'width: 100%; height: 100%; display: block; background: #000'
    const size = backing(sizeRef.current.width, sizeRef.current.height, readDevicePixelRatio())
    canvas.width = size.width
    canvas.height = size.height
    lastSentSizeRef.current = size
    holder.appendChild(canvas)
    const offscreen = canvas.transferControlToOffscreen()
    const url = URL.createObjectURL(new Blob([PRESENTER], { type: 'text/javascript' }))
    const worker = new Worker(url)
    presenter.current = worker
    let stopped = false
    let terminateTimer: ReturnType<typeof setTimeout> | null = null
    let unsubscribe: (() => void) | null = null
    let info: StreamInfo | null = null
    const captures = new Map<number, (image: CapturedImage) => void>()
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
          unsubscribe = stream.subscribe(onFrame)
          emitPresenter('ready')
          callbacks.current.onReady?.()
          break
        case 'presented':
          callbacks.current.onPresented?.({ n: m.n, revision: m.revision, request: m.request, at: page(m.atAbs), atRaw: page(m.atRawAbs), due: page(m.dueAbs), arrived: page(m.arrivedAbs) })
          break
        case 'start':
          stream.startAudio(m.request, m.first)
          emitPresenter('start', { first: m.first, request: m.request, at: page(m.atAbs) })
          if (info) callbacks.current.onStart?.(page(m.atAbs), m.first, info)
          break
        case 'realtimeFallbehind':
          emitPresenter(
            'realtimeFallbehind',
            { request: m.request, frame: m.frame, audioFrame: m.audioFrame, errFrames: m.errFrames },
            'warn',
          )
          if (
            callbacks.current.onRealtimeFallbehind?.({
              request: m.request,
              frame: m.frame,
              audioFrame: m.audioFrame,
              errFrames: m.errFrames,
            }) === false
          ) {
            const { request } = m
            setTimeout(() => {
              if (!stopped) send({ type: 'rearmFallbehind', request })
            }, FALLBEHIND_GRACE_MS)
          }
          break
        case 'skipped':
          callbacks.current.onSkipped?.(m.n)
          break
        case 'refit':
          emitPresenter('refit', { at: page(m.atAbs) }, 'warn')
          callbacks.current.onRefit?.(page(m.atAbs))
          break
        case 'diag':
          emitPresenter(m.event, m.data, m.level)
          break
        case 'error':
          emitPresenter('error', { message: m.message }, 'error')
          fail(m.message)
          break
        case 'captured': {
          const resolve = captures.get(m.id)
          captures.delete(m.id)
          resolve?.(m.image)
          break
        }
        case 'closed':
          if (terminateTimer) {
            clearTimeout(terminateTimer)
            terminateTimer = null
          }
          worker.terminate()
          break
        case 'lost':
          emitPresenter('device_lost', { reason: m.reason, generation: presenterGeneration }, 'warn')
          if (!stopped) setPresenterGeneration((g) => g + 1)
          break
      }
    }
    worker.onerror = (event) => fail(`the viewport's presenter: ${event.message}`)
    const capture = (extended: boolean) =>
      new Promise<CapturedImage>((resolve) => {
        const id = nextCapture++
        captures.set(id, resolve)
        worker.postMessage({ type: 'capture', id, extended } satisfies ToPresenter)
      })
    if (captureRef) {
      captureRef.current = async () => {
        const image = await capture(false)
        return image ? new ImageData(new Uint8ClampedArray(image.data), image.width, image.height) : null
      }
    }
    if (captureExtendedRef) {
      captureExtendedRef.current = async () => {
        const image = await capture(true)
        return image?.extended ? { width: image.width, height: image.height, rgb: image.extended } : null
      }
    }
    stream
      .info()
      .then((described) => {
        if (stopped) return
        info = described
        worker.postMessage(
          {
            type: 'init',
            canvas: offscreen,
            info: { frames: described.frames, rate: described.rate, preroll: described.preroll },
            hdr: described.hdr === true,
          } satisfies ToPresenter,
          [offscreen],
        )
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
      emitPresenter('unmount')
      unsubscribe?.()
      if (captureRef) captureRef.current = null
      if (captureExtendedRef) captureExtendedRef.current = null
      for (const resolve of captures.values()) resolve(null)
      captures.clear()
      presenter.current = null
      lastSentPlayingRef.current = null
      lastSentRateRef.current = null
      lastSentFramesRef.current = null
      lastSentSizeRef.current = null
      worker.postMessage({ type: 'close' } satisfies ToPresenter)
      terminateTimer = setTimeout(() => {
        terminateTimer = null
        worker.terminate()
      }, 2000)
      URL.revokeObjectURL(url)
      canvas.remove()
    }
  }, [stream, emitPresenter, presenterGeneration])

  return <div ref={holderRef} style={{ width, height, display: 'block', background: '#000' }} />
}
