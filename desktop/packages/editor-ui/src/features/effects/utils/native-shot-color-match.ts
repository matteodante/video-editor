import { getHostBridge } from '@/studio/desktop/bridge'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useItemsStore } from '@/features/effects/deps/timeline-contract'
import { useMediaLibraryStore } from '@/features/effects/deps/projects-contract'
import {
  computeShotColorMatchFromFrames,
  type ShotColorMatchFrame,
  type ShotColorMatchOutput,
} from './shot-color-match'

const MATCH_SAMPLE_WIDTH = 128
const MATCH_SAMPLE_HEIGHT = 72

function toUint8View(data: Uint8ClampedArray | Uint8Array): Uint8Array {
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
}

async function decodeImageUrlToFrame(url: string): Promise<ShotColorMatchFrame | null> {
  if (typeof document === 'undefined' || typeof Image === 'undefined') return null
  return new Promise((resolve) => {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => {
      try {
        const canvas = document.createElement('canvas')
        canvas.width = MATCH_SAMPLE_WIDTH
        canvas.height = MATCH_SAMPLE_HEIGHT
        const ctx = canvas.getContext('2d')
        if (!ctx) {
          resolve(null)
          return
        }
        ctx.drawImage(img, 0, 0, MATCH_SAMPLE_WIDTH, MATCH_SAMPLE_HEIGHT)
        const imageData = ctx.getImageData(0, 0, MATCH_SAMPLE_WIDTH, MATCH_SAMPLE_HEIGHT)
        resolve({
          data: imageData.data,
          width: imageData.width,
          height: imageData.height,
        })
      } catch {
        resolve(null)
      }
    }
    img.onerror = () => resolve(null)
    img.src = url
  })
}

async function captureReferenceClipFrame(referenceClipId: string): Promise<ShotColorMatchFrame | null> {
  if (!referenceClipId) return null
  const host = getHostBridge()
  const refItem = useItemsStore.getState().items.find((item) => item.id === referenceClipId)
  if (!refItem || !('mediaId' in refItem) || typeof refItem.mediaId !== 'string') return null
  const mediaItem = useMediaLibraryStore
    .getState()
    .mediaItems.find((media) => media.id === refItem.mediaId)
  const sourcePath = mediaItem?.filePath
  if (!sourcePath || !host?.media?.extractThumbnail) return null

  const sourceFps = ('sourceFps' in refItem && typeof refItem.sourceFps === 'number' && refItem.sourceFps > 0)
    ? refItem.sourceFps
    : 30
  const sourceStartFrames =
    'sourceStart' in refItem && typeof refItem.sourceStart === 'number' ? refItem.sourceStart : 0
  const midSeconds = Math.max(0, (sourceStartFrames + refItem.durationInFrames * 0.5) / sourceFps)
  try {
    const thumbUrl = await host.media.extractThumbnail(
      refItem.mediaId,
      sourcePath,
      midSeconds,
      MATCH_SAMPLE_WIDTH,
      MATCH_SAMPLE_HEIGHT,
    )
    if (!thumbUrl) return null
    return await decodeImageUrlToFrame(thumbUrl)
  } catch {
    return null
  }
}

export async function computeShotColorMatchWithHost(
  referenceClipId: string,
  capturedReferenceFrame: ShotColorMatchFrame | null,
): Promise<ShotColorMatchOutput | null> {
  const capture = usePreviewBridgeStore.getState().captureFrameImageData
  if (!capture) return null

  const referenceFrame =
    capturedReferenceFrame ?? (await captureReferenceClipFrame(referenceClipId))
  if (!referenceFrame) return null

  const sourceImage = await capture({ width: MATCH_SAMPLE_WIDTH, height: MATCH_SAMPLE_HEIGHT })
  if (!sourceImage) return null
  const sourceFrame: ShotColorMatchFrame = {
    data: sourceImage.data,
    width: sourceImage.width,
    height: sourceImage.height,
  }

  const nativeMatch = getHostBridge()?.color?.computeShotColorMatch
  if (nativeMatch) {
    try {
      const nativeResult = await nativeMatch(
        toUint8View(sourceFrame.data),
        toUint8View(referenceFrame.data),
      )
      return {
        slopeR: nativeResult.slopeR,
        slopeG: nativeResult.slopeG,
        slopeB: nativeResult.slopeB,
        offsetR: nativeResult.offsetR,
        offsetG: nativeResult.offsetG,
        offsetB: nativeResult.offsetB,
        powerR: nativeResult.powerR,
        powerG: nativeResult.powerG,
        powerB: nativeResult.powerB,
        saturation: nativeResult.saturation,
        sourceLumaMean: nativeResult.sourceLumaMean,
        referenceLumaMean: nativeResult.referenceLumaMean,
        sampleCount: nativeResult.sampleCount,
      }
    } catch {
      // Fall back to pure-TS solver if native match fails on unsupported buffer.
    }
  }

  return computeShotColorMatchFromFrames(sourceFrame, referenceFrame)
}
