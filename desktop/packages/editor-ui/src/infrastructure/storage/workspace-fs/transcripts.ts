import type { MediaTranscript } from '@/types/storage'
import { createLogger } from '@/shared/logging/logger'

import { requireWorkspaceRoot } from './root'
import { readJson, removeEntry } from './fs-primitives'
import { legacyTranscriptPath } from './paths'
import {
  readAiOutput,
  writeAiOutput,
  deleteAiOutput,
  getMediaIdsWithAiOutput,
  transcriptFromLegacy,
  transcriptToLegacy,
} from './ai-outputs'

const logger = createLogger('WorkspaceFS:Transcripts')

export interface TranscriptSourceFingerprint {
  fileSize?: number
  fileLastModified?: number
  duration?: number
}

export type FingerprintedMediaTranscript = MediaTranscript & {
  sourceFingerprint?: TranscriptSourceFingerprint
}

function readSourceFingerprint(params: Record<string, unknown> | undefined): TranscriptSourceFingerprint | undefined {
  const raw = params?.sourceFingerprint
  if (!raw || typeof raw !== 'object') return undefined
  const obj = raw as Record<string, unknown>
  const fp: TranscriptSourceFingerprint = {}
  if (typeof obj.fileSize === 'number' && Number.isFinite(obj.fileSize)) fp.fileSize = obj.fileSize
  if (typeof obj.fileLastModified === 'number' && Number.isFinite(obj.fileLastModified)) {
    fp.fileLastModified = obj.fileLastModified
  }
  if (typeof obj.duration === 'number' && Number.isFinite(obj.duration)) fp.duration = obj.duration
  return Object.keys(fp).length > 0 ? fp : undefined
}

/**
 * Returns `true` when a stored transcript fingerprint cannot be matched to the current media
 * source (missing fingerprint, changed size/mtime, or duration drift > 50ms).
 */
export function isTranscriptFingerprintStale(
  stored: TranscriptSourceFingerprint | undefined,
  current: TranscriptSourceFingerprint | undefined,
): boolean {
  if (!current) return false
  if (!stored) return true
  if (
    stored.fileSize !== undefined &&
    current.fileSize !== undefined &&
    stored.fileSize !== current.fileSize
  ) {
    return true
  }
  if (
    stored.fileLastModified !== undefined &&
    current.fileLastModified !== undefined &&
    stored.fileLastModified !== current.fileLastModified
  ) {
    return true
  }
  if (
    stored.duration !== undefined &&
    current.duration !== undefined &&
    Math.abs(stored.duration - current.duration) > 0.05
  ) {
    return true
  }
  return false
}

async function readLegacyTranscript(mediaId: string): Promise<FingerprintedMediaTranscript | undefined> {
  const root = requireWorkspaceRoot()
  const legacy = await readJson<FingerprintedMediaTranscript>(root, legacyTranscriptPath(mediaId))
  return legacy ?? undefined
}

export async function getTranscript(
  mediaId: string,
  expectedFingerprint?: TranscriptSourceFingerprint,
): Promise<FingerprintedMediaTranscript | undefined> {
  try {
    const envelope = await readAiOutput(mediaId, 'transcript')
    if (envelope) {
      const legacy = transcriptToLegacy(envelope) as FingerprintedMediaTranscript
      const sourceFingerprint = readSourceFingerprint(envelope.params)
      if (expectedFingerprint && isTranscriptFingerprintStale(sourceFingerprint, expectedFingerprint)) {
        return undefined
      }
      return sourceFingerprint ? { ...legacy, sourceFingerprint } : legacy
    }

    const legacy = await readLegacyTranscript(mediaId)
    if (!legacy) return undefined
    if (expectedFingerprint && isTranscriptFingerprintStale(legacy.sourceFingerprint, expectedFingerprint)) {
      return undefined
    }
    return legacy
  } catch (error) {
    logger.error(`getTranscript(${mediaId}) failed`, error)
    throw new Error(`Failed to load transcript: ${mediaId}`)
  }
}

export async function getTranscriptMediaIds(mediaIds: string[]): Promise<Set<string>> {
  if (mediaIds.length === 0) return new Set()
  try {
    const ready = await getMediaIdsWithAiOutput(mediaIds, 'transcript')
    const missing = mediaIds.filter((id) => !ready.has(id))
    if (missing.length > 0) {
      const legacyResults = await Promise.all(
        missing.map(async (id) => ((await readLegacyTranscript(id)) ? id : null)),
      )
      for (const id of legacyResults) {
        if (id) ready.add(id)
      }
    }
    return ready
  } catch (error) {
    logger.error('getTranscriptMediaIds failed', error)
    throw new Error('Failed to enumerate transcripts')
  }
}

export async function saveTranscript(
  transcript: FingerprintedMediaTranscript,
  sourceFingerprint?: TranscriptSourceFingerprint,
): Promise<FingerprintedMediaTranscript> {
  try {
    const envelope = transcriptFromLegacy(transcript)
    const fp = sourceFingerprint ?? transcript.sourceFingerprint
    const params = fp
      ? {
          ...(envelope.params ?? {}),
          sourceFingerprint: {
            ...(fp.fileSize !== undefined ? { fileSize: fp.fileSize } : {}),
            ...(fp.fileLastModified !== undefined ? { fileLastModified: fp.fileLastModified } : {}),
            ...(fp.duration !== undefined ? { duration: fp.duration } : {}),
          },
        }
      : envelope.params
    const written = await writeAiOutput({
      mediaId: envelope.mediaId,
      kind: 'transcript',
      service: envelope.service,
      model: envelope.model,
      params,
      data: envelope.data,
    })

    const root = requireWorkspaceRoot()
    void removeEntry(root, legacyTranscriptPath(transcript.mediaId)).catch((error) =>
      logger.warn(`legacy transcript cleanup failed for ${transcript.mediaId}`, error),
    )

    const result = transcriptToLegacy(written) as FingerprintedMediaTranscript
    const storedFp = readSourceFingerprint(written.params)
    return storedFp ? { ...result, sourceFingerprint: storedFp } : result
  } catch (error) {
    logger.error(`saveTranscript(${transcript.mediaId}) failed`, error)
    throw new Error(`Failed to save transcript: ${transcript.mediaId}`)
  }
}

export async function deleteTranscript(mediaId: string): Promise<void> {
  try {
    await deleteAiOutput(mediaId, 'transcript')
    const root = requireWorkspaceRoot()
    await removeEntry(root, legacyTranscriptPath(mediaId))
  } catch (error) {
    logger.error(`deleteTranscript(${mediaId}) failed`, error)
    throw new Error(`Failed to delete transcript: ${mediaId}`)
  }
}
