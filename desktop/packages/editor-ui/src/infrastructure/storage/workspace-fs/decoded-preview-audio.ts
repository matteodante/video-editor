import type {
  DecodedPreviewAudio,
  DecodedPreviewAudioBin,
  DecodedPreviewAudioMeta,
} from '@/types/storage'
import { createLogger } from '@/shared/logging/logger'

import { requireWorkspaceRoot, type WorkspaceRoot } from './root'
import { readArrayBuffer, readJson, removeEntry, writeBlob, writeJsonAtomic } from './fs-primitives'
import { decodedAudioBinPath, decodedAudioDir, parseBinKey } from './paths'

const logger = createLogger('WorkspaceFS:DecodedAudio')

const META_FILENAME = 'meta.json'

function decodedAudioMetaPath(mediaId: string): string[] {
  return [...decodedAudioDir(mediaId), META_FILENAME]
}

function decodedAudioBinMetaPath(mediaId: string, binIndex: number): string[] {
  return [...decodedAudioDir(mediaId), `bin-${binIndex}.meta.json`]
}

type StoredBinMeta = Omit<DecodedPreviewAudioBin, 'left' | 'right'>

async function readMeta(
  root: WorkspaceRoot,
  mediaId: string,
): Promise<DecodedPreviewAudioMeta | undefined> {
  const meta = await readJson<DecodedPreviewAudioMeta>(root, decodedAudioMetaPath(mediaId))
  return meta ?? undefined
}

async function readBin(
  root: WorkspaceRoot,
  mediaId: string,
  binIndex: number,
): Promise<DecodedPreviewAudioBin | undefined> {
  const binMeta = await readJson<StoredBinMeta>(root, decodedAudioBinMetaPath(mediaId, binIndex))
  if (!binMeta) return undefined
  const left = await readArrayBuffer(root, decodedAudioBinPath(mediaId, 'left', binIndex))
  const right = await readArrayBuffer(root, decodedAudioBinPath(mediaId, 'right', binIndex))
  if (!left || !right) return undefined
  return { ...binMeta, left, right }
}

export async function getDecodedPreviewAudio(id: string): Promise<DecodedPreviewAudio | undefined> {
  const root = requireWorkspaceRoot()
  try {
    const binKey = parseBinKey(id)
    if (binKey) {
      return await readBin(root, binKey.mediaId, binKey.binIndex)
    }
    return await readMeta(root, id)
  } catch (error) {
    logger.error(`getDecodedPreviewAudio(${id}) failed`, error)
    return undefined
  }
}

export async function writeDecodedPreviewAudioToRoot(
  root: WorkspaceRoot,
  data: DecodedPreviewAudio,
): Promise<void> {
  try {
    if (data.kind === 'meta') {
      await writeJsonAtomic(root, decodedAudioMetaPath(data.mediaId), data)
      return
    }
    if (data.kind === 'bin') {
      const { left, right, ...rest } = data
      await writeJsonAtomic(root, decodedAudioBinMetaPath(data.mediaId, data.binIndex), rest)
      await writeBlob(
        root,
        decodedAudioBinPath(data.mediaId, 'left', data.binIndex),
        new Uint8Array(left),
      )
      await writeBlob(
        root,
        decodedAudioBinPath(data.mediaId, 'right', data.binIndex),
        new Uint8Array(right),
      )
      return
    }
  } catch (error) {
    logger.error(`writeDecodedPreviewAudioToRoot(${data.id}) failed`, error)
    throw error
  }
}

export async function saveDecodedPreviewAudio(data: DecodedPreviewAudio): Promise<void> {
  await writeDecodedPreviewAudioToRoot(requireWorkspaceRoot(), data)
}

export async function deleteDecodedPreviewAudio(mediaId: string): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await removeEntry(root, decodedAudioDir(mediaId), { recursive: true })
  } catch (error) {
    logger.error(`deleteDecodedPreviewAudio(${mediaId}) failed`, error)
  }
}
