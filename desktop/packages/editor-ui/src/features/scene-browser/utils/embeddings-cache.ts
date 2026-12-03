import { createLogger } from '@/shared/logging/logger'
import {
  EMBEDDING_MODEL_DIM,
  EMBEDDING_MODEL_ID,
  CLIP_EMBEDDING_DIM,
  CLIP_MODEL_ID,
  buildEmbeddingText,
  clipProvider,
  embeddingsProvider,
  extractDominantColors,
} from '../deps/analysis'
import {
  importMediaLibraryService,
  useMediaLibraryStore,
  type MediaMetadata,
} from '../deps/media-library'
import {
  getCaptionEmbeddings,
  getCaptionImageEmbeddings,
  getCaptionThumbnailBlob,
  getCaptionsEmbeddingsMeta,
  getTranscript,
  saveCaptionEmbeddings,
  saveCaptionImageEmbeddings,
} from '../deps/storage'

const log = createLogger('SceneBrowser:EmbeddingsCache')

const embeddings = new Map<string, Float32Array>()
const imageEmbeddings = new Map<string, Float32Array>()
const palettes = new Map<string, Array<{ l: number; a: number; b: number; weight: number }>>()
const pendingHydrates = new Map<string, Promise<void>>()
const pendingIndexes = new Map<string, Promise<void>>()
const pendingImageIndexes = new Map<string, Promise<void>>()
const missingEmbeddings = new Set<string>()
const missingImageEmbeddings = new Set<string>()

function sceneId(mediaId: string, captionIndex: number): string {
  return `${mediaId}:${captionIndex}`
}

async function getCaptionStorageOptions(
  mediaId: string,
  fallbackContentHash?: string,
): Promise<{ contentHash?: string; sampleIntervalSec?: number }> {
  const meta = await getCaptionsEmbeddingsMeta(mediaId).catch(() => null)
  return {
    contentHash: meta?.contentHash ?? fallbackContentHash,
    sampleIntervalSec: meta?.sampleIntervalSec,
  }
}

function populateFromInMemory(media: MediaMetadata): boolean {
  const captions = media.aiCaptions
  if (!captions || captions.length === 0) return false
  let found = false
  captions.forEach((caption, i) => {
    if (Array.isArray(caption.embedding) && caption.embedding.length === EMBEDDING_MODEL_DIM) {
      embeddings.set(sceneId(media.id, i), Float32Array.from(caption.embedding))
      found = true
    }
    if (Array.isArray(caption.palette) && caption.palette.length > 0) {
      palettes.set(
        sceneId(media.id, i),
        caption.palette.map((entry) => ({
          l: entry.l,
          a: entry.a,
          b: entry.b,
          weight: entry.weight,
        })),
      )
    }
  })
  return found
}

async function hydrateFromDisk(
  mediaId: string,
  expectedCount: number,
): Promise<{
  text: boolean
  image: boolean
}> {
  const meta = await getCaptionsEmbeddingsMeta(mediaId)
  if (!meta) return { text: false, image: false }

  const opts = meta.contentHash
    ? { contentHash: meta.contentHash, sampleIntervalSec: meta.sampleIntervalSec }
    : undefined

  let textOk = false
  if (meta.embeddingModel === EMBEDDING_MODEL_ID && meta.embeddingDim === EMBEDDING_MODEL_DIM) {
    const vectors = await getCaptionEmbeddings(mediaId, meta.embeddingDim, expectedCount, opts)
    if (vectors) {
      vectors.forEach((vector, i) => embeddings.set(sceneId(mediaId, i), vector))
      textOk = true
    }
  }

  let imageOk = false
  if (meta.imageEmbeddingModel === CLIP_MODEL_ID && meta.imageEmbeddingDim === CLIP_EMBEDDING_DIM) {
    const vectors = await getCaptionImageEmbeddings(
      mediaId,
      meta.imageEmbeddingDim,
      expectedCount,
      opts,
    )
    if (vectors) {
      vectors.forEach((vector, i) => imageEmbeddings.set(sceneId(mediaId, i), vector))
      imageOk = true
    }
  }

  return { text: textOk, image: imageOk }
}

export function ensureEmbeddingsLoaded(mediaId: string): Promise<void> {
  const existing = pendingHydrates.get(mediaId)
  if (existing) return existing

  const promise = (async () => {
    const media = useMediaLibraryStore.getState().mediaById[mediaId]
    if (!media || !media.aiCaptions || media.aiCaptions.length === 0) return

    let textHydrated = populateFromInMemory(media)
    let imageHydrated = imageEmbeddings.has(sceneId(mediaId, 0))

    if (!textHydrated || !imageHydrated) {
      const loaded = await hydrateFromDisk(mediaId, media.aiCaptions.length)
      textHydrated ||= loaded.text
      imageHydrated ||= loaded.image
    }

    if (!textHydrated) missingEmbeddings.add(mediaId)
    if (!imageHydrated) missingImageEmbeddings.add(mediaId)
  })()
    .catch((error) => {
      log.warn('Embedding hydrate failed', { mediaId, error })
      missingEmbeddings.add(mediaId)
      missingImageEmbeddings.add(mediaId)
    })
    .finally(() => {
      pendingHydrates.delete(mediaId)
    })

  pendingHydrates.set(mediaId, promise)
  return promise
}

export function indexMediaCaptions(mediaId: string): Promise<void> {
  const existing = pendingIndexes.get(mediaId)
  if (existing) return existing

  const promise = (async () => {
    const state = useMediaLibraryStore.getState()
    const media = state.mediaById[mediaId]
    if (!media || !media.aiCaptions || media.aiCaptions.length === 0) return
    if (state.taggingMediaIds.has(mediaId)) return

    await embeddingsProvider.ensureReady()
    if (useMediaLibraryStore.getState().taggingMediaIds.has(mediaId)) return

    const transcript = await getTranscript(mediaId).catch(() => null)
    const colorResults = await Promise.all(
      media.aiCaptions.map(async (caption) => {
        if (!caption.thumbRelPath) return { phrase: '', palette: [] as const }
        try {
          const blob = await getCaptionThumbnailBlob(caption.thumbRelPath)
          if (!blob) return { phrase: '', palette: [] as const }
          return await extractDominantColors(blob)
        } catch {
          return { phrase: '', palette: [] as const }
        }
      }),
    )

    const texts = media.aiCaptions.map((caption, i) =>
      buildEmbeddingText({
        caption: { text: caption.text, timeSec: caption.timeSec },
        sceneData: caption.sceneData,
        transcriptSegments: transcript?.segments,
        colorPhrase: colorResults[i]?.phrase ?? '',
      }),
    )

    const vectors = await embeddingsProvider.embedBatch(texts)
    if (vectors.length !== texts.length) {
      throw new Error(`Embedding returned ${vectors.length} vectors for ${texts.length} captions`)
    }

    const storageOptions = await getCaptionStorageOptions(mediaId, media.contentHash)
    await saveCaptionEmbeddings(mediaId, vectors, EMBEDDING_MODEL_DIM, storageOptions)
    const capturedCaptions = media.aiCaptions.map((caption, i) => {
      const palette = colorResults[i]?.palette
      const next = { ...caption }
      if (palette && palette.length > 0) next.palette = [...palette]
      return next
    })
    const { mediaLibraryService } = await importMediaLibraryService()
    await mediaLibraryService.updateMediaCaptions(mediaId, capturedCaptions, {
      embeddingModel: EMBEDDING_MODEL_ID,
      embeddingDim: EMBEDDING_MODEL_DIM,
      contentHash: storageOptions.contentHash,
      sampleIntervalSec: storageOptions.sampleIntervalSec,
    })
    useMediaLibraryStore.getState().updateMediaCaptions(mediaId, capturedCaptions)

    vectors.forEach((vector, i) => {
      embeddings.set(sceneId(mediaId, i), vector)
    })
    missingEmbeddings.delete(mediaId)
  })().finally(() => {
    pendingIndexes.delete(mediaId)
  })

  pendingIndexes.set(mediaId, promise)
  return promise
}

export function indexMediaImageCaptions(mediaId: string): Promise<void> {
  const existing = pendingImageIndexes.get(mediaId)
  if (existing) return existing

  const promise = (async () => {
    const state = useMediaLibraryStore.getState()
    const media = state.mediaById[mediaId]
    if (!media || !media.aiCaptions || media.aiCaptions.length === 0) return
    if (state.taggingMediaIds.has(mediaId)) return

    const blobs: Blob[] = []
    for (const caption of media.aiCaptions) {
      if (!caption.thumbRelPath) return
      const blob = await getCaptionThumbnailBlob(caption.thumbRelPath)
      if (!blob) return
      blobs.push(blob)
    }

    await clipProvider.ensureReady()
    if (useMediaLibraryStore.getState().taggingMediaIds.has(mediaId)) return

    const vectors = await clipProvider.embedImages(blobs)
    if (vectors.length !== blobs.length) {
      throw new Error(`CLIP returned ${vectors.length} vectors for ${blobs.length} thumbnails`)
    }

    const storageOptions = await getCaptionStorageOptions(mediaId, media.contentHash)
    await saveCaptionImageEmbeddings(mediaId, vectors, CLIP_EMBEDDING_DIM, storageOptions)

    const latest = useMediaLibraryStore.getState().mediaById[mediaId]
    if (latest?.aiCaptions) {
      const { mediaLibraryService } = await importMediaLibraryService()
      await mediaLibraryService.updateMediaCaptions(mediaId, latest.aiCaptions, {
        embeddingModel: EMBEDDING_MODEL_ID,
        embeddingDim: EMBEDDING_MODEL_DIM,
        imageEmbeddingModel: CLIP_MODEL_ID,
        imageEmbeddingDim: CLIP_EMBEDDING_DIM,
        contentHash: storageOptions.contentHash ?? latest.contentHash,
        sampleIntervalSec: storageOptions.sampleIntervalSec,
      })
    }

    vectors.forEach((vector, i) => {
      imageEmbeddings.set(sceneId(mediaId, i), vector)
    })
    missingImageEmbeddings.delete(mediaId)
  })().finally(() => {
    pendingImageIndexes.delete(mediaId)
  })

  pendingImageIndexes.set(mediaId, promise)
  return promise
}

export function invalidateEmbeddingsCache(mediaId: string): void {
  const prefix = `${mediaId}:`
  for (const key of embeddings.keys()) {
    if (key.startsWith(prefix)) embeddings.delete(key)
  }
  for (const key of imageEmbeddings.keys()) {
    if (key.startsWith(prefix)) imageEmbeddings.delete(key)
  }
  for (const key of palettes.keys()) {
    if (key.startsWith(prefix)) palettes.delete(key)
  }
  missingEmbeddings.delete(mediaId)
  missingImageEmbeddings.delete(mediaId)
  pendingHydrates.delete(mediaId)
  pendingIndexes.delete(mediaId)
  pendingImageIndexes.delete(mediaId)
}

export function getEmbeddingsSnapshot(): Map<string, Float32Array> {
  return embeddings
}

export function getImageEmbeddingsSnapshot(): Map<string, Float32Array> {
  return imageEmbeddings
}

export function getPalettesSnapshot(): Map<
  string,
  Array<{ l: number; a: number; b: number; weight: number }>
> {
  return palettes
}

export function isMediaMissingEmbeddings(mediaId: string): boolean {
  return missingEmbeddings.has(mediaId)
}

export function isMediaMissingImageEmbeddings(mediaId: string): boolean {
  return missingImageEmbeddings.has(mediaId)
}
