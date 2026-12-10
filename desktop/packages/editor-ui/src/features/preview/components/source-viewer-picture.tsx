import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import type { HostBridge, MediaViewerInfo, MediaViewerSpec } from '@editor/host-bridge'
import { VideoViewport } from '@/VideoViewport'
import { usePlaybackStore } from '@/shared/state/playback'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import type { MediaMetadata } from '@/types/storage'
import {
  buildAudioViewerSpec,
  buildMediaViewerSpec,
  type PixelSize,
} from '../utils/media-viewer-spec'
import type { SourceViewerEngine } from '../utils/source-transport-engines'
import type { SourceTransportMode } from '../utils/source-transport'

/** How long the fitted render size must hold before the viewer reopens at it. */
const REOPEN_SETTLE_MS = 250

type OpenState =
  | { readonly kind: 'opening' }
  | { readonly kind: 'open'; readonly info: MediaViewerInfo }
  | { readonly kind: 'failed'; readonly message: string }

interface SourceViewerPictureProps {
  host: HostBridge | undefined
  engine: SourceViewerEngine
  media: MediaMetadata
  /** Audio opens the viewer with no picture: `children` (the waveform) then cover the viewport, which keeps the clock. */
  mediaType: 'video' | 'audio'
  /** The picture's CSS size, already fitted to the media aspect ratio. */
  fit: PixelSize
  mode: SourceTransportMode
  /** Drawn over the viewport once the viewer is open. */
  children?: ReactNode
}

/** `target` once it has held for `delayMs`; the first value passes at once. */
function useSettledSize(target: PixelSize | null, delayMs: number): PixelSize | null {
  const [settled, setSettled] = useState(target)
  const width = target?.width
  const height = target?.height
  useEffect(() => {
    if (width === undefined || height === undefined) return
    if (settled && settled.width === width && settled.height === height) return
    if (!settled) {
      setSettled({ width, height })
      return
    }
    const timer = setTimeout(() => setSettled({ width, height }), delayMs)
    return () => clearTimeout(timer)
  }, [delayMs, height, settled, width])
  return settled
}

/**
 * The Source Monitor picture on the `source` media viewer: opens the file at the monitor's backing-pixel size (audio at
 * a fixed size, with no picture), reopens it when that size settles at a new value, closes it on unmount, and draws it
 * with `<VideoViewport/>`.
 */
export function SourceViewerPicture({
  host,
  engine,
  media,
  mediaType,
  fit,
  mode,
  children,
}: SourceViewerPictureProps) {
  const { t } = useTranslation()
  const viewers = host?.viewers
  const scale = typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1
  const spec =
    mediaType === 'audio'
      ? buildAudioViewerSpec(media, getWorkspaceRoot())
      : buildMediaViewerSpec(media, getWorkspaceRoot(), {
          width: Math.round(fit.width * scale),
          height: Math.round(fit.height * scale),
        })
  const renderSize = useSettledSize(
    spec ? { width: spec.renderWidth, height: spec.renderHeight } : null,
    REOPEN_SETTLE_MS,
  )
  const openKey =
    spec && renderSize
      ? JSON.stringify({ ...spec, renderWidth: renderSize.width, renderHeight: renderSize.height })
      : null
  const openSpec = useMemo(() => (openKey ? (JSON.parse(openKey) as MediaViewerSpec) : null), [openKey])
  const [state, setState] = useState<OpenState>({ kind: 'opening' })
  const openTokenRef = useRef(0)
  const playingControlRef = useRef<((playing: boolean) => void) | null>(null)
  const readyGenerationRef = useRef<number | null>(null)
  /** Whether a file was asked of the `source` viewer since it was last closed. */
  const viewerRequestedRef = useRef(false)
  const offline = !viewers || !spec

  useEffect(() => {
    if (!viewers || !openSpec) return
    const token = ++openTokenRef.current
    engine.detach('reopening')
    viewerRequestedRef.current = true
    viewers.open('source', openSpec).then(
      (info) => {
        if (token !== openTokenRef.current) return
        setState({ kind: 'open', info })
        host?.diagnostics?.emit?.('renderer', 'source_viewer.open', {
          viewportKey: 'source',
          mediaId: openSpec.mediaId,
          generation: info.generation,
          frames: info.frames,
          renderWidth: openSpec.renderWidth,
          renderHeight: openSpec.renderHeight,
        })
      },
      (error: unknown) => {
        if (token !== openTokenRef.current) return
        const message = error instanceof Error ? error.message : String(error)
        engine.detach('unavailable')
        setState({ kind: 'failed', message })
        host?.diagnostics?.emit?.(
          'renderer',
          'source_viewer.open_failed',
          { viewportKey: 'source', mediaId: openSpec.mediaId, message },
          'warn',
        )
      },
    )
  }, [engine, host, openSpec, viewers])

  useEffect(() => {
    if (!offline) return
    engine.detach('unavailable')
    // The media went offline: void any open still in flight, forget the opened file so the picture opens
    // afresh when the media comes back, and close the viewer so the engine stops holding the file.
    openTokenRef.current += 1
    setState({ kind: 'opening' })
    if (!viewers || !viewerRequestedRef.current) return
    viewerRequestedRef.current = false
    void viewers.close('source').catch(() => {})
    host?.diagnostics?.emit?.('renderer', 'source_viewer.close', { viewportKey: 'source' })
  }, [engine, host, offline, viewers])

  useEffect(
    () => () => {
      openTokenRef.current += 1
      engine.detach('reopening')
      if (!viewers) return
      viewerRequestedRef.current = false
      void viewers.close('source').catch(() => {})
      host?.diagnostics?.emit?.('renderer', 'source_viewer.close', { viewportKey: 'source' })
    },
    [engine, host, viewers],
  )

  const info = state.kind === 'open' ? state.info : null
  useEffect(() => {
    if (!viewers || !info) return
    const monitor = ({ volume, muted }: { volume: number; muted: boolean }) =>
      viewers.setMonitor('source', volume, muted)
    monitor(usePlaybackStore.getState())
    return usePlaybackStore.subscribe((next, previous) => {
      if (next.volume !== previous.volume || next.muted !== previous.muted) monitor(next)
    })
  }, [info, viewers])

  if (!host || !viewers) {
    return <SourceViewerNotice title={t('editor.sourceMonitor.viewer.unavailable')} />
  }
  if (!spec) {
    return (
      <SourceViewerNotice
        title={t('preview.mediaOffline.title')}
        detail={t('preview.mediaOffline.relink')}
      />
    )
  }
  if (state.kind === 'failed') {
    return (
      <SourceViewerNotice title={t('editor.sourceMonitor.viewer.openFailed')} detail={state.message} />
    )
  }
  if (state.kind === 'opening') {
    return <SourceViewerNotice title={t('preview.mediaOffline.loading')} />
  }

  const forward = mode.kind === 'forward' ? mode : null
  const opened = state.info
  return (
    <div
      style={{
        position: 'absolute',
        left: '50%',
        top: '50%',
        width: fit.width,
        height: fit.height,
        marginLeft: -fit.width / 2,
        marginTop: -fit.height / 2,
        overflow: 'hidden',
      }}
    >
      <VideoViewport
        key={opened.generation}
        host={host}
        viewerKey="source"
        width={fit.width}
        height={fit.height}
        playing={forward !== null}
        playbackRate={forward?.rate ?? 1}
        totalFrames={forward?.end ?? opened.frames}
        playingControlRef={playingControlRef}
        onReady={() => {
          readyGenerationRef.current = opened.generation
          engine.attach({
            frames: opened.frames,
            setPlaying: (playing) => playingControlRef.current?.(playing),
          })
        }}
        onError={(message) => {
          // A presenter that never became ready cannot draw: say so and refuse playback instead of playing blind.
          if (readyGenerationRef.current === opened.generation) return
          engine.detach('unavailable')
          setState({ kind: 'failed', message })
        }}
        onPresented={(presented) => engine.presented(presented)}
      />
      {children}
    </div>
  )
}

function SourceViewerNotice({ title, detail }: { title: string; detail?: string }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-1 px-4 text-center">
      <span className="text-sm text-muted-foreground">{title}</span>
      {detail ? <span className="text-xs text-muted-foreground/70 break-all">{detail}</span> : null}
    </div>
  )
}
