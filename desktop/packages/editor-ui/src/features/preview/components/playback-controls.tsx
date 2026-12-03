import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { i18n } from '@/i18n'
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'
import {
  Play,
  Pause,
  SkipBack,
  SkipForward,
  ChevronLeft,
  ChevronRight,
  Zap,
  Camera,
  Film,
  Loader2,
} from 'lucide-react'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  cancelRamPreviewSession,
  startRamPreviewSession,
  usePreviewCacheStore,
} from '@/shared/state/preview-cache'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import {
  importMediaLibraryService,
  useMediaLibraryStore,
} from '@/features/preview/deps/media-library-contract'
import { formatTimecode } from '@/shared/utils/time-utils'
import { toast } from 'sonner'
import { MonitorVolumeControl } from './monitor-volume-control'
import { PreviewQualityMenu } from '@/studio/preview/PreviewQualityMenu'

interface PlaybackControlsProps {
  totalFrames: number
  fps: number
}

async function canvasToBlob(
  canvas: OffscreenCanvas | HTMLCanvasElement,
  type: string,
): Promise<Blob> {
  if ('convertToBlob' in canvas) {
    return canvas.convertToBlob({ type })
  }

  return new Promise<Blob>((resolve, reject) => {
    canvas.toBlob((blob) => {
      if (blob) {
        resolve(blob)
        return
      }
      reject(new Error('Failed to convert frame to blob'))
    }, type)
  })
}

async function dataUrlToBlob(dataUrl: string): Promise<Blob> {
  const response = await fetch(dataUrl)
  return response.blob()
}

function scheduleBlobUrlRevoke(url: string): void {
  if (typeof window !== 'undefined' && 'requestIdleCallback' in window) {
    window.requestIdleCallback(() => URL.revokeObjectURL(url))
    return
  }

  setTimeout(() => URL.revokeObjectURL(url), 0)
}

function downloadBlob(blob: Blob, fileName: string): void {
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = fileName
  document.body.appendChild(anchor)
  anchor.click()
  document.body.removeChild(anchor)
  scheduleBlobUrlRevoke(url)
}

function buildFrameFileName(frame: number, fps: number, totalFrames: number): string {
  const safeFrame = Math.max(0, Math.round(frame))
  const safeFps = Number.isFinite(fps) && fps > 0 ? fps : 30
  const frameDigits = Math.max(String(Math.max(0, totalFrames - 1)).length, 1)
  const paddedFrame = String(safeFrame).padStart(frameDigits, '0')
  const safeTimecode = formatTimecode(safeFrame, safeFps).replaceAll(':', '-')
  return `frame-${paddedFrame}-${safeTimecode}.png`
}

/**
 * Playback Controls Component
 *
 * Transport controls with:
 * - Play/Pause toggle
 * - Frame navigation (previous/next)
 * - Skip to start/end
 * - Frame capture
 * - Volume control
 */
const btnSize = {
  width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
  height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
} as const

export function PlaybackControls({ totalFrames, fps }: PlaybackControlsProps) {
  const { t } = useTranslation()
  const [isSavingFrame, setIsSavingFrame] = useState(false)

  // Use granular selectors - Zustand v5 best practice
  // NOTE: Don't subscribe to currentFrame - only needed in click handlers
  // Read from store directly when needed to avoid re-renders every frame
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const useProxy = usePlaybackStore((s) => s.useProxy)
  const togglePlayPause = usePlaybackStore((s) => s.togglePlayPause)
  const setCurrentFrame = usePlaybackStore((s) => s.setCurrentFrame)
  const setPreviewFrame = usePlaybackStore((s) => s.setPreviewFrame)
  const toggleUseProxy = usePlaybackStore((s) => s.toggleUseProxy)
  const setDisplayedFrame = usePreviewBridgeStore((s) => s.setDisplayedFrame)
  const ramActive = usePreviewCacheStore((s) => s.active)
  const ramCurrent = usePreviewCacheStore((s) => s.currentFrame)
  const ramStart = usePreviewCacheStore((s) => s.rangeStart)
  const ramEnd = usePreviewCacheStore((s) => s.rangeEnd)
  const ramCachedFrames = usePreviewCacheStore((s) => s.cachedFrames)

  // Note: Automatic playback loop is now handled by Composition Player
  // The Player controls frame advancement via frameupdate events

  // Note: totalFrames is the count, so valid frame indices are [0, totalFrames - 1]
  const lastValidFrame = Math.max(0, totalFrames - 1)

  const commitTimelineSeek = (frame: number) => {
    // Transport seeks should exit hover-scrub state so Player rendering
    // follows the actual playhead immediately.
    setPreviewFrame(null)
    setDisplayedFrame(null)
    setCurrentFrame(frame)
  }

  const handlePlayPauseClick = () => {
    const cache = usePreviewCacheStore.getState()
    if (cache.active) {
      const replayFrom = Math.max(0, cache.lastOriginFrame ?? cache.rangeStart)
      commitTimelineSeek(replayFrom)
      usePlaybackStore.getState().play()
      return
    }
    togglePlayPause()
  }

  const handleGoToStart = () => commitTimelineSeek(0)
  const handleGoToEnd = () => commitTimelineSeek(lastValidFrame)
  const handlePreviousFrame = () => {
    const currentFrame = usePlaybackStore.getState().currentFrame
    commitTimelineSeek(Math.max(0, currentFrame - 1))
  }
  const handleNextFrame = () => {
    const currentFrame = usePlaybackStore.getState().currentFrame
    commitTimelineSeek(Math.min(lastValidFrame, currentFrame + 1))
  }

  const handleSaveFrame = async () => {
    if (isSavingFrame) return

    setIsSavingFrame(true)

    try {
      const playback = usePlaybackStore.getState()
      const previewBridge = usePreviewBridgeStore.getState()
      const currentFrame = playback.previewFrame ?? playback.currentFrame
      const fileName = buildFrameFileName(currentFrame, fps, totalFrames)

      let frameBlob: Blob | null = null
      let frameWidth: number | undefined
      let frameHeight: number | undefined

      if (previewBridge.captureCanvasSource) {
        const canvasSource = await previewBridge.captureCanvasSource()
        if (canvasSource) {
          frameBlob = await canvasToBlob(canvasSource, 'image/png')
          frameWidth = canvasSource.width
          frameHeight = canvasSource.height
        }
      }

      if (!frameBlob && previewBridge.captureFrame) {
        const dataUrl = await previewBridge.captureFrame({
          format: 'image/png',
          quality: 1,
          fullResolution: true,
        })

        if (dataUrl) {
          frameBlob = await dataUrlToBlob(dataUrl)
        }
      }

      if (!frameBlob) {
        toast.error(i18n.t('preview.controls.captureFailed'))
        return
      }

      downloadBlob(frameBlob, fileName)

      const currentProjectId = useMediaLibraryStore.getState().currentProjectId
      if (!currentProjectId) {
        toast.error(i18n.t('preview.controls.frameDownloadedNoProject'))
        return
      }

      const frameFile = new File([frameBlob], fileName, {
        type: 'image/png',
        lastModified: Date.now(),
      })

      const { mediaLibraryService } = await importMediaLibraryService()
      const savedMedia = await mediaLibraryService.importGeneratedImage(
        frameFile,
        currentProjectId,
        {
          width: frameWidth,
          height: frameHeight,
          tags: ['frame-capture'],
          codec: 'png',
        },
      )

      useMediaLibraryStore.getState().prependMediaItem(savedMedia)

      toast.success(i18n.t('preview.controls.frameSaved', { name: savedMedia.fileName }))
    } catch (error) {
      const message =
        error instanceof Error ? error.message : i18n.t('preview.controls.saveFrameFailed')
      toast.error(i18n.t('preview.controls.frameDownloadedNotSaved', { message }))
    } finally {
      setIsSavingFrame(false)
    }
  }

  return (
    <>
      {/* Transport Controls */}
      <div className="flex items-center gap-0.5 flex-shrink-0">
        <Button
          variant="ghost"
          size="icon"
          className="flex-shrink-0"
          style={btnSize}
          onClick={handleGoToStart}
          data-tooltip={t('preview.controls.goToStartTooltip')}
          aria-label={t('preview.controls.goToStart')}
        >
          <SkipBack className="w-3.5 h-3.5" />
        </Button>

        <Button
          variant="ghost"
          size="icon"
          className="flex-shrink-0"
          style={btnSize}
          onClick={handlePreviousFrame}
          data-tooltip={t('preview.controls.prevFrameTooltip')}
          aria-label={t('preview.controls.prevFrame')}
        >
          <ChevronLeft className="w-3.5 h-3.5" />
        </Button>

        <Button
          size="icon"
          className="flex-shrink-0"
          style={btnSize}
          onClick={handlePlayPauseClick}
          data-tooltip={
            isPlaying ? t('preview.controls.pauseTooltip') : t('preview.controls.playTooltip')
          }
          aria-label={isPlaying ? t('preview.player.pause') : t('preview.player.play')}
        >
          {isPlaying ? <Pause className="w-3.5 h-3.5" /> : <Play className="w-3.5 h-3.5 ml-0.5" />}
        </Button>

        <Button
          variant="ghost"
          size="icon"
          className="flex-shrink-0"
          style={btnSize}
          onClick={handleNextFrame}
          data-tooltip={t('preview.controls.nextFrameTooltip')}
          aria-label={t('preview.controls.nextFrame')}
        >
          <ChevronRight className="w-3.5 h-3.5" />
        </Button>

        <Button
          variant="ghost"
          size="icon"
          className="flex-shrink-0"
          style={btnSize}
          onClick={handleGoToEnd}
          data-tooltip={t('preview.controls.goToEndTooltip')}
          aria-label={t('preview.controls.goToEnd')}
        >
          <SkipForward className="w-3.5 h-3.5" />
        </Button>

        <MonitorVolumeControl buttonStyle={btnSize} />
      </div>

      {/* Save frame — hidden at narrow widths */}
      <div className="hidden @min-[440px]:flex items-center gap-0.5 flex-shrink-0">
        <Separator orientation="vertical" className="h-4 flex-shrink-0" />

        <Button
          variant="ghost"
          size="icon"
          className="flex-shrink-0"
          style={btnSize}
          onClick={() => {
            void handleSaveFrame()
          }}
          disabled={isSavingFrame}
          data-tooltip={
            isSavingFrame
              ? t('preview.controls.savingFrameTooltip')
              : t('preview.controls.saveFrameTooltip')
          }
          aria-label={
            isSavingFrame ? t('preview.controls.savingFrame') : t('preview.controls.saveFrame')
          }
        >
          {isSavingFrame ? (
            <Loader2 className="w-3.5 h-3.5 animate-spin" />
          ) : (
            <Camera className="w-3.5 h-3.5" />
          )}
        </Button>
      </div>

      {/* Proxy toggle — hidden at narrow widths */}
      <div className="hidden @min-[440px]:flex items-center gap-0.5 flex-shrink-0">
        <Separator orientation="vertical" className="h-4 flex-shrink-0" />

        <Button
          variant="ghost"
          size="icon"
          style={btnSize}
          className={`flex-shrink-0 ${
            useProxy
              ? 'text-green-500 hover:text-green-400 hover:bg-green-500/10'
              : 'text-muted-foreground hover:text-foreground'
          }`}
          onClick={toggleUseProxy}
          data-tooltip={
            useProxy
              ? t('preview.controls.proxyPlaybackOn')
              : t('preview.controls.proxyPlaybackOff')
          }
          aria-label={
            useProxy
              ? t('preview.controls.disableProxyPlayback')
              : t('preview.controls.enableProxyPlayback')
          }
        >
          <Zap className="w-3.5 h-3.5" />
        </Button>
        {/* DroneClean: playback resolution (Full, 1/2, 1/4) */}
        <PreviewQualityMenu buttonStyle={btnSize} />
        <Button
          variant="ghost"
          size="icon"
          style={btnSize}
          className={`flex-shrink-0 ${
            ramActive
              ? 'text-amber-400 hover:text-amber-300 hover:bg-amber-500/10'
              : ramCachedFrames > 0
                ? 'text-emerald-500 hover:text-emerald-400 hover:bg-emerald-500/10'
                : 'text-muted-foreground hover:text-foreground'
          }`}
          onClick={() => {
            if (ramActive) {
              cancelRamPreviewSession()
              return
            }
            if (totalFrames <= 0) return
            const { inPoint, outPoint } = useMarkersStore.getState()
            const hasInOut = inPoint !== null && outPoint !== null && outPoint > inPoint
            const currentFrame = usePlaybackStore.getState().currentFrame
            const start = hasInOut
              ? inPoint
              : currentFrame >= totalFrames - 1
                ? 0
                : Math.max(0, currentFrame)
            const end = hasInOut ? outPoint : Math.max(start + 1, totalFrames)
            void startRamPreviewSession(start, end, { wrapBeforeOrigin: !hasInOut }).catch(() => {})
          }}
          data-tooltip={
            ramActive
              ? t('preview.previewRender.prerender.rendering', {
                  percent:
                    ramEnd > ramStart && ramCurrent !== null
                      ? Math.min(
                          100,
                          Math.max(0, Math.round(((ramCurrent - ramStart) / (ramEnd - ramStart)) * 100)),
                        )
                      : 0,
                })
              : t('preview.previewRender.prerender.shortcut')
          }
          aria-label={
            ramActive
              ? t('preview.previewRender.prerender.cancel')
              : t('preview.previewRender.prerender.menu')
          }
        >
          {ramActive ? (
            <Loader2 className="w-3.5 h-3.5 animate-spin" />
          ) : (
            <Film className="w-3.5 h-3.5" />
          )}
        </Button>
      </div>
    </>
  )
}
