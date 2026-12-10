import { useEffect } from 'react'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { createLogger } from '@/shared/logging/logger'
import { getHostBridge } from '@/studio/desktop/bridge'
import type { MediaMetadata } from '@/types/storage'
import { useMediaLibraryStore } from '../deps/media-library'
import { useMixerStore } from '../stores/mixer-store'

const logger = createLogger('AudioMixer')
const probing = new Set<string>()

/** Asks the engine how many audio channels a media file has, once per file; records 0 when it has none. */
function probeChannels(media: MediaMetadata): void {
  if (probing.has(media.id)) return
  const absPath = buildProjectMediaMap([media], getWorkspaceRoot())[media.id]
  const mediaBridge = getHostBridge()?.media
  if (!absPath || !mediaBridge) return
  probing.add(media.id)
  mediaBridge
    .probe(absPath)
    .then((result) => useMixerStore.getState().setProbedChannels(media.id, result.audioChannels ?? 0))
    .catch((error: unknown) => logger.warn('Channel probe failed', error))
    .finally(() => probing.delete(media.id))
}

/**
 * The audio channel count of a clip's source media: recorded at import, or probed once for media
 * imported before the count was recorded. `null` while unknown.
 */
export function useSourceChannelCount(mediaId: string | undefined): number | null {
  const media = useMediaLibraryStore((s) => (mediaId ? s.mediaById[mediaId] : undefined))
  const probed = useMixerStore((s) => (mediaId ? s.probedChannels[mediaId] : undefined))
  const recorded = media?.audioChannels
  const needsProbe = media !== undefined && recorded === undefined && probed === undefined

  useEffect(() => {
    if (needsProbe && media) probeChannels(media)
  }, [media, needsProbe])

  return recorded ?? probed ?? null
}
