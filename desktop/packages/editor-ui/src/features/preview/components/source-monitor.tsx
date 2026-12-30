import { useState, useEffect, useRef, useCallback, useMemo, memo, type ReactNode } from 'react'
import {
  X,
  Play,
  Pause,
  SkipBack,
  SkipForward,
  ChevronLeft,
  ChevronRight,
  ChevronDown,
  Repeat,
  ArrowLeftToLine,
  ArrowRightToLine,
  XCircle,
  ArrowDownToLine,
  Replace,
  Scissors,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Tooltip, TooltipTrigger, TooltipContent } from '@/components/ui/tooltip'
import {
  getTrackKind,
  performInsertEdit,
  performOverwriteEdit,
  resolveSourceEditTrackTargets,
} from '@/features/preview/deps/timeline-source-edit'
import {
  PlayerEmitterProvider,
  ClockBridgeProvider,
  useClock,
  VideoConfigProvider,
} from '@/features/preview/deps/player-context'
import { SourceAudioPicture, SourceComposition } from './source-composition'
import { SourceViewerPicture } from './source-viewer-picture'
import { ShuttleIndicator } from '@/shared/ui/shuttle-indicator'
import { resolveMediaUrl } from '../utils/media-resolver'
import { mediaSourceFrames, type PixelSize } from '../utils/media-viewer-spec'
import {
  createClockTransportEngine,
  createSourceViewerEngine,
  sourceMonitorEngineKind,
  type SourceTransportEngine,
} from '../utils/source-transport-engines'
import type { SourceTransportBounds } from '../utils/source-transport'
import { useSourceTransport, type SourceTransport } from '../hooks/use-source-transport'
import { getHostBridge } from '@/studio/desktop/bridge'
import { resolveMediaFilePath } from '@/shared/projects/media-map'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import type { MediaMetadata } from '@/types/storage'
import {
  clampDraggedSourceInPoint,
  clampDraggedSourceOutPoint,
  getExclusiveSourceOutPoint,
  getSourcePointPercent,
  getSourceStripPointFromRatio,
  shiftSourceIoRange,
} from '../utils/source-io'
import {
  useMediaLibraryStore,
  getMediaType,
  supportsSourceMonitor,
  setMediaDragData,
  clearMediaDragData,
} from '@/features/preview/deps/media-library'
import { toast } from 'sonner'
import { useSubclipsStore } from '@/studio/subclips'
import {
  buildMonitorDragPayload,
  clampInMark,
  clampOutMark,
  createSubclipFromMarks,
  resolveSourceWindow,
} from '@/studio/subclips/monitor'
import { useItemsStore, useTimelineSettingsStore } from '@/features/preview/deps/timeline-store'
import { useTranslation } from 'react-i18next'
import { useSettingsStore } from '@/features/preview/deps/settings'
import { useEditorStore } from '@/shared/state/editor'
import { useSourcePlayerStore, type SourceWindow } from '@/shared/state/source-player'
import { useSelectionStore } from '@/shared/state/selection'
import { EDITOR_LAYOUT_CSS_VALUES, getEditorLayout } from '@/config/editor-layout'
import { createScrubThrottleState, shouldCommitScrubFrame } from '../deps/timeline-utils'
import { cn } from '@/shared/ui/cn'
import {
  beginIoPointerDrag,
  IoRangeHandles,
  IoRangeStrip,
  useMeasuredWidth,
} from '@/shared/timeline/io-range'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { getPreviewPixelSnapSize } from '../utils/preview-pixel-snap'
import type { TimelineTrack } from '@/types/timeline'

interface SourceMonitorProps {
  mediaId: string
  onClose?: () => void
  variant?: 'panel' | 'program'
  interactive?: boolean
  seekFrame?: number | null
}

const SOURCE_MONITOR_RESIZE_MIN_UPDATE_MS = 33

const SOURCE_IO_LANE_HEIGHT = 10

function getDevicePixelRatio(): number {
  return typeof window === 'undefined' ? 1 : window.devicePixelRatio
}

function isPatchDestinationTrack(
  track: TimelineTrack | null,
  kind: 'video' | 'audio',
): track is TimelineTrack {
  if (!track || track.locked || track.isGroup) {
    return false
  }

  const trackKind = getTrackKind(track)
  return trackKind === kind || trackKind === null
}

function getPatchDestinationOptions(
  tracks: TimelineTrack[],
  kind: 'video' | 'audio',
): TimelineTrack[] {
  return [...tracks]
    .filter((track) => isPatchDestinationTrack(track, kind))
    .sort((a, b) => a.order - b.order)
}

function SourcePatchDestinationPicker({
  kind,
  label,
  selectedTrackId,
  options,
  onSelectTrack,
}: {
  kind: 'video' | 'audio'
  label: string
  selectedTrackId: string | null
  options: TimelineTrack[]
  onSelectTrack: (trackId: string | null) => void
}) {
  const { t } = useTranslation()
  const destination = t(
    kind === 'video' ? 'editor.sourceMonitor.videoDestination' : 'editor.sourceMonitor.audioDestination',
  )

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={cn(
            'h-6 min-w-15 justify-between gap-1 px-1.5 font-mono text-[10px]',
            !selectedTrackId && 'text-muted-foreground',
          )}
          aria-label={destination}
        >
          <span className="truncate">{label}</span>
          <ChevronDown className="h-3 w-3 shrink-0 opacity-70" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-40">
        <DropdownMenuLabel className="font-mono text-[10px] uppercase tracking-normal">
          {destination}
        </DropdownMenuLabel>
        <DropdownMenuItem
          className={cn(
            'font-mono text-xs',
            selectedTrackId === null && 'bg-accent text-accent-foreground',
          )}
          onSelect={() => onSelectTrack(null)}
        >
          {t('editor.sourceMonitor.auto')}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        {options.length > 0 ? (
          options.map((track) => (
            <DropdownMenuItem
              key={track.id}
              className={cn(
                'font-mono text-xs',
                selectedTrackId === track.id && 'bg-accent text-accent-foreground',
              )}
              onSelect={() => onSelectTrack(track.id)}
            >
              {track.name}
            </DropdownMenuItem>
          ))
        ) : (
          <DropdownMenuItem disabled className="font-mono text-xs">
            {t('editor.sourceMonitor.createOnEdit')}
          </DropdownMenuItem>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

export const SourceMonitor = memo(function SourceMonitor({
  mediaId,
  onClose,
  variant = 'panel',
  interactive = true,
  seekFrame = null,
}: SourceMonitorProps) {
  return (
    <SourceMonitorContent
      key={mediaId}
      mediaId={mediaId}
      onClose={onClose}
      variant={variant}
      interactive={interactive}
      seekFrame={seekFrame}
    />
  )
})

const SourceMonitorContent = memo(function SourceMonitorContent({
  mediaId,
  onClose,
  variant = 'panel',
  interactive = true,
  seekFrame = null,
}: SourceMonitorProps) {
  const [blobUrl, setBlobUrl] = useState<string>('')
  const [blobStatus, setBlobStatus] = useState<'loading' | 'ready' | 'offline'>('loading')
  const media = useMediaLibraryStore((s) => s.mediaById[mediaId])
  const isBroken = useMediaLibraryStore((s) => s.brokenMediaIds.includes(mediaId))
  const mediaType = media ? getMediaType(media.mimeType) : 'unknown'

  useEffect(() => {
    if (!interactive || !supportsSourceMonitor(mediaType)) return
    useSourcePlayerStore.getState().setCurrentMediaId(mediaId)
    return () => {
      if (useEditorStore.getState().sourcePreviewMediaId === mediaId) {
        return
      }
      useSourcePlayerStore.getState().releaseCurrentMediaId(mediaId)
    }
  }, [interactive, mediaId, mediaType])

  useEffect(() => {
    if (supportsSourceMonitor(mediaType)) return
    if (interactive) useSourcePlayerStore.getState().releaseCurrentMediaId(mediaId)
    onClose?.()
  }, [interactive, mediaId, mediaType, onClose])

  useEffect(() => {
    if (mediaType === 'video' || !supportsSourceMonitor(mediaType)) return
    let cancelled = false
    setBlobStatus('loading')
    resolveMediaUrl(mediaId)
      .then((url) => {
        if (cancelled) return
        if (url) {
          setBlobUrl(url)
          setBlobStatus('ready')
        } else {
          setBlobUrl('')
          setBlobStatus('offline')
        }
      })
      .catch(() => {
        if (!cancelled) {
          setBlobUrl('')
          setBlobStatus('offline')
        }
      })
    return () => {
      cancelled = true
    }
  }, [mediaId, mediaType])

  if (!media || !supportsSourceMonitor(mediaType)) return null

  const fps = media.fps || 30
  const mediaWidth = media.width || 640
  const mediaHeight = media.height || 360
  const durationInFrames = mediaType === 'image' ? 1 : mediaSourceFrames(media)
  const shared: SourceMonitorSharedProps = {
    mediaId,
    mediaType,
    hasAudio: mediaType === 'video' && !!media.audioCodec,
    fileName: media.fileName,
    mediaDuration: media.duration,
    mediaFps: media.fps,
    mediaWidth,
    mediaHeight,
    durationInFrames,
    fps,
    variant,
    interactive,
    seekFrame,
    onClose,
  }

  const fileOnDisk = resolveMediaFilePath(media, getWorkspaceRoot()) !== null
  const handleOffline =
    media.storageType === 'handle' && (isBroken || (mediaType !== 'video' && blobStatus === 'offline'))
  const engineKind = sourceMonitorEngineKind(mediaType, {
    viewers: Boolean(getHostBridge()?.viewers),
    fileOnDisk,
  })
  if (engineKind === 'viewer' && !(media.storageType === 'handle' && !getHostBridge()?.viewers)) {
    return <NativeSourceMonitor media={media} src={blobUrl} isOffline={isBroken} {...shared} />
  }

  return (
    <PlayerEmitterProvider>
      <ClockBridgeProvider fps={fps} durationInFrames={durationInFrames} onVolumeChange={() => {}}>
        <VideoConfigProvider
          fps={fps}
          width={mediaWidth}
          height={mediaHeight}
          durationInFrames={durationInFrames}
        >
          <ClockSourceMonitor
            src={blobUrl}
            offline={handleOffline || isBroken || blobStatus === 'offline'}
            {...shared}
          />
        </VideoConfigProvider>
      </ClockBridgeProvider>
    </PlayerEmitterProvider>
  )
})

interface SourceMonitorSharedProps {
  mediaId: string
  mediaType: 'video' | 'audio' | 'image' | 'lottie'
  hasAudio: boolean
  fileName: string
  mediaDuration: number
  mediaFps: number | undefined
  mediaWidth: number
  mediaHeight: number
  durationInFrames: number
  fps: number
  variant: 'panel' | 'program'
  interactive: boolean
  seekFrame: number | null
  onClose?: () => void
}

/**
 * Video and audio: the native `source` media viewer plays the file (audio with no picture, under its waveform), so
 * J/K/L shuttle both ways with sound. Wraps `host.viewers.open` so a timed-out, failed, or superseded open always
 * reaps any late-arriving viewer handle cleanly instead of leaving an orphaned native viewer.
 */
function NativeSourceMonitor({
  media,
  src,
  isOffline,
  ...shared
}: SourceMonitorSharedProps & { media: MediaMetadata; src: string; isOffline: boolean }) {
  const { t } = useTranslation()
  const rawHost = getHostBridge()
  const mountedRef = useRef(true)
  const openSeqRef = useRef(0)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      openSeqRef.current += 1
    }
  }, [])
  const host = useMemo(() => {
    if (!rawHost?.viewers) return rawHost
    const baseViewers = rawHost.viewers
    return {
      ...rawHost,
      viewers: {
        ...baseViewers,
        open: (key: Parameters<typeof baseViewers.open>[0], spec: Parameters<typeof baseViewers.open>[1]) => {
          const seq = ++openSeqRef.current
          return baseViewers.open(key, spec).then(
            (info) => {
              if (!mountedRef.current || seq !== openSeqRef.current) {
                void baseViewers.close(key).catch(() => {})
              }
              return info
            },
            (err: unknown) => {
              // If the open timed out or failed mid-flight, request a clean close so no viewer handle leaks.
              if (seq === openSeqRef.current || !mountedRef.current) {
                void baseViewers.close(key).catch(() => {})
              }
              throw err
            },
          )
        },
        close: (key: Parameters<typeof baseViewers.close>[0]) => {
          openSeqRef.current += 1
          return baseViewers.close(key)
        },
      },
    }
  }, [rawHost])
  const engine = useMemo(
    () =>
      createSourceViewerEngine(host?.viewers, 'source', (event, data) =>
        host?.diagnostics?.emit?.('renderer', event, data),
      ),
    [host],
  )
  const { mediaId, fps, durationInFrames } = shared
  const audio = shared.mediaType === 'audio'
  const renderPicture = useCallback(
    (fit: PixelSize, transport: SourceTransport) => {
      if (isOffline) {
        return (
          <div className="flex h-full flex-col items-center justify-center gap-1 px-4 text-center">
            <span className="text-sm text-muted-foreground">{t('preview.mediaOffline.title')}</span>
            <span className="text-xs text-muted-foreground/70">{t('preview.mediaOffline.relink')}</span>
          </div>
        )
      }
      return (
        <SourceViewerPicture
          host={host}
          engine={engine}
          media={media}
          mediaType={audio ? 'audio' : 'video'}
          fit={fit}
          mode={transport.mode}
        >
          {audio ? (
            <TransportAudioPicture
              mediaId={mediaId}
              src={src}
              fps={fps}
              durationInFrames={durationInFrames}
              transport={transport}
            />
          ) : null}
        </SourceViewerPicture>
      )
    },
    [audio, durationInFrames, engine, fps, host, isOffline, media, mediaId, src, t],
  )
  return <SourceMonitorInner {...shared} engine={engine} renderPicture={renderPicture} />
}

/** An audio file's waveform with the playhead on the transport's frame; a click seeks the transport. */
function TransportAudioPicture({
  mediaId,
  src,
  fps,
  durationInFrames,
  transport,
}: {
  mediaId: string
  src: string
  fps: number
  durationInFrames: number
  transport: SourceTransport
}) {
  const { dispatch, getFrame, onFrameChange } = transport
  const [frame, setFrame] = useState(getFrame)
  useEffect(() => {
    setFrame(getFrame())
    return onFrameChange(setFrame)
  }, [getFrame, onFrameChange])
  const safeFps = Math.max(1, fps)
  const handleSeekSeconds = useCallback(
    (seconds: number) =>
      dispatch({
        type: 'seek',
        frame: Math.max(0, Math.min(durationInFrames - 1, Math.round(seconds * safeFps))),
      }),
    [dispatch, durationInFrames, safeFps],
  )
  return (
    <SourceAudioPicture
      mediaId={mediaId}
      src={src}
      durationSeconds={durationInFrames / safeFps}
      currentTimeSeconds={frame / safeFps}
      onSeekSeconds={handleSeekSeconds}
    />
  )
}

/** Images, Lottie, and audio without native viewers: the rAF source clock drives `SourceComposition`. */
function ClockSourceMonitor({
  src,
  offline,
  ...shared
}: SourceMonitorSharedProps & { src: string; offline: boolean }) {
  const { t } = useTranslation()
  const clock = useClock()
  const engine = useMemo(() => createClockTransportEngine(clock), [clock])
  const { mediaId, mediaType, mediaWidth, mediaHeight } = shared
  const renderPicture = useCallback(
    (fit: PixelSize, transport: SourceTransport) => {
      if (offline) {
        return (
          <div className="flex h-full flex-col items-center justify-center gap-1 px-4 text-center">
            <span className="text-sm text-muted-foreground">{t('preview.mediaOffline.title')}</span>
            <span className="text-xs text-muted-foreground/70">{t('preview.mediaOffline.relink')}</span>
          </div>
        )
      }
      if (!src) {
        return (
          <div className="flex items-center justify-center h-full text-sm text-muted-foreground">
            {t('preview.mediaOffline.loading')}
          </div>
        )
      }
      const unscaled = mediaType === 'audio'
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
          <div
            style={{
              transformOrigin: 'top left',
              width: unscaled ? fit.width : mediaWidth,
              height: unscaled ? fit.height : mediaHeight,
              transform: unscaled
                ? 'none'
                : `scale(${fit.width / mediaWidth}, ${fit.height / mediaHeight})`,
            }}
          >
            <SourceComposition
              mediaId={mediaId}
              src={src}
              mediaType={mediaType}
              onSeekFrame={(frame) => transport.dispatch({ type: 'seek', frame })}
            />
          </div>
        </div>
      )
    },
    [mediaHeight, mediaId, mediaType, mediaWidth, offline, src, t],
  )
  return <SourceMonitorInner {...shared} engine={engine} renderPicture={renderPicture} />
}

/**
 * The monitor's picture area: measures the space left by the panel padding and hands `children` the media's fitted,
 * pixel-snapped CSS size. A collapsed area keeps the last size, so the picture (and an open viewer) survives it.
 * `overlay` sits over the top-left corner of the area.
 */
function SourcePictureArea({
  mediaWidth,
  mediaHeight,
  draggable,
  onDragStart,
  onDragEnd,
  overlay,
  children,
}: {
  mediaWidth: number
  mediaHeight: number
  draggable: boolean
  onDragStart?: (e: React.DragEvent) => void
  onDragEnd?: () => void
  overlay?: ReactNode
  children: (fit: PixelSize) => ReactNode
}) {
  const containerRef = useRef<HTMLDivElement>(null)
  const editorDensity = useSettingsStore((s) => s.editorDensity)
  const previewPadding = getEditorLayout(editorDensity).previewPadding
  const [fit, setFit] = useState<PixelSize | null>(null)

  const updateLayout = useCallback(() => {
    const container = containerRef.current
    if (!container) return
    const cw = Math.max(0, container.clientWidth - previewPadding)
    const ch = Math.max(0, container.clientHeight - previewPadding)
    if (cw <= 0 || ch <= 0) return
    const scale = Math.min(cw / mediaWidth, ch / mediaHeight)
    const snapped = getPreviewPixelSnapSize(
      { width: mediaWidth * scale, height: mediaHeight * scale },
      getDevicePixelRatio(),
    )
    setFit((previous) =>
      previous && previous.width === snapped.width && previous.height === snapped.height
        ? previous
        : snapped,
    )
  }, [mediaHeight, mediaWidth, previewPadding])

  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    let rafId: number | null = null
    let lastUpdateTs = 0
    const schedule = () => {
      if (rafId !== null) return
      rafId = requestAnimationFrame(() => {
        const now = performance.now()
        if (now - lastUpdateTs < SOURCE_MONITOR_RESIZE_MIN_UPDATE_MS) {
          rafId = requestAnimationFrame(() => {
            rafId = null
            lastUpdateTs = performance.now()
            updateLayout()
          })
          return
        }

        rafId = null
        lastUpdateTs = now
        updateLayout()
      })
    }
    const obs = new ResizeObserver(schedule)
    obs.observe(el)
    updateLayout()
    return () => {
      obs.disconnect()
      if (rafId !== null) cancelAnimationFrame(rafId)
    }
  }, [updateLayout])

  return (
    <div
      ref={containerRef}
      className="flex-1 min-h-0 relative overflow-hidden bg-video-preview-background"
      data-testid="source-monitor-picture"
      draggable={draggable}
      onDragStart={onDragStart}
      onDragEnd={onDragEnd}
    >
      {fit ? children(fit) : null}
      {overlay ? <div className="pointer-events-none absolute left-2 top-2 z-10">{overlay}</div> : null}
    </div>
  )
}

interface SourceMonitorInnerProps extends SourceMonitorSharedProps {
  engine: SourceTransportEngine
  renderPicture: (fit: PixelSize, transport: SourceTransport) => ReactNode
}

function SourceMonitorInner({
  mediaId,
  mediaType,
  hasAudio,
  fileName,
  mediaDuration,
  mediaFps,
  mediaWidth,
  mediaHeight,
  durationInFrames,
  fps,
  variant,
  interactive,
  seekFrame,
  onClose,
  engine,
  renderPicture,
}: SourceMonitorInnerProps) {
  const { t } = useTranslation()
  const lastFrame = Math.max(0, durationInFrames - 1)
  const rawWindow = useSourcePlayerStore((s) => (interactive ? (s.activeWindow ?? null) : null))
  const windowStart = rawWindow ? Math.min(rawWindow.start, lastFrame) : null
  const windowEnd = rawWindow ? Math.min(rawWindow.end, durationInFrames) : null
  const activeWindow = useMemo(
    () =>
      windowStart !== null && windowEnd !== null ? { start: windowStart, end: windowEnd } : null,
    [windowStart, windowEnd],
  )
  const win = useMemo(
    () => resolveSourceWindow(activeWindow, durationInFrames),
    [activeWindow, durationInFrames],
  )
  const winRef = useRef(win)
  winRef.current = win
  const getBounds = useCallback((): SourceTransportBounds => {
    const { inPoint, outPoint } = useSourcePlayerStore.getState()
    return {
      window: winRef.current,
      inPoint: interactive ? inPoint : null,
      outPoint: interactive ? outPoint : null,
    }
  }, [interactive])
  const transport = useSourceTransport(engine, getBounds)
  const dispatchTransport = transport.dispatch
  const { mode } = transport
  const shuttleActive = mode.kind === 'reverse' || (mode.kind === 'forward' && mode.shuttle)
  const shuttleRate = mode.kind === 'forward' ? mode.rate : mode.kind === 'reverse' ? -mode.speed : 0

  useEffect(() => {
    if (!interactive) return
    return useSourcePlayerStore.subscribe((state, previous) => {
      if (state.previewSourceFrame !== previous.previewSourceFrame) {
        dispatchTransport({ type: 'preview', frame: state.previewSourceFrame })
      }
    })
  }, [dispatchTransport, interactive])

  const setHoveredPanel = useSourcePlayerStore((s) => s.setHoveredPanel)
  const setPlayerMethods = useSourcePlayerStore((s) => s.setPlayerMethods)

  useEffect(() => {
    if (!interactive) return
    return () => {
      setHoveredPanel(null)
      setPlayerMethods(null)
    }
  }, [interactive, setHoveredPanel, setPlayerMethods])

  const wrapperRef = useRef<HTMLDivElement>(null)
  const hadFocusRef = useRef(false)

  const handleCreateSubclip = useCallback(() => {
    if (!interactive) return
    const { inPoint: ip, outPoint: op, activeWindow: aw } = useSourcePlayerStore.getState()
    const made = createSubclipFromMarks({
      mediaId,
      fileName,
      parent: { duration: mediaDuration, fps: mediaFps },
      marks: { in: ip ?? null, out: op ?? null },
      window: resolveSourceWindow(aw ?? null, durationInFrames),
    })
    if (made) {
      useTimelineSettingsStore.getState().markDirty()
      toast.success(
        t('editor.sourceMonitor.subclipCreated', {
          name: made.name,
          defaultValue: 'Subclip created: {{name}}',
        }),
      )
    } else {
      toast.warning(
        t('editor.sourceMonitor.markFirst', { defaultValue: 'Mark an In or Out point first' }),
      )
    }
  }, [durationInFrames, fileName, interactive, mediaDuration, mediaFps, mediaId, t])

  const inMark = useSourcePlayerStore((s) => (interactive ? (s.inPoint ?? null) : null))
  const outMark = useSourcePlayerStore((s) => (interactive ? (s.outPoint ?? null) : null))
  const openSubclipId = useSourcePlayerStore((s) =>
    interactive ? (s.activeSubclipId ?? null) : null,
  )
  const openSubclipName = useSubclipsStore((s) =>
    openSubclipId ? s.subclips.find((entry) => entry.id === openSubclipId)?.name : undefined,
  )
  const dragCleanupRef = useRef<(() => void) | null>(null)
  const cleanupDrag = useCallback(() => {
    if (!dragCleanupRef.current) return
    dragCleanupRef.current()
    dragCleanupRef.current = null
    clearMediaDragData()
  }, [])
  useEffect(() => cleanupDrag, [cleanupDrag])
  const rangeDraggable = interactive && (inMark !== null || outMark !== null)
  const handlePictureDragStart = useCallback(
    (e: React.DragEvent) => {
      const state = useSourcePlayerStore.getState()
      const subclip = state.activeSubclipId
        ? (useSubclipsStore
            .getState()
            .subclips.find((entry) => entry.id === state.activeSubclipId) ?? null)
        : null
      const payload = buildMonitorDragPayload({
        mediaId,
        mediaType,
        fileName,
        fps,
        marks: { in: state.inPoint ?? null, out: state.outPoint ?? null },
        window: resolveSourceWindow(state.activeWindow ?? null, durationInFrames),
        subclip,
      })
      if (!payload) {
        e.preventDefault()
        return
      }
      cleanupDrag()
      e.dataTransfer.effectAllowed = 'copy'
      e.dataTransfer.setData('application/json', JSON.stringify(payload))
      setMediaDragData(payload)
      const onEnd = () => cleanupDrag()
      const onDrop = () => {
        window.setTimeout(cleanupDrag, 0)
      }
      window.addEventListener('dragend', onEnd, true)
      document.addEventListener('drop', onDrop, true)
      window.addEventListener('blur', onEnd)
      dragCleanupRef.current = () => {
        window.removeEventListener('dragend', onEnd, true)
        document.removeEventListener('drop', onDrop, true)
        window.removeEventListener('blur', onEnd)
      }
    },
    [cleanupDrag, durationInFrames, fileName, fps, mediaId, mediaType],
  )

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (!interactive) return
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return
      const { currentSourceFrame, setInPoint, setOutPoint, clearInOutPoints, activeWindow } =
        useSourcePlayerStore.getState()
      const win = resolveSourceWindow(activeWindow ?? null, durationInFrames)
      if (e.key === 'i' || e.key === 'I') {
        e.preventDefault()
        e.stopPropagation()
        setInPoint(clampInMark(currentSourceFrame, win))
      } else if (e.key === 'o' || e.key === 'O') {
        e.preventDefault()
        e.stopPropagation()
        setOutPoint(
          clampOutMark(getExclusiveSourceOutPoint(currentSourceFrame, durationInFrames), win),
        )
      } else if (e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && e.code === 'KeyS') {
        e.preventDefault()
        e.stopPropagation()
        handleCreateSubclip()
      } else if (e.altKey && (e.key === 'x' || e.key === 'X')) {
        e.preventDefault()
        e.stopPropagation()
        clearInOutPoints()
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- handleCreateSubclip is declared above and stable per its own deps
    [durationInFrames, interactive, handleCreateSubclip],
  )

  const handleMouseEnter = useCallback(() => {
    if (!interactive) return
    setHoveredPanel('source')
    const active = document.activeElement
    if (active === document.body || wrapperRef.current?.contains(active)) {
      wrapperRef.current?.focus()
      hadFocusRef.current = true
    }
  }, [interactive, setHoveredPanel])

  const handleMouseLeave = useCallback(() => {
    if (!interactive) return
    setHoveredPanel(null)
    if (hadFocusRef.current) {
      wrapperRef.current?.blur()
      hadFocusRef.current = false
    }
  }, [interactive, setHoveredPanel])

  return (
    <div
      ref={wrapperRef}
      tabIndex={-1}
      className="flex-1 flex flex-col min-w-0 outline-none"
      onMouseEnter={handleMouseEnter}
      onMouseLeave={handleMouseLeave}
      onKeyDown={handleKeyDown}
    >
      {variant === 'panel' && (
        <div
          className="border-b border-border flex items-center px-3 justify-between shrink-0"
          style={{ height: EDITOR_LAYOUT_CSS_VALUES.previewSplitHeaderHeight }}
        >
          <span className="text-xs text-muted-foreground truncate">
            {t('editor.sourceMonitor.title', { name: fileName })}
            {openSubclipName ? ` / ${openSubclipName}` : ''}
          </span>
          <button
            onClick={onClose}
            className="p-1 rounded hover:bg-muted transition-colors shrink-0"
            aria-label={t('editor.sourceMonitor.close')}
          >
            <X className="w-3.5 h-3.5 text-muted-foreground" />
          </button>
        </div>
      )}

      {/* Video area - same gradient bg as composition panel */}
      <SourcePictureArea
        mediaWidth={mediaWidth}
        mediaHeight={mediaHeight}
        draggable={rangeDraggable}
        onDragStart={rangeDraggable ? handlePictureDragStart : undefined}
        onDragEnd={rangeDraggable ? cleanupDrag : undefined}
        overlay={shuttleActive ? <ShuttleIndicator active playbackRate={shuttleRate} /> : null}
      >
        {(fit) => renderPicture(fit, transport)}
      </SourcePictureArea>

      {/* Controls bar - same height as program monitor */}
      <SourcePlaybackControls
        durationInFrames={durationInFrames}
        fps={fps}
        mediaType={mediaType}
        hasAudio={hasAudio}
        interactive={interactive}
        seekFrame={seekFrame}
        transport={transport}
        activeWindow={activeWindow}
        win={win}
        onCreateSubclip={handleCreateSubclip}
      />
    </div>
  )
}

function SourcePlaybackControls({
  durationInFrames,
  fps,
  mediaType,
  hasAudio,
  interactive,
  seekFrame,
  transport,
  activeWindow,
  win,
  onCreateSubclip,
}: {
  onCreateSubclip: () => void
  durationInFrames: number
  fps: number
  mediaType: 'video' | 'audio' | 'image' | 'lottie'
  hasAudio: boolean
  interactive: boolean
  seekFrame: number | null
  transport: SourceTransport
  /** The open subclip's frames, or `null` for the whole file. */
  activeWindow: SourceWindow | null
  /** The playable frames: `activeWindow`, else the whole file. */
  win: SourceWindow
}) {
  const { t } = useTranslation()
  const { mode, dispatch, getFrame, isPlaying, onFrameChange } = transport
  const playing = mode.kind !== 'paused'
  const lastFrame = Math.max(0, durationInFrames - 1)
  const windowStart = activeWindow?.start ?? null
  const windowEnd = activeWindow?.end ?? null
  const winRef = useRef(win)
  winRef.current = win
  const winStart = win.start
  const winLast = Math.max(win.start, win.end - 1)
  const winLength = Math.max(1, win.end - win.start)
  const tracks = useItemsStore((s) => s.tracks)
  const activeTrackId = useSelectionStore((s) => s.activeTrackId)
  const sourcePatchVideoEnabled = useEditorStore((s) => s.sourcePatchVideoEnabled)
  const sourcePatchAudioEnabled = useEditorStore((s) => s.sourcePatchAudioEnabled)
  const sourcePatchVideoTrackId = useEditorStore((s) => s.sourcePatchVideoTrackId)
  const sourcePatchAudioTrackId = useEditorStore((s) => s.sourcePatchAudioTrackId)
  const setSourcePatchVideoTrackId = useEditorStore((s) => s.setSourcePatchVideoTrackId)
  const setSourcePatchAudioTrackId = useEditorStore((s) => s.setSourcePatchAudioTrackId)
  const toggleSourcePatchVideoEnabled = useEditorStore((s) => s.toggleSourcePatchVideoEnabled)
  const toggleSourcePatchAudioEnabled = useEditorStore((s) => s.toggleSourcePatchAudioEnabled)
  const currentFrameRef = useRef(getFrame())
  const progressRef = useRef<HTMLDivElement>(null)
  const currentTimeRef = useRef<HTMLSpanElement>(null)
  const [showFrames, setShowFrames] = useState(false)
  const showFramesRef = useRef(showFrames)
  showFramesRef.current = showFrames

  const frameDigits = Math.max(durationInFrames.toString().length, 1)

  const formatFrameNumber = useCallback(
    (f: number) => f.toString().padStart(frameDigits, '0'),
    [frameDigits],
  )

  const formatTime = useCallback(
    (f: number) => (showFramesRef.current ? formatFrameNumber(f) : formatTimecodeCompact(f, fps)),
    [fps, formatFrameNumber],
  )

  const clearPreviewSourceFrame = useCallback(() => {
    if (interactive) {
      useSourcePlayerStore.getState().setPreviewSourceFrame(null)
    }
  }, [interactive])

  const updateFrameDisplay = useCallback(
    (frame: number) => {
      currentFrameRef.current = frame
      if (interactive) {
        useSourcePlayerStore.getState().setCurrentSourceFrame(frame)
      }
      if (progressRef.current) {
        const w = winRef.current
        const span = Math.max(w.start, w.end - 1) - w.start
        const progress = span > 0 ? ((frame - w.start) / span) * 100 : 0
        progressRef.current.style.width = `${progress}%`
      }
      if (currentTimeRef.current) {
        currentTimeRef.current.textContent = showFramesRef.current
          ? formatFrameNumber(frame)
          : formatTimecodeCompact(frame, fps)
      }
    },
    [fps, formatFrameNumber, interactive],
  )

  /** Commits `rawFrame` (stopping playback), then drops any scrub preview so the picture lands on the commit. */
  const commitSourceSeek = useCallback(
    (rawFrame: number) => {
      dispatch({ type: 'seek', frame: rawFrame })
      clearPreviewSourceFrame()
      updateFrameDisplay(getFrame())
    },
    [clearPreviewSourceFrame, dispatch, getFrame, updateFrameDisplay],
  )

  const stepFrames = useCallback(
    (frames: number) => {
      dispatch({ type: 'step', frames })
      clearPreviewSourceFrame()
      updateFrameDisplay(getFrame())
    },
    [clearPreviewSourceFrame, dispatch, getFrame, updateFrameDisplay],
  )

  const togglePlayback = useCallback(() => {
    const previewFrame = isPlaying() ? null : useSourcePlayerStore.getState().previewSourceFrame
    if (previewFrame !== null) commitSourceSeek(previewFrame)
    dispatch({ type: 'toggle' })
  }, [commitSourceSeek, dispatch, isPlaying])

  useEffect(() => {
    if (!interactive) return
    const setPlayerMethods = useSourcePlayerStore.getState().setPlayerMethods
    setPlayerMethods({
      toggle: togglePlayback,
      pause: () => dispatch({ type: 'stop' }),
      isPlaying,
      shuttleForward: () => dispatch({ type: 'shuttleForward' }),
      shuttleReverse: () => dispatch({ type: 'shuttleReverse' }),
      seek: commitSourceSeek,
      frameBack: (frames) => stepFrames(-frames),
      frameForward: (frames) => stepFrames(frames),
      getDurationInFrames: () => durationInFrames,
    })
    return () => {
      useSourcePlayerStore.getState().setPlayerMethods(null)
    }
  }, [commitSourceSeek, dispatch, durationInFrames, interactive, isPlaying, stepFrames, togglePlayback])

  useEffect(() => {
    updateFrameDisplay(getFrame())
    return onFrameChange(updateFrameDisplay)
  }, [getFrame, onFrameChange, updateFrameDisplay])

  useEffect(() => {
    if (windowStart === null) return
    commitSourceSeek(windowStart)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [windowStart, windowEnd])

  const pendingSeekFrame = useSourcePlayerStore((s) => s.pendingSeekFrame)
  useEffect(() => {
    if (!interactive) return
    if (pendingSeekFrame !== null) {
      commitSourceSeek(pendingSeekFrame)
      const store = useSourcePlayerStore.getState()
      store.setPendingSeekFrame(null)
      const shouldPlay = store.pendingPlay
      store.setPendingPlay(false)
      if (shouldPlay) dispatch({ type: 'play' })
    }
  }, [commitSourceSeek, dispatch, interactive, pendingSeekFrame])

  useEffect(() => {
    if (seekFrame === null) return
    commitSourceSeek(seekFrame)
  }, [commitSourceSeek, seekFrame])

  const inPoint = useSourcePlayerStore((s) => s.inPoint)
  const outPoint = useSourcePlayerStore((s) => s.outPoint)

  const barRef = useRef<HTMLDivElement>(null)
  const draggingRef = useRef(false)
  const onMoveRef = useRef<((ev: MouseEvent) => void) | null>(null)
  const onUpRef = useRef<(() => void) | null>(null)
  const pendingBarSeekFrameRef = useRef<number | null>(null)
  const pendingBarPointerXRef = useRef<number | null>(null)
  const barSeekRafRef = useRef<number | null>(null)
  const lastIssuedBarSeekFrameRef = useRef<number | null>(null)
  const scrubThrottleStateRef = useRef(
    createScrubThrottleState({
      frame: getFrame(),
      nowMs: performance.now(),
    }),
  )

  const frameFromBarX = useCallback(
    (clientX: number) => {
      const bar = barRef.current
      if (!bar) return null
      const rect = bar.getBoundingClientRect()
      if (rect.width <= 0) {
        return 0
      }
      const pct = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width))
      return winStart + Math.round(pct * (winLast - winStart))
    },
    [winLast, winStart],
  )

  const flushBarSeekFrame = useCallback(
    (frame: number) => {
      lastIssuedBarSeekFrameRef.current = frame
      commitSourceSeek(frame)
    },
    [commitSourceSeek],
  )

  const getBarPixelsPerSecond = useCallback(() => {
    const bar = barRef.current
    if (!bar || winLength <= 0 || fps <= 0) {
      return 0
    }

    return (bar.clientWidth * fps) / winLength
  }, [winLength, fps])

  const previewBarSeekFrame = useCallback(
    (frame: number) => {
      pendingBarSeekFrameRef.current = frame

      if (interactive) {
        useSourcePlayerStore.getState().setPreviewSourceFrame(frame)
      }
      if (currentFrameRef.current !== frame) {
        updateFrameDisplay(frame)
      }
    },
    [interactive, updateFrameDisplay],
  )

  const scheduleBarSeekFrame = useCallback(
    (frame: number, pointerX: number, force = false) => {
      pendingBarSeekFrameRef.current = frame
      pendingBarPointerXRef.current = pointerX

      if (force) {
        previewBarSeekFrame(frame)
        return
      }

      if (barSeekRafRef.current !== null) {
        return
      }

      barSeekRafRef.current = requestAnimationFrame(() => {
        barSeekRafRef.current = null
        const pendingFrame = pendingBarSeekFrameRef.current
        const pendingPointerX = pendingBarPointerXRef.current
        if (pendingFrame === null || pendingPointerX === null) {
          return
        }

        if (
          shouldCommitScrubFrame({
            state: scrubThrottleStateRef.current,
            pointerX: pendingPointerX,
            targetFrame: pendingFrame,
            pixelsPerSecond: getBarPixelsPerSecond(),
            nowMs: performance.now(),
          })
        ) {
          previewBarSeekFrame(pendingFrame)
        }
      })
    },
    [getBarPixelsPerSecond, previewBarSeekFrame],
  )

  const handleBarMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault()
      e.stopPropagation()
      draggingRef.current = true
      if (isPlaying()) dispatch({ type: 'stop' })
      const initialFrame = frameFromBarX(e.clientX)
      if (initialFrame !== null) {
        scrubThrottleStateRef.current = createScrubThrottleState({
          pointerX: e.clientX,
          frame: initialFrame,
          nowMs: performance.now(),
        })
        scheduleBarSeekFrame(initialFrame, e.clientX, true)
      }
      const onMove = (ev: MouseEvent) => {
        if (!draggingRef.current) return
        const nextFrame = frameFromBarX(ev.clientX)
        if (nextFrame !== null) {
          scheduleBarSeekFrame(nextFrame, ev.clientX)
        }
      }
      const onUp = () => {
        const pendingFrame = pendingBarSeekFrameRef.current
        draggingRef.current = false
        pendingBarSeekFrameRef.current = null
        pendingBarPointerXRef.current = null
        if (barSeekRafRef.current !== null) {
          cancelAnimationFrame(barSeekRafRef.current)
          barSeekRafRef.current = null
        }
        if (pendingFrame !== null) {
          flushBarSeekFrame(pendingFrame)
        }
        if (onMoveRef.current) {
          document.removeEventListener('mousemove', onMoveRef.current)
          onMoveRef.current = null
        }
        if (onUpRef.current) {
          document.removeEventListener('mouseup', onUpRef.current)
          onUpRef.current = null
        }
      }
      onMoveRef.current = onMove
      onUpRef.current = onUp
      document.addEventListener('mousemove', onMove)
      document.addEventListener('mouseup', onUp)
    },
    [dispatch, flushBarSeekFrame, frameFromBarX, isPlaying, scheduleBarSeekFrame],
  )

  useEffect(() => {
    return () => {
      pendingBarSeekFrameRef.current = null
      pendingBarPointerXRef.current = null
      lastIssuedBarSeekFrameRef.current = null
      if (barSeekRafRef.current !== null) {
        cancelAnimationFrame(barSeekRafRef.current)
        barSeekRafRef.current = null
      }
      if (onMoveRef.current) {
        document.removeEventListener('mousemove', onMoveRef.current)
        onMoveRef.current = null
      }
      if (onUpRef.current) {
        document.removeEventListener('mouseup', onUpRef.current)
        onUpRef.current = null
      }
      draggingRef.current = false
    }
  }, [])

  const inPct = interactive
    ? getSourcePointPercent(inPoint === null ? null : inPoint - winStart, winLength)
    : null
  const outPct = interactive
    ? getSourcePointPercent(outPoint === null ? null : outPoint - winStart, winLength)
    : null

  const ioStripRef = useRef<HTMLDivElement>(null)
  const { width: ioStripWidth, measureRef: ioStripMeasureRef } = useMeasuredWidth(ioStripRef)
  const ioDragCleanupRef = useRef<(() => void) | null>(null)

  const pointFromStripX = useCallback(
    (clientX: number) => {
      const strip = ioStripRef.current
      if (!strip) return 0
      const rect = strip.getBoundingClientRect()
      if (rect.width <= 0) return 0
      return winStart + getSourceStripPointFromRatio((clientX - rect.left) / rect.width, winLength)
    },
    [winLength, winStart],
  )

  const handleIODragStart = useCallback(
    (e: React.PointerEvent, type: 'in' | 'out') => {
      const store = useSourcePlayerStore.getState
      const originalCursor = document.body.style.cursor
      const cleanup = beginIoPointerDrag(
        e,
        (clientX) => {
          const point = pointFromStripX(clientX)
          if (type === 'in') {
            const outRel = store().outPoint === null ? null : store().outPoint! - winStart
            const nextIn =
              winStart + clampDraggedSourceInPoint(point - winStart, outRel, winLast - winStart)
            store().setInPoint(nextIn)
            store().setPreviewSourceFrame(nextIn)
            return formatTime(nextIn)
          }
          const inRel = store().inPoint === null ? null : store().inPoint! - winStart
          const nextOut = winStart + clampDraggedSourceOutPoint(point - winStart, inRel, winLength)
          store().setOutPoint(nextOut)
          store().setPreviewSourceFrame(Math.max(0, nextOut - 1))
          return formatTime(nextOut)
        },
        () => {
          document.body.style.cursor = originalCursor
          store().setPreviewSourceFrame(null)
          ioDragCleanupRef.current = null
        },
      )
      if (!cleanup) return
      document.body.style.cursor = 'col-resize'
      ioDragCleanupRef.current = cleanup
    },
    [winLast, winLength, winStart, pointFromStripX, formatTime],
  )

  const handleIORangeDragStart = useCallback(
    (e: React.PointerEvent) => {
      const store = useSourcePlayerStore.getState
      const startIn = store().inPoint
      const startOut = store().outPoint
      if (startIn === null || startOut === null) return
      const startPoint = pointFromStripX(e.clientX)
      const originalCursor = document.body.style.cursor
      const cleanup = beginIoPointerDrag(
        e,
        (clientX) => {
          const delta = pointFromStripX(clientX) - startPoint
          const rel = shiftSourceIoRange(startIn - winStart, startOut - winStart, delta, winLength)
          const nextRange = {
            inPoint: rel.inPoint + winStart,
            outPoint: rel.outPoint + winStart,
          }
          store().setInPoint(nextRange.inPoint)
          store().setOutPoint(nextRange.outPoint)
          store().setPreviewSourceFrame(nextRange.inPoint)
          return `${formatTime(nextRange.inPoint)} → ${formatTime(nextRange.outPoint)}`
        },
        () => {
          document.body.style.cursor = originalCursor
          store().setPreviewSourceFrame(null)
          ioDragCleanupRef.current = null
        },
      )
      if (!cleanup) return
      document.body.style.cursor = 'grabbing'
      ioDragCleanupRef.current = cleanup
    },
    [winLength, winStart, pointFromStripX, formatTime],
  )

  useEffect(() => {
    return () => ioDragCleanupRef.current?.()
  }, [])

  const ioDuration =
    interactive && inPoint !== null && outPoint !== null ? formatTime(outPoint - inPoint) : null

  const handleMarkIn = useCallback(() => {
    useSourcePlayerStore.getState().setInPoint(clampInMark(currentFrameRef.current, winRef.current))
  }, [])

  const handleMarkOut = useCallback(() => {
    useSourcePlayerStore
      .getState()
      .setOutPoint(
        clampOutMark(
          getExclusiveSourceOutPoint(currentFrameRef.current, durationInFrames),
          winRef.current,
        ),
      )
  }, [durationInFrames])

  const handleClearIO = useCallback(() => {
    useSourcePlayerStore.getState().clearInOutPoints()
  }, [])

  const handleReplaySegment = useCallback(() => {
    clearPreviewSourceFrame()
    dispatch({ type: 'playInToOut' })
  }, [clearPreviewSourceFrame, dispatch])

  const handleGoToStart = useCallback(() => {
    commitSourceSeek(winRef.current.start)
  }, [commitSourceSeek])

  const handleStepBack = useCallback(() => stepFrames(-1), [stepFrames])

  const handleStepForward = useCallback(() => stepFrames(1), [stepFrames])

  const handleGoToEnd = useCallback(() => {
    commitSourceSeek(winRef.current.end - 1)
  }, [commitSourceSeek])

  const activeTrack = useMemo(
    () => (activeTrackId ? (tracks.find((track) => track.id === activeTrackId) ?? null) : null),
    [activeTrackId, tracks],
  )
  const selectedVideoTrack = useMemo(
    () =>
      sourcePatchVideoTrackId
        ? (tracks.find((track) => track.id === sourcePatchVideoTrackId) ?? null)
        : null,
    [sourcePatchVideoTrackId, tracks],
  )
  const selectedAudioTrack = useMemo(
    () =>
      sourcePatchAudioTrackId
        ? (tracks.find((track) => track.id === sourcePatchAudioTrackId) ?? null)
        : null,
    [sourcePatchAudioTrackId, tracks],
  )
  const videoDestinationOptions = useMemo(
    () => getPatchDestinationOptions(tracks, 'video'),
    [tracks],
  )
  const audioDestinationOptions = useMemo(
    () => getPatchDestinationOptions(tracks, 'audio'),
    [tracks],
  )

  useEffect(() => {
    if (!interactive || !activeTrackId || !activeTrack || activeTrack.locked) {
      return
    }

    const currentState = useEditorStore.getState()
    const hasVideoDestination = isPatchDestinationTrack(
      tracks.find((track) => track.id === currentState.sourcePatchVideoTrackId) ?? null,
      'video',
    )
    const hasAudioDestination = isPatchDestinationTrack(
      tracks.find((track) => track.id === currentState.sourcePatchAudioTrackId) ?? null,
      'audio',
    )
    const activeTrackKind = getTrackKind(activeTrack)
    if (activeTrackKind === 'audio') {
      if (!hasAudioDestination) {
        setSourcePatchAudioTrackId(activeTrackId)
      }
      return
    }

    if (activeTrackKind === 'video') {
      if (!hasVideoDestination) {
        setSourcePatchVideoTrackId(activeTrackId)
      }
      return
    }

    if (mediaType === 'audio' && !hasAudioDestination) {
      setSourcePatchAudioTrackId(activeTrackId)
    } else if (mediaType !== 'audio' && !hasVideoDestination) {
      setSourcePatchVideoTrackId(activeTrackId)
    }
  }, [
    activeTrack,
    activeTrackId,
    interactive,
    mediaType,
    setSourcePatchAudioTrackId,
    setSourcePatchVideoTrackId,
    tracks,
  ])

  const patchTargetPreview = useMemo(() => {
    const resolvedTargets = resolveSourceEditTrackTargets({
      tracks,
      activeTrackId,
      preferredVideoTrackId: sourcePatchVideoTrackId,
      preferredAudioTrackId: sourcePatchAudioTrackId,
      mediaType,
      hasAudio,
      patchVideo: sourcePatchVideoEnabled,
      patchAudio: sourcePatchAudioEnabled,
      preferredTrackHeight:
        activeTrack?.height ??
        selectedVideoTrack?.height ??
        selectedAudioTrack?.height ??
        tracks[0]?.height ??
        64,
    })

    if (!resolvedTargets) {
      return {
        videoTargetName: null,
        audioTargetName: null,
        status: null,
      }
    }

    const resolvedTracks = resolvedTargets.tracks
    return {
      videoTargetName: resolvedTargets.videoTrackId
        ? (resolvedTracks.find((track) => track.id === resolvedTargets.videoTrackId)?.name ?? null)
        : null,
      audioTargetName: resolvedTargets.audioTrackId
        ? (resolvedTracks.find((track) => track.id === resolvedTargets.audioTrackId)?.name ?? null)
        : null,
      status: null,
    }
  }, [
    activeTrack,
    activeTrackId,
    hasAudio,
    mediaType,
    selectedAudioTrack,
    selectedVideoTrack,
    sourcePatchAudioEnabled,
    sourcePatchAudioTrackId,
    sourcePatchVideoEnabled,
    sourcePatchVideoTrackId,
    tracks,
  ])

  const videoDestinationLabel =
    selectedVideoTrack?.name ?? patchTargetPreview.videoTargetName ?? t('editor.sourceMonitor.auto')
  const audioDestinationLabel =
    selectedAudioTrack?.name ?? patchTargetPreview.audioTargetName ?? t('editor.sourceMonitor.auto')

  const patchHint = (enabled: boolean, target: string | null) =>
    enabled ? target ?? t('editor.sourceMonitor.on') : t('editor.sourceMonitor.off')
  const videoPatch = t('editor.sourceMonitor.videoPatch')
  const audioPatch = t('editor.sourceMonitor.audioPatch')
  const videoPatchTooltip = `${videoPatch} · ${patchHint(sourcePatchVideoEnabled, patchTargetPreview.videoTargetName)}`
  const audioPatchTooltip = `${audioPatch} · ${patchHint(sourcePatchAudioEnabled, patchTargetPreview.audioTargetName)}`
  const playLabel = t(playing ? 'editor.sourceMonitor.pause' : 'editor.sourceMonitor.play')

  return (
    <div className="@container flex flex-col shrink-0">
      {/* Seek bar row with I/O region above and editing buttons; on a narrow monitor the buttons wrap below the bar */}
      <div className="border-t border-border panel-header flex flex-wrap items-center gap-x-2 gap-y-1 px-4 py-0.5 min-h-7 shrink-0">
        <div className="flex-1 flex flex-col justify-center gap-0.5 min-w-32">
          {/* I/O region strip — styled like timeline I/O controls */}
          {interactive && (inPct !== null || outPct !== null) && (
            <div ref={ioStripMeasureRef} className="w-full h-2.5 relative shrink-0">
              {inPct !== null && outPct !== null && (
                <IoRangeStrip
                  left={`${inPct}%`}
                  width={`${outPct - inPct}%`}
                  height={SOURCE_IO_LANE_HEIGHT}
                  onDragStart={handleIORangeDragStart}
                />
              )}
              <IoRangeHandles
                inLeft={inPct !== null ? `${inPct}%` : null}
                outLeft={outPct !== null ? `${outPct}%` : null}
                spanPx={
                  inPct !== null && outPct !== null ? ((outPct - inPct) / 100) * ioStripWidth : null
                }
                laneHeight={SOURCE_IO_LANE_HEIGHT}
                onInDragStart={(e) => handleIODragStart(e, 'in')}
                onOutDragStart={(e) => handleIODragStart(e, 'out')}
              />
            </div>
          )}
          {/* Seek bar */}
          <div
            ref={barRef}
            data-testid="source-monitor-seek-bar"
            className="w-full h-1.5 bg-muted rounded cursor-pointer relative"
            onMouseDown={handleBarMouseDown}
          >
            <div
              ref={progressRef}
              className="absolute inset-y-0 left-0 bg-primary transition-none pointer-events-none rounded-l"
              style={{
                width: `${winLast > winStart ? ((currentFrameRef.current - winStart) / (winLast - winStart)) * 100 : 0}%`,
              }}
            />
          </div>
        </div>
        {interactive && (
          <div className="flex flex-wrap items-center gap-0.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  disabled={inPoint === null && outPoint === null}
                  onClick={handleReplaySegment}
                  aria-label={t('editor.sourceMonitor.playRange')}
                >
                  <Repeat className="w-3 h-3" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">{t('editor.sourceMonitor.playRange')}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  onClick={handleMarkIn}
                  aria-label={t('editor.sourceMonitor.markIn')}
                >
                  <ArrowLeftToLine className="w-3 h-3" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">{t('editor.sourceMonitor.markIn')}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  onClick={handleMarkOut}
                  aria-label={t('editor.sourceMonitor.markOut')}
                >
                  <ArrowRightToLine className="w-3 h-3" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">{t('editor.sourceMonitor.markOut')}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  disabled={inPoint === null && outPoint === null}
                  onClick={onCreateSubclip}
                  aria-label={t('editor.sourceMonitor.createSubclip', {
                    defaultValue: 'Create Subclip (Alt+S)',
                  })}
                >
                  <Scissors className="w-3 h-3" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">
                {inPoint === null && outPoint === null
                  ? t('editor.sourceMonitor.createSubclipNeedsMark', {
                      defaultValue: 'Create Subclip (Alt+S): mark an In or Out point first',
                    })
                  : t('editor.sourceMonitor.createSubclip', {
                      defaultValue: 'Create Subclip (Alt+S)',
                    })}
              </TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  onClick={handleClearIO}
                  aria-label={t('editor.sourceMonitor.clear')}
                >
                  <XCircle className="w-3 h-3" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">{t('editor.sourceMonitor.clear')}</TooltipContent>
            </Tooltip>
            <div className="w-px h-4 bg-border mx-0.5" />
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  onClick={() => performInsertEdit()}
                  aria-label={t('editor.sourceMonitor.insert')}
                >
                  <ArrowDownToLine className="w-3.5 h-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">{t('editor.sourceMonitor.insert')}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  style={{
                    width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                    height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  }}
                  onClick={() => performOverwriteEdit()}
                  aria-label={t('editor.sourceMonitor.overwrite')}
                >
                  <Replace className="w-3.5 h-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="top">{t('editor.sourceMonitor.overwrite')}</TooltipContent>
            </Tooltip>
          </div>
        )}
      </div>

      {/* Transport row: wraps rather than running under the next panel when the monitor is narrow */}
      <div
        className="border-t border-border panel-header flex flex-wrap items-center justify-between gap-y-1 px-4 shrink-0"
        style={{ minHeight: EDITOR_LAYOUT_CSS_VALUES.previewControlsHeight }}
      >
        <div className="flex min-w-0 shrink-0 items-center gap-2">
          <button
            type="button"
            data-testid="source-monitor-time"
            aria-label={t(showFrames ? 'preview.timecode.switchToTimecode' : 'preview.timecode.switchToFrames')}
            className="inline-flex items-center gap-1.5 bg-transparent p-0 font-mono text-[11px] tabular-nums text-left transition-colors select-none text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring rounded-sm shrink-0"
            onClick={() => setShowFrames((prev) => !prev)}
          >
            <span ref={currentTimeRef} className="text-primary font-semibold">
              {formatTime(currentFrameRef.current)}
            </span>
            <span className="text-muted-foreground">/</span>
            <span>{formatTime(lastFrame)}</span>
          </button>
        </div>
        <span className="text-[11px] font-mono text-primary/70 shrink-0 hidden @min-[480px]:inline">
          {ioDuration ? `[${ioDuration}]` : ''}
        </span>

        <div className="flex items-center gap-0.5 shrink-0">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                style={{
                  width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                }}
                onClick={handleGoToStart}
                aria-label={t('editor.sourceMonitor.start')}
              >
                <SkipBack className="w-3.5 h-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="top">{t('editor.sourceMonitor.start')}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                style={{
                  width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                }}
                onClick={handleStepBack}
                aria-label={t('editor.sourceMonitor.prev')}
              >
                <ChevronLeft className="w-3.5 h-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="top">{t('editor.sourceMonitor.prev')}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                size="icon"
                style={{
                  width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                }}
                onClick={togglePlayback}
                aria-label={playLabel}
              >
                {playing ? (
                  <Pause className="w-3.5 h-3.5" />
                ) : (
                  <Play className="w-3.5 h-3.5 ml-0.5" />
                )}
              </Button>
            </TooltipTrigger>
            <TooltipContent side="top">{playLabel}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                style={{
                  width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                }}
                onClick={handleStepForward}
                aria-label={t('editor.sourceMonitor.next')}
              >
                <ChevronRight className="w-3.5 h-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="top">{t('editor.sourceMonitor.next')}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                style={{
                  width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                  height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
                }}
                onClick={handleGoToEnd}
                aria-label={t('editor.sourceMonitor.end')}
              >
                <SkipForward className="w-3.5 h-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="top">{t('editor.sourceMonitor.end')}</TooltipContent>
          </Tooltip>
        </div>

        {interactive ? (
          <div className="flex min-w-0 items-center gap-0.5">
            <div className="flex min-w-0 items-center gap-1">
              <div className="flex flex-wrap items-center gap-0.5 rounded-md border border-border bg-secondary/50 px-1 py-0.5">
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="sm"
                      className={`h-6 min-w-6 px-1.5 font-mono text-[11px] ${
                        sourcePatchVideoEnabled
                          ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                          : ''
                      }`}
                      onClick={toggleSourcePatchVideoEnabled}
                      aria-label={videoPatch}
                      aria-pressed={sourcePatchVideoEnabled}
                    >
                      V
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent side="top">{videoPatchTooltip}</TooltipContent>
                </Tooltip>
                <SourcePatchDestinationPicker
                  kind="video"
                  label={videoDestinationLabel}
                  selectedTrackId={sourcePatchVideoTrackId}
                  options={videoDestinationOptions}
                  onSelectTrack={setSourcePatchVideoTrackId}
                />
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="sm"
                      className={`h-6 min-w-6 px-1.5 font-mono text-[11px] ${
                        sourcePatchAudioEnabled
                          ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                          : ''
                      }`}
                      onClick={toggleSourcePatchAudioEnabled}
                      aria-label={audioPatch}
                      aria-pressed={sourcePatchAudioEnabled}
                    >
                      A
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent side="top">{audioPatchTooltip}</TooltipContent>
                </Tooltip>
                <SourcePatchDestinationPicker
                  kind="audio"
                  label={audioDestinationLabel}
                  selectedTrackId={sourcePatchAudioTrackId}
                  options={audioDestinationOptions}
                  onSelectTrack={setSourcePatchAudioTrackId}
                />
              </div>
              {/* V/A preview labels: hidden at narrow widths, info still in menus/tooltips */}
              {patchTargetPreview.videoTargetName || patchTargetPreview.audioTargetName ? (
                <div className="hidden @min-[560px]:flex items-center gap-1 text-[10px] font-mono text-muted-foreground whitespace-nowrap">
                  {patchTargetPreview.videoTargetName ? (
                    <span className="rounded border border-border/70 bg-secondary/60 px-1.5 py-0.5">
                      {'V->'}
                      {patchTargetPreview.videoTargetName}
                    </span>
                  ) : null}
                  {patchTargetPreview.audioTargetName ? (
                    <span className="rounded border border-border/70 bg-secondary/60 px-1.5 py-0.5">
                      {'A->'}
                      {patchTargetPreview.audioTargetName}
                    </span>
                  ) : null}
                </div>
              ) : null}
            </div>
          </div>
        ) : (
          <div className="w-[11ch] shrink-0" aria-hidden="true" />
        )}
      </div>
    </div>
  )
}
