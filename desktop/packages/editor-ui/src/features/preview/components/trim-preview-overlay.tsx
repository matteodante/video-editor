import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from 'react'
import { useTranslation } from 'react-i18next'
import type { HostBridge, MediaViewerKey, MediaViewerSpec } from '@editor/host-bridge'
import { VideoViewport, type Presented } from '@/VideoViewport'
import { getHostBridge } from '@/studio/desktop/bridge'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { formatTimecode } from '@/shared/utils/time-utils'
import { useMediaLibraryStore } from '@/features/preview/deps/media-library'
import { buildMediaViewerSpec, type PixelSize } from '../utils/media-viewer-spec'
import {
  hasTrimPreviewVideo,
  type TrimEditKind,
  type TrimPreviewEmptyReason,
  type TrimPreviewFrames,
} from '../utils/trim-preview-frames'
import {
  acquireTrimViewer,
  type TrimViewerLease,
  type TrimViewerScheduler,
  type TrimViewerState,
} from '../utils/trim-viewer-controller'
import {
  getTrimPreviewFrames,
  subscribeTrimPreviewFrames,
  useTrimPreviewSelector,
} from '../hooks/use-trim-preview-frames'

type Side = 'outgoing' | 'incoming'

const VIEWER_KEY: Record<Side, MediaViewerKey> = { outgoing: 'trim-out', incoming: 'trim-in' }

const EMPTY_TEXT_KEY: Record<TrimPreviewEmptyReason, string> = {
  'no-clip-before': 'trimPreview.noClipBefore',
  'no-clip-after': 'trimPreview.noClipAfter',
  'no-video': 'trimPreview.noVideo',
}

const IDLE: TrimViewerState = { status: 'idle' }

const BROWSER_SCHEDULER: TrimViewerScheduler = {
  frame(run) {
    const id = requestAnimationFrame(run)
    return () => cancelAnimationFrame(id)
  },
  later(run, ms) {
    const id = setTimeout(run, ms)
    return () => clearTimeout(id)
  },
}

/** What a half shows apart from its frame number, so a pointer move does not render the half again. */
type SideClip =
  | { readonly kind: 'frame'; readonly itemId: string; readonly mediaId: string; readonly label: string }
  | { readonly kind: 'empty'; readonly reason: TrimPreviewEmptyReason }

function sideClip(frames: TrimPreviewFrames | null, side: Side): SideClip | null {
  const shown = frames?.[side]
  if (!shown) return null
  if (shown.kind === 'empty') return shown
  return { kind: 'frame', itemId: shown.itemId, mediaId: shown.mediaId, label: shown.label }
}

function sameSideClip(a: SideClip | null, b: SideClip | null): boolean {
  if (a === null || b === null) return a === b
  if (a.kind === 'empty') return b.kind === 'empty' && a.reason === b.reason
  return b.kind === 'frame' && a.itemId === b.itemId && a.mediaId === b.mediaId && a.label === b.label
}

const visibleKind = (frames: TrimPreviewFrames | null): TrimEditKind | null =>
  hasTrimPreviewVideo(frames) ? frames.kind : null

function containSize(picture: PixelSize, box: PixelSize): PixelSize {
  const scale = Math.min(box.width / Math.max(1, picture.width), box.height / Math.max(1, picture.height))
  return {
    width: Math.max(1, Math.floor(picture.width * scale)),
    height: Math.max(1, Math.floor(picture.height * scale)),
  }
}

function toBacking(box: PixelSize): PixelSize {
  return { width: Math.round(box.width * devicePixelRatio), height: Math.round(box.height * devicePixelRatio) }
}

/** The CSS size of `ref`'s element, measured before paint and kept current; null while it has no area. */
function useElementBox(ref: RefObject<HTMLElement | null>): PixelSize | null {
  const [box, setBox] = useState<PixelSize | null>(null)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const measure = () => {
      const rect = element.getBoundingClientRect()
      const width = Math.floor(rect.width)
      const height = Math.floor(rect.height)
      setBox((previous) => {
        if (width <= 0 || height <= 0) return null
        return previous && previous.width === width && previous.height === height ? previous : { width, height }
      })
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref])
  return box
}

type TrimViewerHandle = TrimViewerLease['controller']

/**
 * The keyed viewer of one half: open while `spec` names media, closed once no half holds the key, and seeking
 * to that half's frame as the trim preview stores change, outside React.
 */
function useTrimViewer(
  host: HostBridge | undefined,
  side: Side,
  spec: MediaViewerSpec | null,
): { state: TrimViewerState; controller: TrimViewerHandle | null } {
  const viewers = host?.viewers
  const [state, setState] = useState<TrimViewerState>(IDLE)
  const [controller, setController] = useState<TrimViewerHandle | null>(null)

  useEffect(() => {
    if (!viewers) return
    const viewportKey = VIEWER_KEY[side]
    const lease = acquireTrimViewer({
      viewers,
      key: viewportKey,
      scheduler: BROWSER_SCHEDULER,
      onOpenError: (error, mediaId) =>
        host?.diagnostics?.emit?.(
          'renderer',
          'trim_preview.open_failed',
          { viewportKey, mediaId, message: error instanceof Error ? error.message : String(error) },
          'warn',
        ),
    })
    const followFrame = () => {
      const shown = getTrimPreviewFrames()?.[side]
      if (shown?.kind === 'frame') lease.controller.setFrame(shown.sourceFrame, shown.sourceFps)
    }
    followFrame()
    const unsubscribeFrames = subscribeTrimPreviewFrames(followFrame)
    const unsubscribeState = lease.subscribe(setState)
    setState(lease.state())
    setController(lease.controller)
    return () => {
      unsubscribeFrames()
      unsubscribeState()
      lease.release()
      setController(null)
      setState(IDLE)
    }
  }, [host, viewers, side])

  useEffect(() => {
    controller?.setTarget(spec)
  }, [controller, spec])

  return { state, controller }
}

function TrimPreviewTimecode({ side }: { side: Side }) {
  const frame = useTrimPreviewSelector((frames) => {
    const shown = frames?.[side]
    return shown?.kind === 'frame' ? shown.sourceFrame : null
  })
  const fps = useTrimPreviewSelector((frames) => {
    const shown = frames?.[side]
    return shown?.kind === 'frame' ? shown.sourceFps : null
  })
  if (frame === null || fps === null) return null
  return (
    <span
      data-trim-preview-timecode=""
      data-source-frame={frame}
      className="flex-shrink-0 font-mono tabular-nums text-foreground"
    >
      {formatTimecode(frame, fps)}
    </span>
  )
}

function TrimPreviewHalf({
  host,
  side,
  roleLabel,
}: {
  host: HostBridge | undefined
  side: Side
  roleLabel: string
}) {
  const { t } = useTranslation()
  const clip = useTrimPreviewSelector((frames) => sideClip(frames, side), sameSideClip)
  const mediaId = clip?.kind === 'frame' ? clip.mediaId : null
  const media = useMediaLibraryStore((s) => (mediaId ? (s.mediaById[mediaId] ?? null) : null))
  const sectionRef = useRef<HTMLElement>(null)
  const areaRef = useRef<HTMLDivElement>(null)
  const box = useElementBox(areaRef)
  const spec = useMemo(
    () => (media && box ? buildMediaViewerSpec(media, getWorkspaceRoot(), toBacking(box)) : null),
    [media, box],
  )
  const { state, controller } = useTrimViewer(host, side, spec)
  const info = state.status === 'open' ? state.info : null
  const viewerKey = VIEWER_KEY[side]

  const emptyReason: TrimPreviewEmptyReason | null =
    clip?.kind === 'empty'
      ? clip.reason
      : clip?.kind === 'frame' && box && (!host?.viewers || !spec || state.status === 'failed')
        ? 'no-video'
        : null

  const handleReady = useCallback(() => {
    if (info) controller?.ready(info.generation)
  }, [controller, info])
  const handlePresented = useCallback(
    ({ n }: Presented) => {
      controller?.presented(n)
      const section = sectionRef.current
      if (!section) return
      section.dataset.presentedFrame = String(n)
      section.dataset.presentedCount = String(Number(section.dataset.presentedCount ?? '0') + 1)
    },
    [controller],
  )
  const handleError = useCallback(
    (message: string) => host?.diagnostics?.emit?.('renderer', 'trim_preview.viewport_error', { viewportKey: viewerKey, message }, 'warn'),
    [host, viewerKey],
  )

  const display = info && box ? containSize(info, box) : null

  return (
    <section
      ref={sectionRef}
      data-trim-preview-side={side}
      data-viewer-key={viewerKey}
      data-viewer-state={state.status}
      aria-label={roleLabel}
      className="flex min-h-0 min-w-0 flex-col bg-video-preview-background"
    >
      <div ref={areaRef} className="relative flex min-h-0 flex-1 items-center justify-center overflow-hidden">
        {host && info && display && !emptyReason ? (
          <VideoViewport
            key={info.generation}
            host={host}
            viewerKey={viewerKey}
            width={display.width}
            height={display.height}
            playing={false}
            onReady={handleReady}
            onPresented={handlePresented}
            onError={handleError}
          />
        ) : null}
        {emptyReason ? (
          <p data-trim-preview-empty={emptyReason} className="px-3 text-center text-xs text-muted-foreground">
            {t(EMPTY_TEXT_KEY[emptyReason])}
          </p>
        ) : null}
      </div>
      <div className="flex h-7 flex-shrink-0 items-center gap-2 border-t border-border px-2 text-[11px]">
        <span className="flex-shrink-0 font-medium uppercase tracking-wide text-muted-foreground">
          {roleLabel}
        </span>
        <span data-trim-preview-label="" className="min-w-0 flex-1 truncate text-foreground" title={clip?.kind === 'frame' ? clip.label : undefined}>
          {clip?.kind === 'frame' ? clip.label : null}
        </span>
        <TrimPreviewTimecode side={side} />
      </div>
    </section>
  )
}

function TrimPreviewTwoUp({ kind }: { kind: TrimEditKind }) {
  const { t } = useTranslation()
  const host = getHostBridge()
  const [outgoingRole, incomingRole] =
    kind === 'slip'
      ? ['trimPreview.firstFrame', 'trimPreview.lastFrame']
      : ['trimPreview.outgoing', 'trimPreview.incoming']
  return (
    <div
      data-trim-preview={kind}
      role="group"
      aria-label={t('trimPreview.title')}
      className="pointer-events-none absolute inset-0 z-50 grid grid-cols-2 gap-px bg-border"
    >
      <TrimPreviewHalf host={host} side="outgoing" roleLabel={t(outgoingRole)} />
      <TrimPreviewHalf host={host} side="incoming" roleLabel={t(incomingRole)} />
    </div>
  )
}

/**
 * The 2-up trim preview over the program monitor: while a ripple, roll, slip or slide drag is in progress,
 * the outgoing frame on the `trim-out` viewer and the incoming frame on the `trim-in` viewer.
 */
export function TrimPreviewOverlay() {
  const kind = useTrimPreviewSelector(visibleKind)
  return kind ? <TrimPreviewTwoUp kind={kind} /> : null
}
