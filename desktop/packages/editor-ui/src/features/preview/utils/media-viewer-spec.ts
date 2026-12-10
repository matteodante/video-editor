import type { MediaViewerSpec } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import { resolveMediaFilePath } from '@/shared/projects/media-map'
import { toRate } from '@/studio/time/rate'

export interface PixelSize {
  readonly width: number
  readonly height: number
}

/**
 * The size a media viewer renders at: `box` (backing pixels) fitted to the source aspect ratio,
 * never larger than the source picture. Each side is at least 2 pixels.
 */
export function fitViewerRenderSize(source: PixelSize, box: PixelSize): PixelSize {
  const sw = Math.max(1, source.width)
  const sh = Math.max(1, source.height)
  const scale = Math.min(1, Math.max(0, box.width) / sw, Math.max(0, box.height) / sh)
  return {
    width: Math.max(2, Math.round(sw * scale)),
    height: Math.max(2, Math.round(sh * scale)),
  }
}

/** Source frame count of timed media at its own rate, as the Source Monitor counts it. */
export function mediaSourceFrames(media: Pick<MediaMetadata, 'duration' | 'fps'>): number {
  const fps = media.fps || 30
  return Math.max(1, Math.round(media.duration * fps))
}

/**
 * What `host.viewers.open` needs to show one video file, or `null` when the file has no path on
 * disk. `box` is the backing-pixel area the viewer is drawn into.
 */
export function buildMediaViewerSpec(
  media: Pick<
    MediaMetadata,
    'id' | 'storageType' | 'filePath' | 'fileName' | 'duration' | 'fps' | 'width' | 'height' | 'audioCodec'
  >,
  workspaceRoot: string | null,
  box: PixelSize,
): MediaViewerSpec | null {
  const path = resolveMediaFilePath(media, workspaceRoot)
  if (!path) return null
  const width = Math.max(1, Math.round(media.width || 0)) || 1
  const height = Math.max(1, Math.round(media.height || 0)) || 1
  const render = fitViewerRenderSize({ width, height }, box)
  const rate = toRate(media.fps || 30)
  return {
    mediaId: media.id,
    path,
    frames: mediaSourceFrames(media),
    rate: { num: rate.num, den: rate.den },
    width,
    height,
    hasAudio: Boolean(media.audioCodec),
    renderWidth: render.width,
    renderHeight: render.height,
  }
}

/** An audio-only viewer draws a cleared canvas, so its render size never follows the monitor (a resize never reopens it). */
const AUDIO_VIEWER_RENDER_SIZE = 2

/**
 * What `host.viewers.open` needs to play one audio file, or `null` when the file has no path on disk: no picture
 * (`width` and `height` 0), so the engine plays the sound forward, varispeed and in reverse over a cleared 2x2 frame per
 * tick. Frames and rate are the Source Monitor's count for the file (its `fps`, else 30), so marks keep their frames.
 */
export function buildAudioViewerSpec(
  media: Pick<MediaMetadata, 'id' | 'storageType' | 'filePath' | 'fileName' | 'duration' | 'fps'>,
  workspaceRoot: string | null,
): MediaViewerSpec | null {
  const path = resolveMediaFilePath(media, workspaceRoot)
  if (!path) return null
  const rate = toRate(media.fps || 30)
  return {
    mediaId: media.id,
    path,
    frames: mediaSourceFrames(media),
    rate: { num: rate.num, den: rate.den },
    width: 0,
    height: 0,
    hasAudio: true,
    renderWidth: AUDIO_VIEWER_RENDER_SIZE,
    renderHeight: AUDIO_VIEWER_RENDER_SIZE,
  }
}
