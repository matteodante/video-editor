import { frameToSeconds, toRate } from '@/studio/time'
import type { Subclip } from './model'

export interface PosterDeps {
  getFile: (mediaId: string) => Promise<Blob | null>
  generate: (file: Blob, options: { timestamp: number }) => Promise<Blob>
  createUrl: (blob: Blob) => string
  revokeUrl: (url: string) => void
}

interface PosterEntry {
  signature: string
  promise: Promise<string | null>
  url: string | null
}

function signatureOf(subclip: Subclip): string {
  return `${subclip.mediaId}:${subclip.startFrame}:${subclip.sourceFps}`
}

export function createPosterService(deps: PosterDeps) {
  const entries = new Map<string, PosterEntry>()
  let queue: Promise<unknown> = Promise.resolve()

  function free(entry: PosterEntry | undefined): void {
    if (entry?.url) deps.revokeUrl(entry.url)
  }

  async function make(subclip: Subclip): Promise<string | null> {
    try {
      const file = await deps.getFile(subclip.mediaId)
      if (!file) return null
      const timestamp = frameToSeconds(toRate(subclip.sourceFps), subclip.startFrame)
      return deps.createUrl(await deps.generate(file, { timestamp }))
    } catch {
      return null
    }
  }

  return {
    getPosterUrl(subclip: Subclip): Promise<string | null> {
      const signature = signatureOf(subclip)
      const known = entries.get(subclip.id)
      if (known?.signature === signature) return known.promise
      free(known)
      const entry: PosterEntry = { signature, url: null, promise: Promise.resolve(null) }
      const turn = queue.then(() => make(subclip))
      queue = turn
      entry.promise = turn.then((url) => {
        if (url === null) {
          if (entries.get(subclip.id) === entry) entries.delete(subclip.id)
        } else if (entries.get(subclip.id) === entry) {
          entry.url = url
        } else {
          deps.revokeUrl(url)
          return null
        }
        return url
      })
      entries.set(subclip.id, entry)
      return entry.promise
    },
    release(subclipId: string): void {
      free(entries.get(subclipId))
      entries.delete(subclipId)
    },
    clear(): void {
      for (const entry of entries.values()) free(entry)
      entries.clear()
    },
  }
}

export const subclipPosters = createPosterService({
  getFile: async (mediaId) => {
    const { mediaLibraryService } = await import(
      '@/features/media-library/services/media-library-service'
    )
    return mediaLibraryService.getMediaFile(mediaId)
  },
  generate: async (file, { timestamp }) => {
    const { generateThumbnail } = await import(
      '@/features/media-library/utils/thumbnail-generator'
    )
    return generateThumbnail(file as File, { timestamp, maxSize: 320, quality: 0.7 })
  },
  createUrl: (blob) => URL.createObjectURL(blob),
  revokeUrl: (url) => URL.revokeObjectURL(url),
})
