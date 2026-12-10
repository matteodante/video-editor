import type {
  MediaViewerBridge,
  MediaViewerInfo,
  MediaViewerKey,
  MediaViewerSpec,
} from '@editor/host-bridge'
import { ratesEqual, toRate } from '@/studio/time'

export type TrimViewerState =
  | { readonly status: 'idle' }
  | { readonly status: 'opening' }
  | { readonly status: 'open'; readonly info: MediaViewerInfo }
  | { readonly status: 'failed' }

export interface TrimViewerScheduler {
  /** Runs `run` on the next animation frame and returns a cancel function. */
  frame(run: () => void): () => void
  /** Runs `run` after `ms` milliseconds and returns a cancel function. */
  later(run: () => void, ms: number): () => void
}

/** One keyed media viewer of the 2-up trim preview: what it shows and which frame. */
export interface TrimViewerController {
  /**
   * The media to show, or null for none. Opens again only when the media changes, never for a new size; a
   * media whose open failed is tried again only after a null target.
   */
  setTarget(spec: MediaViewerSpec | null): void
  /**
   * The frame to show, in frames of the clip's source rate. One seek is in flight at most: the host drops the frame
   * of a request a later seek superseded, so a seek sent before the previous one's frame arrives would discard it,
   * and a drag faster than the engine would never show a frame. The next seek, to the latest frame, goes when the
   * frame in flight is presented (or is overdue).
   */
  setFrame(sourceFrame: number, sourceFps: number): void
  /** The viewport of viewer `generation` subscribed to its frames (again after a device loss). */
  ready(generation: number): void
  /** The viewport drew frame `n`: the seek in flight has landed. */
  presented(n: number): void
  /** Closes the viewer once any open in flight settles. */
  dispose(): void
}

/** How long the viewer must sit on its frame before its cache is warmed around it. */
export const WARM_IDLE_MS = 80
/**
 * How long a seek's frame may take before the next seek is sent anyway, for a frame lost on the way (an engine or
 * transport error). Far above a cold 4K decode, so a slow frame is never superseded by the next seek.
 */
export const SEEK_TIMEOUT_MS = 1000
/** Part of a viewer's 128 MiB RAM cache a warm window may fill (frames are cached as BGRA, 4 bytes a pixel). */
const WARM_CACHE_BYTES = 96 * 1024 * 1024
const MIN_WARM_RADIUS = 4
const MAX_WARM_RADIUS = 120

const IDLE: TrimViewerState = { status: 'idle' }
const OPENING: TrimViewerState = { status: 'opening' }
const FAILED: TrimViewerState = { status: 'failed' }

/** The seek stream: nothing pending, a seek waiting for the next animation frame, or a seek whose frame is due. */
type SeekState = { readonly kind: 'idle' } | { readonly kind: 'scheduled' | 'inFlight'; readonly cancel: () => void }

const NO_SEEK: SeekState = { kind: 'idle' }

/** Frames each side of the shown frame one warm caches, sized so the window fits the viewer's cache. */
export function warmRadius(info: Pick<MediaViewerInfo, 'width' | 'height'>): number {
  const frameBytes = Math.max(1, info.width) * Math.max(1, info.height) * 4
  const radius = Math.floor(WARM_CACHE_BYTES / frameBytes / 2)
  return Math.min(MAX_WARM_RADIUS, Math.max(MIN_WARM_RADIUS, radius))
}

/** `sourceFrame` at `sourceFps` as a frame of the viewer, which counts frames at the file's own rate. */
export function toViewerFrame(
  sourceFrame: number,
  sourceFps: number,
  info: Pick<MediaViewerInfo, 'frames' | 'rate'>,
): number {
  const source = toRate(sourceFps)
  const frame = ratesEqual(source, info.rate)
    ? sourceFrame
    : Math.floor((sourceFrame * info.rate.num * source.den) / (info.rate.den * source.num))
  return Math.min(Math.max(0, info.frames - 1), Math.max(0, Math.floor(frame)))
}

/**
 * Drives `key` on `viewers` towards the wanted media with at most one open or close in flight: each op that
 * settles is followed by the next difference between what is wanted and what the engine holds, so a stale
 * open never shows and the key is closed whenever nothing is wanted.
 */
export function createTrimViewerController(options: {
  viewers: MediaViewerBridge
  key: MediaViewerKey
  scheduler: TrimViewerScheduler
  onState: (state: TrimViewerState) => void
  onOpenError?: (error: unknown, mediaId: string) => void
}): TrimViewerController {
  const { viewers, key, scheduler, onState, onOpenError } = options
  let disposed = false
  let state: TrimViewerState = IDLE
  let wanted: MediaViewerSpec | null = null
  let busy = false
  /** An open was sent since the last close, so the engine may hold a viewer on `key`. */
  let engaged = false
  let shown: MediaViewerInfo | null = null
  let failedMediaId: string | null = null

  let target: { sourceFrame: number; sourceFps: number } | null = null
  let readyGeneration: number | null = null
  let sent: number | null = null
  let warmCenter: number | null = null
  let seeking: SeekState = NO_SEEK
  let cancelWarm: (() => void) | null = null

  const publish = (next: TrimViewerState) => {
    if (disposed || next === state) return
    if (next.status === 'open' && state.status === 'open' && next.info === state.info) return
    state = next
    onState(next)
  }

  const stopWarm = () => {
    cancelWarm?.()
    cancelWarm = null
  }

  const stopSeek = () => {
    if (seeking.kind !== 'idle') seeking.cancel()
    seeking = NO_SEEK
  }

  const resetStream = () => {
    stopSeek()
    stopWarm()
    readyGeneration = null
    sent = null
    warmCenter = null
  }

  const settle = () => {
    busy = false
    reconcile()
  }

  const reconcile = () => {
    if (busy) return publish(wanted ? OPENING : IDLE)
    if (wanted) {
      if (shown && shown.mediaId === wanted.mediaId) return publish({ status: 'open', info: shown })
      if (failedMediaId === wanted.mediaId) return publish(FAILED)
      const spec = wanted
      busy = true
      engaged = true
      shown = null
      resetStream()
      publish(OPENING)
      viewers.open(key, spec).then(
        (info) => {
          shown = info
          failedMediaId = null
          settle()
        },
        (error: unknown) => {
          failedMediaId = spec.mediaId
          onOpenError?.(error, spec.mediaId)
          settle()
        },
      )
      return
    }
    if (engaged) {
      busy = true
      engaged = false
      shown = null
      resetStream()
      viewers.close(key).then(settle, settle)
    }
    publish(IDLE)
  }

  /** Seeks to the latest frame unless it is the one last sent, and holds the next seek until this one's frame lands. */
  const seek = () => {
    stopSeek()
    if (disposed || !shown || readyGeneration !== shown.generation || !target) return
    const frame = toViewerFrame(target.sourceFrame, target.sourceFps, shown)
    if (frame === sent) return
    stopWarm()
    sent = frame
    viewers.seek(key, frame)
    seeking = { kind: 'inFlight', cancel: scheduler.later(overdue, SEEK_TIMEOUT_MS) }
  }

  /** The frame in flight never came: seek to the latest frame even if it is the one sent. */
  const overdue = () => {
    sent = null
    seek()
  }

  const warm = () => {
    cancelWarm = null
    if (disposed || !shown || sent === null || seeking.kind !== 'idle') return
    const radius = warmRadius(shown)
    if (warmCenter !== null && Math.abs(sent - warmCenter) <= radius / 2) return
    warmCenter = sent
    viewers.warm(key, Math.max(0, sent - radius), Math.min(shown.frames, sent + radius + 1))
  }

  return {
    setTarget(spec) {
      if (disposed) return
      if (spec?.mediaId === wanted?.mediaId && (spec === null) === (wanted === null)) return
      wanted = spec
      if (spec === null) failedMediaId = null
      reconcile()
    },
    setFrame(sourceFrame, sourceFps) {
      target = { sourceFrame, sourceFps }
      if (disposed || seeking.kind !== 'idle' || !shown || readyGeneration !== shown.generation) return
      if (toViewerFrame(sourceFrame, sourceFps, shown) === sent) return
      stopWarm()
      seeking = { kind: 'scheduled', cancel: scheduler.frame(seek) }
    },
    ready(generation) {
      if (disposed || !shown || shown.generation !== generation) return
      readyGeneration = generation
      sent = null
      seek()
    },
    presented(n) {
      if (disposed) return
      if (seeking.kind === 'inFlight') seek()
      if (n !== sent || seeking.kind !== 'idle') return
      stopWarm()
      cancelWarm = scheduler.later(warm, WARM_IDLE_MS)
    },
    dispose() {
      if (disposed) return
      disposed = true
      resetStream()
      wanted = null
      reconcile()
    },
  }
}

/** A share of the one controller of a viewer key; it closes the key when the last share is released. */
export interface TrimViewerLease {
  readonly controller: Omit<TrimViewerController, 'dispose'>
  state(): TrimViewerState
  subscribe(listener: (state: TrimViewerState) => void): () => void
  release(): void
}

interface SharedTrimViewer {
  readonly controller: TrimViewerController
  state: TrimViewerState
  readonly listeners: Set<(state: TrimViewerState) => void>
  onOpenError: ((error: unknown, mediaId: string) => void) | undefined
  leases: number
}

const sharedViewers = new WeakMap<MediaViewerBridge, Map<MediaViewerKey, SharedTrimViewer>>()

/**
 * The controller of `key` on `viewers`, one for the life of the bridge. The engine's `close(key)` closes
 * whatever the key holds, so two controllers on one key would let a late close from one end the viewer the
 * other opened; sharing one keeps a single open or close in flight per key.
 */
export function acquireTrimViewer(options: {
  viewers: MediaViewerBridge
  key: MediaViewerKey
  scheduler: TrimViewerScheduler
  onOpenError?: (error: unknown, mediaId: string) => void
}): TrimViewerLease {
  const { viewers, key } = options
  let byKey = sharedViewers.get(viewers)
  if (!byKey) {
    byKey = new Map()
    sharedViewers.set(viewers, byKey)
  }
  let entry = byKey.get(key)
  if (!entry) {
    const listeners = new Set<(state: TrimViewerState) => void>()
    const created: SharedTrimViewer = {
      controller: createTrimViewerController({
        viewers,
        key,
        scheduler: options.scheduler,
        onState: (state) => {
          created.state = state
          for (const listener of [...listeners]) listener(state)
        },
        onOpenError: (error, mediaId) => created.onOpenError?.(error, mediaId),
      }),
      state: IDLE,
      listeners,
      onOpenError: undefined,
      leases: 0,
    }
    byKey.set(key, created)
    entry = created
  }
  const shared = entry
  shared.onOpenError = options.onOpenError
  shared.leases += 1
  let released = false
  return {
    controller: shared.controller,
    state: () => shared.state,
    subscribe(listener) {
      shared.listeners.add(listener)
      return () => {
        shared.listeners.delete(listener)
      }
    },
    release() {
      if (released) return
      released = true
      shared.leases -= 1
      if (shared.leases === 0) shared.controller.setTarget(null)
    },
  }
}
