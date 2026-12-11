import type {
  AudioBridge,
  EngineFrame,
  HostBridge,
  MediaViewerBridge,
  MediaViewerKey,
  StreamInfo,
} from '@editor/host-bridge'

/** Where one `<VideoViewport/>` reads its frames, stream description and audio clock from. */
export interface ViewportStream {
  info(): Promise<StreamInfo>
  subscribe(onFrame: (frame: EngineFrame) => void): () => void
  /** Starts the stream's audio when the presenter shows the first frame of request `request`. */
  startAudio(request: number, first: number): void
  /** The audio clock the presenter follows while playing; `undefined` when the host has none. */
  readonly audio: AudioBridge | undefined
}

const viewerAudioClocks = new WeakMap<MediaViewerBridge, Map<MediaViewerKey, AudioBridge>>()

/**
 * One stable `AudioBridge` per viewer key, so every subscriber of that key shares one telemetry
 * poller (the poller is keyed by bridge identity).
 */
function viewerAudioClock(viewers: MediaViewerBridge, key: MediaViewerKey): AudioBridge {
  let byKey = viewerAudioClocks.get(viewers)
  if (!byKey) {
    byKey = new Map()
    viewerAudioClocks.set(viewers, byKey)
  }
  let clock = byKey.get(key)
  if (!clock) {
    clock = {
      setMonitor: (volume, muted) => viewers.setMonitor(key, volume, muted),
      telemetry: () => viewers.telemetry(key),
    }
    byKey.set(key, clock)
  }
  return clock
}

/**
 * The program stream when `viewerKey` is absent, else the keyed media viewer `viewerKey`. A keyed
 * stream needs the viewer open before `info()` is read: the caller mounts the viewport after
 * `viewers.open` resolves.
 */
export function resolveViewportStream(
  host: HostBridge,
  viewerKey?: MediaViewerKey,
  streamKey?: 'second-monitor',
): ViewportStream {
  if (viewerKey === undefined && streamKey === 'second-monitor') {
    return {
      info: () => host.frames.info(),
      subscribe: (onFrame) =>
        host.frames.subscribeViewport?.('second-monitor', onFrame) ?? host.frames.subscribe(onFrame),
      // Main window owns the audio output clock; transmit window renders video only.
      startAudio: () => {},
      audio: undefined,
    }
  }
  if (viewerKey === undefined) {
    return {
      info: () => host.frames.info(),
      subscribe: (onFrame) => host.frames.subscribe(onFrame),
      startAudio: (request, first) => void host.engine?.startAudio?.(request, first),
      audio: host.audio,
    }
  }
  const viewers = host.viewers
  if (!viewers) {
    const missing = () => new Error(`the host has no media viewers for the ${viewerKey} viewport`)
    return {
      info: () => Promise.reject(missing()),
      subscribe: () => () => {},
      startAudio: () => {},
      audio: undefined,
    }
  }
  return {
    info: async () => {
      const info = await viewers.info(viewerKey)
      if (!info) throw new Error(`the ${viewerKey} viewer is not open`)
      return info
    },
    subscribe: (onFrame) => viewers.subscribe(viewerKey, onFrame),
    startAudio: (request, first) => void viewers.startAudio(viewerKey, request, first),
    audio: viewerAudioClock(viewers, viewerKey),
  }
}
