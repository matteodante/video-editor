import { createLogger } from '@/shared/logging/logger'

import { listDirectory, readJson, removeEntry, writeJsonAtomic } from './fs-primitives'
import {
  contentAiDir,
  contentAiRefsPath,
  contentCaptionCacheDir,
  contentCaptionEmbeddingsPath,
  contentCaptionImageEmbeddingsPath,
  contentCaptionThumbsDir,
  contentCaptionsJsonPath,
  contentCaptionCacheVariantKey,
} from './paths'
import { requireWorkspaceRoot } from './root'
import { withKeyLock } from './with-key-lock'

const logger = createLogger('WorkspaceFS:AiContentRefs')

interface AiContentRefs {
  schemaVersion: 1
  mediaIds: string[]
  createdAt: number
  updatedAt: number
}

function lockKey(hash: string, sampleIntervalSec?: number): string {
  const variantKey = contentCaptionCacheVariantKey(sampleIntervalSec) ?? 'legacy'
  return `ai-content-refs:${hash}:${variantKey}`
}

export async function addAiContentRef(
  hash: string,
  mediaId: string,
  sampleIntervalSec?: number,
): Promise<number> {
  const root = requireWorkspaceRoot()
  try {
    return await withKeyLock(lockKey(hash, sampleIntervalSec), async () => {
      const existing = await readJson<AiContentRefs>(
        root,
        contentAiRefsPath(hash, sampleIntervalSec),
      )
      const now = Date.now()
      const set = new Set(existing?.mediaIds ?? [])
      set.add(mediaId)
      const updated: AiContentRefs = {
        schemaVersion: 1,
        mediaIds: [...set].sort(),
        createdAt: existing?.createdAt ?? now,
        updatedAt: now,
      }
      await writeJsonAtomic(root, contentAiRefsPath(hash, sampleIntervalSec), updated)
      return updated.mediaIds.length
    })
  } catch (error) {
    logger.error(`addAiContentRef(${hash}, ${mediaId}) failed`, error)
    throw error
  }
}

export async function removeAiContentRef(
  hash: string,
  mediaId: string,
  sampleIntervalSec?: number,
): Promise<number> {
  const root = requireWorkspaceRoot()
  try {
    return await withKeyLock(lockKey(hash, sampleIntervalSec), async () => {
      const existing = await readJson<AiContentRefs>(
        root,
        contentAiRefsPath(hash, sampleIntervalSec),
      )
      if (!existing) return 0
      const remaining = existing.mediaIds.filter((id) => id !== mediaId)
      if (remaining.length === existing.mediaIds.length) {
        return remaining.length
      }
      const updated: AiContentRefs = {
        ...existing,
        mediaIds: remaining,
        updatedAt: Date.now(),
      }
      await writeJsonAtomic(root, contentAiRefsPath(hash, sampleIntervalSec), updated)
      return remaining.length
    })
  } catch (error) {
    logger.error(`removeAiContentRef(${hash}, ${mediaId}) failed`, error)
    throw error
  }
}

export async function deleteAiContent(hash: string, sampleIntervalSec?: number): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await withKeyLock(lockKey(hash, sampleIntervalSec), async () => {
      const currentRefs = await readJson<AiContentRefs>(
        root,
        contentAiRefsPath(hash, sampleIntervalSec),
      )
      if (currentRefs && currentRefs.mediaIds.length > 0) {
        return
      }

      if (contentCaptionCacheVariantKey(sampleIntervalSec)) {
        await removeEntry(root, contentCaptionCacheDir(hash, sampleIntervalSec), {
          recursive: true,
        })
        const remaining = await listDirectory(root, contentAiDir(hash)).catch(() => [])
        if (remaining.length === 0) {
          await removeEntry(root, contentAiDir(hash), { recursive: true }).catch(() => undefined)
        }
        return
      }

      const legacyEntries = [
        contentCaptionsJsonPath(hash),
        contentCaptionEmbeddingsPath(hash),
        contentCaptionImageEmbeddingsPath(hash),
        contentCaptionThumbsDir(hash),
        contentAiRefsPath(hash),
      ]
      for (const segments of legacyEntries) {
        await removeEntry(root, segments, { recursive: true }).catch(() => undefined)
      }

      const aiEntries = await listDirectory(root, contentAiDir(hash)).catch(() => [])
      if (aiEntries.length === 0) {
        await removeEntry(root, contentAiDir(hash), { recursive: true }).catch(() => undefined)
      }
    })
  } catch (error) {
    logger.warn(`deleteAiContent(${hash}) failed`, error)
  }
}
