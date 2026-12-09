import { useCallback, useEffect, useRef, useState } from 'react'
import type { EngineFrame, HostBridge, StreamInfo } from '@editor/host-bridge'
import { subscribeNativeAudioTelemetry } from '@/shared/state/playback/store'
import { presenterMain, type FromPresenter, type ToPresenter } from './viewport/presenter'

export interface Presented {
  n: number
  revision: number
  request: number
  at: number
  atRaw: number
  due: number
  arrived: number
}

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
  playingControlRef?: { current: ((playing: boolean) => void) | null }
  onResized?: () => void
  onRealtimeFallbehind?: (info: { request: number; frame: number; audioFrame: number; errFrames: number }) => void
  playbackRate?: number
  totalFrames?: number
}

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
    let terminateTimer: ReturnType<typeof setTimeout> | null = null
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
          if (terminateTimer) {
            clearTimeout(terminateTimer)
            terminateTimer = null
          }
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
      worker.postMessage({ type: 'close' } satisfies ToPresenter)
      terminateTimer = setTimeout(() => {
        terminateTimer = null
        worker.terminate()
      }, 2000)
      URL.revokeObjectURL(url)
      canvas.remove()
    }
  }, [host, presenterGeneration])

  return <div ref={holderRef} style={{ width, height, display: 'block', background: '#000' }} />
}
