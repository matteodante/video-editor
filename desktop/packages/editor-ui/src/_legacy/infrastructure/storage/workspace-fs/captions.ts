import type { MediaCaption } from '@/_legacy/infrastructure/analysis/media-tagger'
import { createLogger } from '@/shared/logging/logger'

import { addAiContentRef, deleteAiContent, removeAiContentRef } from './ai-content-refs'
import {
  readAiOutput,
  readAiOutputAt,
  writeAiOutput,
  writeAiOutputAt,
  deleteAiOutput,
  deleteAiOutputAt,
  type AiOutput,
} from './ai-outputs'
import { readArrayBuffer, readBlob, removeEntry, writeBlob } from './fs-primitives'
import {
  aiOutputPath,
  captionEmbeddingsPath,
  captionImageEmbeddingsPath,
  captionThumbPath,
  captionThumbRelPath,
  captionThumbsDir,
  contentCaptionEmbeddingsPath,
  contentCaptionImageEmbeddingsPath,
  contentCaptionThumbPath,
  contentCaptionThumbRelPath,
  contentCaptionsJsonPath,
} from './paths'
import { requireWorkspaceRoot } from './root'

const logger = createLogger('WorkspaceFS:Captions')

interface SaveCaptionsInput {
  mediaId: string
  captions: MediaCaption[]
  service: string
  model: string
  sampleIntervalSec?: number
  embeddingModel?: string
  embeddingDim?: number
  imageEmbeddingModel?: string
  imageEmbeddingDim?: number
  contentHash?: string
}

interface ContentKeyedOptions {
  contentHash?: string
  sampleIntervalSec?: number
}

interface ResolvedSharedCaptionCache {
  envelope: AiOutput<'captions'>
  sampleIntervalSec?: number
}

function resolveSampleIntervalSec(
  input: { sampleIntervalSec?: number } | undefined,
  fallback: Record<string, unknown> | undefined,
): number | undefined {
  if (input?.sampleIntervalSec !== undefined) return input.sampleIntervalSec
  const fromParams = fallback?.sampleIntervalSec
  return typeof fromParams === 'number' ? fromParams : undefined
}

async function resolveSharedCaptionCache(
  hash: string,
  sampleIntervalSec?: number,
): Promise<ResolvedSharedCaptionCache | undefined> {
  const variantEnvelope =
    sampleIntervalSec === undefined
      ? undefined
      : await readAiOutputAt(contentCaptionsJsonPath(hash, sampleIntervalSec), 'captions')
  if (variantEnvelope) {
    return { envelope: variantEnvelope, sampleIntervalSec }
  }

  const legacyEnvelope = await readAiOutputAt(contentCaptionsJsonPath(hash), 'captions')
  if (!legacyEnvelope) return undefined
  const legacyInterval = resolveSampleIntervalSec(legacyEnvelope.data, legacyEnvelope.params)
  if (
    sampleIntervalSec !== undefined &&
    legacyInterval !== undefined &&
    Math.abs(legacyInterval - sampleIntervalSec) >= 0.01
  ) {
    return undefined
  }
  return {
    envelope: legacyEnvelope,
    sampleIntervalSec: legacyInterval,
  }
}

export async function getCaptionsByContentHash(
  hash: string,
  sampleIntervalSec?: number,
): Promise<AiOutput<'captions'> | undefined> {
  try {
    return (await resolveSharedCaptionCache(hash, sampleIntervalSec))?.envelope
  } catch (error) {
    logger.warn(`getCaptionsByContentHash(${hash}) failed`, error)
    return undefined
  }
}

export async function saveCaptions(input: SaveCaptionsInput): Promise<MediaCaption[]> {
  const data = {
    sampleIntervalSec: input.sampleIntervalSec,
    embeddingModel: input.embeddingModel,
    embeddingDim: input.embeddingDim,
    imageEmbeddingModel: input.imageEmbeddingModel,
    imageEmbeddingDim: input.imageEmbeddingDim,
    contentHash: input.contentHash,
    captions: input.captions,
  }

  let priorContentHash: string | undefined
  let priorSampleIntervalSec: number | undefined
  if (input.contentHash) {
    try {
      const prior = await readAiOutput(input.mediaId, 'captions')
      priorContentHash = prior?.data.contentHash
      priorSampleIntervalSec = resolveSampleIntervalSec(prior?.data, prior?.params)
    } catch {
      priorContentHash = undefined
      priorSampleIntervalSec = undefined
    }
  }

  try {
    const written = await writeAiOutput({
      mediaId: input.mediaId,
      kind: 'captions',
      service: input.service,
      model: input.model,
      params:
        input.sampleIntervalSec !== undefined ? { sampleIntervalSec: input.sampleIntervalSec } : {},
      data,
    })

    if (input.contentHash) {
      const mirrorPath = contentCaptionsJsonPath(input.contentHash, input.sampleIntervalSec)
      let mirrorWritten = false
      try {
        await writeAiOutputAt(mirrorPath, {
          mediaId: input.mediaId,
          kind: 'captions',
          service: input.service,
          model: input.model,
          params:
            input.sampleIntervalSec !== undefined
              ? { sampleIntervalSec: input.sampleIntervalSec }
              : {},
          data,
        })
        mirrorWritten = true
        await addAiContentRef(input.contentHash, input.mediaId, input.sampleIntervalSec)
        if (
          priorContentHash &&
          (priorContentHash !== input.contentHash ||
            priorSampleIntervalSec !== input.sampleIntervalSec)
        ) {
          try {
            await deleteSharedCaptionsIfUnreferenced(
              priorContentHash,
              input.mediaId,
              priorSampleIntervalSec,
            )
          } catch (error) {
            logger.warn(
              `saveCaptions: failed to release prior ref ${priorContentHash} for ${input.mediaId}`,
              error,
            )
          }
        }
      } catch (error) {
        logger.warn(`saveCaptions: content-cache mirror failed for ${input.contentHash}`, error)
        if (mirrorWritten) {
          await deleteAiOutputAt(mirrorPath).catch((rollbackError) => {
            logger.warn(
              `saveCaptions: failed to roll back orphaned mirror at ${input.contentHash}`,
              rollbackError,
            )
          })
        }
      }
    }

    return written.data.captions
  } catch (error) {
    logger.error(`saveCaptions(${input.mediaId}) failed`, error)
    throw new Error(`Failed to save captions: ${input.mediaId}`)
  }
}

export async function getCaptionsEmbeddingsMeta(mediaId: string): Promise<{
  sampleIntervalSec?: number
  embeddingModel?: string
  embeddingDim?: number
  imageEmbeddingModel?: string
  imageEmbeddingDim?: number
  contentHash?: string
} | null> {
  const envelope = await readAiOutput(mediaId, 'captions')
  if (!envelope) return null
  return {
    sampleIntervalSec: resolveSampleIntervalSec(envelope.data, envelope.params),
    embeddingModel: envelope.data.embeddingModel,
    embeddingDim: envelope.data.embeddingDim,
    imageEmbeddingModel: envelope.data.imageEmbeddingModel,
    imageEmbeddingDim: envelope.data.imageEmbeddingDim,
    contentHash: envelope.data.contentHash,
  }
}

export async function saveCaptionEmbeddings(
  mediaId: string,
  vectors: Float32Array[],
  embeddingDim: number,
  opts: ContentKeyedOptions = {},
): Promise<void> {
  if (vectors.length === 0) return
  const root = requireWorkspaceRoot()
  const packed = new Float32Array(vectors.length * embeddingDim)
  vectors.forEach((vector, index) => {
    if (vector.length !== embeddingDim) {
      throw new Error(
        `Embedding dim mismatch at index ${index}: got ${vector.length}, expected ${embeddingDim}`,
      )
    }
    packed.set(vector, index * embeddingDim)
  })
  const target = opts.contentHash
    ? contentCaptionEmbeddingsPath(opts.contentHash, opts.sampleIntervalSec)
    : captionEmbeddingsPath(mediaId)
  try {
    await writeBlob(root, target, packed.buffer)
  } catch (error) {
    logger.error(`saveCaptionEmbeddings(${mediaId}) failed`, error)
    throw new Error(`Failed to save caption embeddings: ${mediaId}`)
  }
}

export async function getCaptionEmbeddings(
  mediaId: string,
  embeddingDim: number,
  expectedCount: number,
  opts: ContentKeyedOptions = {},
): Promise<Float32Array[] | null> {
  if (expectedCount === 0) return []
  const root = requireWorkspaceRoot()
  const sharedTarget = opts.contentHash
    ? contentCaptionEmbeddingsPath(opts.contentHash, opts.sampleIntervalSec)
    : null
  try {
    let buffer = sharedTarget ? await readArrayBuffer(root, sharedTarget) : null
    if (!buffer && sharedTarget && opts.sampleIntervalSec !== undefined) {
      buffer = await readArrayBuffer(root, contentCaptionEmbeddingsPath(opts.contentHash!))
    }
    if (!buffer) {
      buffer = await readArrayBuffer(root, captionEmbeddingsPath(mediaId))
    }
    if (!buffer) return null
    const expectedFloats = expectedCount * embeddingDim
    const got = buffer.byteLength / Float32Array.BYTES_PER_ELEMENT
    if (got !== expectedFloats) {
      logger.warn(
        `getCaptionEmbeddings(${mediaId}): bin has ${got} floats, expected ${expectedFloats} — treating as stale`,
      )
      return null
    }
    const packed = new Float32Array(buffer)
    const vectors: Float32Array[] = []
    for (let i = 0; i < expectedCount; i += 1) {
      vectors.push(packed.slice(i * embeddingDim, (i + 1) * embeddingDim))
    }
    return vectors
  } catch (error) {
    logger.warn(`getCaptionEmbeddings(${mediaId}) failed`, error)
    return null
  }
}

export async function deleteCaptionEmbeddings(
  mediaId: string,
  opts: ContentKeyedOptions = {},
): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await removeEntry(root, captionEmbeddingsPath(mediaId))
  } catch (error) {
    logger.warn(`deleteCaptionEmbeddings(${mediaId}) failed`, error)
  }
  try {
    await removeEntry(root, captionImageEmbeddingsPath(mediaId))
  } catch (error) {
    logger.warn(`deleteCaptionImageEmbeddings(${mediaId}) failed`, error)
  }
  void opts.contentHash
}

export async function saveCaptionImageEmbeddings(
  mediaId: string,
  vectors: Float32Array[],
  embeddingDim: number,
  opts: ContentKeyedOptions = {},
): Promise<void> {
  if (vectors.length === 0) return
  const root = requireWorkspaceRoot()
  const packed = new Float32Array(vectors.length * embeddingDim)
  vectors.forEach((vector, index) => {
    if (vector.length !== embeddingDim) {
      throw new Error(
        `Image embedding dim mismatch at index ${index}: got ${vector.length}, expected ${embeddingDim}`,
      )
    }
    packed.set(vector, index * embeddingDim)
  })
  const target = opts.contentHash
    ? contentCaptionImageEmbeddingsPath(opts.contentHash, opts.sampleIntervalSec)
    : captionImageEmbeddingsPath(mediaId)
  try {
    await writeBlob(root, target, packed.buffer)
  } catch (error) {
    logger.error(`saveCaptionImageEmbeddings(${mediaId}) failed`, error)
    throw new Error(`Failed to save caption image embeddings: ${mediaId}`)
  }
}

export async function getCaptionImageEmbeddings(
  mediaId: string,
  embeddingDim: number,
  expectedCount: number,
  opts: ContentKeyedOptions = {},
): Promise<Float32Array[] | null> {
  if (expectedCount === 0) return []
  const root = requireWorkspaceRoot()
  const sharedTarget = opts.contentHash
    ? contentCaptionImageEmbeddingsPath(opts.contentHash, opts.sampleIntervalSec)
    : null
  try {
    let buffer = sharedTarget ? await readArrayBuffer(root, sharedTarget) : null
    if (!buffer && sharedTarget && opts.sampleIntervalSec !== undefined) {
      buffer = await readArrayBuffer(root, contentCaptionImageEmbeddingsPath(opts.contentHash!))
    }
    if (!buffer) {
      buffer = await readArrayBuffer(root, captionImageEmbeddingsPath(mediaId))
    }
    if (!buffer) return null
    const expectedFloats = expectedCount * embeddingDim
    const got = buffer.byteLength / Float32Array.BYTES_PER_ELEMENT
    if (got !== expectedFloats) {
      logger.warn(
        `getCaptionImageEmbeddings(${mediaId}): bin has ${got} floats, expected ${expectedFloats} — treating as stale`,
      )
      return null
    }
    const packed = new Float32Array(buffer)
    const vectors: Float32Array[] = []
    for (let i = 0; i < expectedCount; i += 1) {
      vectors.push(packed.slice(i * embeddingDim, (i + 1) * embeddingDim))
    }
    return vectors
  } catch (error) {
    logger.warn(`getCaptionImageEmbeddings(${mediaId}) failed`, error)
    return null
  }
}

export async function saveCaptionThumbnail(
  mediaId: string,
  index: number,
  blob: Blob,
  opts: ContentKeyedOptions = {},
): Promise<string> {
  const root = requireWorkspaceRoot()
  const segments = opts.contentHash
    ? contentCaptionThumbPath(opts.contentHash, index, opts.sampleIntervalSec)
    : captionThumbPath(mediaId, index)
  const relPath = opts.contentHash
    ? contentCaptionThumbRelPath(opts.contentHash, index, opts.sampleIntervalSec)
    : captionThumbRelPath(mediaId, index)
  try {
    await writeBlob(root, segments, blob)
    return relPath
  } catch (error) {
    logger.error(`saveCaptionThumbnail(${mediaId}, ${index}) failed`, error)
    throw new Error(`Failed to save caption thumbnail: ${mediaId}#${index}`)
  }
}

export async function getCaptionThumbnailBlob(relPath: string): Promise<Blob | null> {
  const root = requireWorkspaceRoot()
  const segments = relPath.split('/').filter(Boolean)
  if (segments.length === 0) return null
  try {
    return await readBlob(root, segments)
  } catch (error) {
    logger.warn(`getCaptionThumbnailBlob(${relPath}) failed`, error)
    return null
  }
}

export async function probeCaptionThumbnail(
  mediaId: string,
  captionIndex: number,
  opts: ContentKeyedOptions = {},
): Promise<string | null> {
  if (opts.contentHash) {
    const shared = contentCaptionThumbRelPath(
      opts.contentHash,
      captionIndex,
      opts.sampleIntervalSec,
    )
    if (await getCaptionThumbnailBlob(shared)) return shared
    if (opts.sampleIntervalSec !== undefined) {
      const legacyShared = contentCaptionThumbRelPath(opts.contentHash, captionIndex)
      if (await getCaptionThumbnailBlob(legacyShared)) return legacyShared
    }
  }
  const local = captionThumbRelPath(mediaId, captionIndex)
  return (await getCaptionThumbnailBlob(local)) ? local : null
}

export async function deleteCaptionThumbnails(mediaId: string): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await removeEntry(root, captionThumbsDir(mediaId), { recursive: true })
  } catch (error) {
    logger.warn(`deleteCaptionThumbnails(${mediaId}) failed`, error)
  }
}

async function deleteSharedCaptionsIfUnreferenced(
  hash: string,
  mediaId: string,
  sampleIntervalSec?: number,
): Promise<void> {
  try {
    const remaining = await removeAiContentRef(hash, mediaId, sampleIntervalSec)
    if (remaining === 0) {
      await deleteAiContent(hash, sampleIntervalSec)
    }
  } catch (error) {
    logger.warn(`deleteSharedCaptionsIfUnreferenced(${hash}, ${mediaId}) failed`, error)
  }
}

export async function deleteCaptions(mediaId: string): Promise<void> {
  let contentHash: string | undefined
  let sampleIntervalSec: number | undefined
  try {
    const envelope = await readAiOutput(mediaId, 'captions')
    contentHash = envelope?.data.contentHash
    sampleIntervalSec = resolveSampleIntervalSec(envelope?.data, envelope?.params)
  } catch {
    contentHash = undefined
    sampleIntervalSec = undefined
  }

  try {
    await deleteAiOutput(mediaId, 'captions')
    await deleteCaptionThumbnails(mediaId)
    await deleteCaptionEmbeddings(mediaId)
  } catch (error) {
    logger.error(`deleteCaptions(${mediaId}) failed`, error)
    throw new Error(`Failed to delete captions: ${mediaId}`)
  }

  if (contentHash) {
    await deleteSharedCaptionsIfUnreferenced(contentHash, mediaId, sampleIntervalSec)
  }
}

export async function adoptCaptionsFromCache(
  mediaId: string,
  hash: string,
  sampleIntervalSec?: number,
): Promise<AiOutput<'captions'> | undefined> {
  const resolved = await resolveSharedCaptionCache(hash, sampleIntervalSec)
  if (!resolved) return undefined
  const { envelope, sampleIntervalSec: resolvedInterval } = resolved

  const adoptedEnvelope: AiOutput<'captions'> = {
    ...envelope,
    data: {
      ...envelope.data,
      contentHash: hash,
      sampleIntervalSec: resolvedInterval ?? envelope.data.sampleIntervalSec,
    },
  }

  try {
    await writeAiOutputAt(aiOutputPath(mediaId, 'captions'), {
      mediaId,
      kind: 'captions',
      service: envelope.service,
      model: envelope.model,
      params: envelope.params,
      data: adoptedEnvelope.data,
    })
    await addAiContentRef(hash, mediaId, resolvedInterval)
    return adoptedEnvelope
  } catch (error) {
    logger.warn(`adoptCaptionsFromCache(${mediaId}, ${hash}) failed`, error)
    try {
      await deleteAiOutputAt(
        aiOutputPath(mediaId, 'captions'),
        `adoptCaptionsFromCache: rollback ${mediaId}`,
      )
    } catch {
      // ignore rollback failure; worst case is a stale envelope on disk
    }
    return undefined
  }
}
