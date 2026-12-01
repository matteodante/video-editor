/**
 * `studio.scenes`: the AI analysis of the library (design D7: every editor
 * function reaches the agent). Implemented by `createScenesApi(): ScenesApi`.
 *
 * The Scene Browser's own functions over its own data: the analysis pass the
 * editor's Analyze with AI runs, the scenes it leaves on every file, and the
 * ranking its search does. Analysis writes per-file caches and never touches
 * the timeline, so no call here is an undo step.
 *
 * Reads build plain JSON copies field by field from the library's records; a
 * caller never gets a store object it could mutate. The scene's range is the
 * file's own time, so the frames it answers are what `clips.addMany` takes as
 * `sourceStart` and `sourceEnd`.
 */

import type { MediaMetadata } from '@/types/storage'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { mediaAnalysisService } from '@/features/media-library/services/media-analysis-service'
import {
  rankScenes,
  type RankableScene,
  type ScoredScene,
} from '@/features/scene-browser/utils/rank'
import { semanticRank } from '@/features/scene-browser/utils/semantic-rank'
import { embeddingsProvider } from '@/_legacy/infrastructure/analysis/embeddings'
import { requireMedia } from '../context'
import { invalidArgumentError, studioError } from '../errors'
import type {
  MediaId,
  SceneInfo,
  SceneMatch,
  ScenesAnalyzeResult,
  ScenesSearchMode,
  ScenesApi,
} from '../types'

/** The message of a failed promise, for an `INTERNAL` error. */
function failureMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/**
 * The ids as an array, rejecting a caller that sent something else. An empty
 * array names no file at all, so it is rejected too: `analyze` with no ids is
 * the whole library.
 */
function requireAnalyzeIds(value: unknown): MediaId[] {
  if (!Array.isArray(value)) {
    throw invalidArgumentError({
      method: 'scenes.analyze',
      argument: 'ids',
      expectation: 'an array of media ids, or no ids for the whole library',
      value,
    })
  }
  if (value.length === 0) {
    throw invalidArgumentError({
      method: 'scenes.analyze',
      argument: 'ids',
      expectation: 'a non-empty array of media ids, or no ids for the whole library',
      value,
    })
  }
  return value as MediaId[]
}

/** `value` as a search mode, or the default when the caller left it out. */
function requireSearchMode(value: unknown): ScenesSearchMode {
  if (value === undefined) return 'keyword'
  if (value === 'keyword' || value === 'semantic' || value === 'color') return value
  throw invalidArgumentError({
    method: 'scenes.search',
    argument: 'mode',
    expectation: 'one of "keyword", "semantic" or "color"',
    value,
    valid: ['keyword', 'semantic', 'color'],
  })
}

/**
 * The search's limit: the most matches to return. Defaults to 50; a caller
 * wanting everything names a number itself.
 */
function requireLimit(value: unknown): number {
  if (value === undefined) return 50
  if (typeof value === 'number' && Number.isInteger(value) && value >= 1 && value <= 500) {
    return value
  }
  throw invalidArgumentError({
    method: 'scenes.search',
    argument: 'limit',
    expectation: 'an integer from 1 to 500',
    value,
  })
}

/** `value` as the search's text. */
function requireQuery(value: unknown): string {
  if (typeof value !== 'string' || value.trim().length === 0) {
    throw invalidArgumentError({
      method: 'scenes.search',
      argument: 'query',
      expectation: 'a non-empty search text',
      value,
    })
  }
  return value
}

/**
 * `value` as the ids the search is scoped to, every one validated before the
 * search starts, or undefined for the whole library.
 */
function requireSearchIds(value: unknown): MediaId[] | undefined {
  if (value === undefined) return undefined
  if (!Array.isArray(value)) {
    throw invalidArgumentError({
      method: 'scenes.search',
      argument: 'mediaIds',
      expectation: 'an array of media ids, or no ids for the whole library',
      value,
    })
  }
  const ids = value as MediaId[]
  for (const id of ids) requireMedia(id, 'scenes.search', 'mediaIds')
  return ids
}

/** One caption record of a file, as the library mirrors it. */
type CaptionMirror = NonNullable<MediaMetadata['aiCaptions']>[number]

/** The scene's range in frames of the file, for `clips.addMany`. */
function frameOf(second: number, fps: number): number {
  return Math.round(second * fps)
}

/**
 * The scenes of one file, as `list` answers them: every caption with the range
 * it covers, the next caption's start as its end, the file's duration for the
 * last one. A file the analysis has not reached yet has none.
 */
function scenesOf(media: MediaMetadata): SceneInfo[] {
  const captions = media.aiCaptions
  if (!captions || captions.length === 0) return []
  const fps = media.fps > 0 ? media.fps : 30
  const duration = media.duration > 0 ? media.duration : captions[captions.length - 1]!.timeSec
  return captions.map((caption: CaptionMirror, index: number): SceneInfo => {
    const startSec = caption.timeSec
    const endSec = index + 1 < captions.length ? captions[index + 1]!.timeSec : duration
    const end = endSec > startSec ? endSec : startSec
    return {
      mediaId: media.id,
      index,
      startSec,
      endSec: end,
      startFrame: frameOf(startSec, fps),
      endFrame: frameOf(end, fps),
      text: caption.text,
      ...(caption.sceneData ? { sceneData: { ...caption.sceneData } } : {}),
      ...(caption.palette ? { palette: caption.palette.map((color) => ({ ...color })) } : {}),
      ...(caption.thumbRelPath ? { thumbRelPath: caption.thumbRelPath } : {}),
    }
  })
}

/** One scene the ranking walks, with the id the rankers score it by. */
interface RankableEntry {
  scene: RankableScene
  info: SceneInfo
}

/**
 * The scenes the search ranks: every analyzed file's scenes, in the order the
 * library lists the files, scoped to `mediaIds` when it names some. A file
 * being analyzed right now is skipped — its captions are about to be
 * replaced, exactly as the Scene Browser hides them.
 */
function rankableEntries(mediaIds: readonly MediaId[] | undefined): RankableEntry[] {
  const scoped = mediaIds ? new Set(mediaIds) : null
  const store = useMediaLibraryStore.getState()
  const entries: RankableEntry[] = []
  for (const media of store.mediaItems) {
    if (scoped && !scoped.has(media.id)) continue
    if (store.taggingMediaIds.has(media.id)) continue
    for (const info of scenesOf(media)) {
      entries.push({
        scene: {
          id: `${media.id}:${info.index}`,
          mediaId: media.id,
          mediaFileName: media.fileName,
          timeSec: info.startSec,
          text: info.text,
          ...(info.thumbRelPath ? { thumbRelPath: info.thumbRelPath } : {}),
          ...(info.palette ? { palette: info.palette } : {}),
        },
        info,
      })
    }
  }
  return entries
}

/**
 * The per-scene text embeddings and palettes, read from the records
 * themselves: the search answers without the Scene Browser's in-memory
 * caches, which fill while the panel is open.
 */
function recordVectors(entries: readonly RankableEntry[]): {
  embeddings: Map<string, Float32Array>
  palettes: Map<string, NonNullable<SceneInfo['palette']>>
} {
  const store = useMediaLibraryStore.getState()
  const embeddings = new Map<string, Float32Array>()
  const palettes = new Map<string, NonNullable<SceneInfo['palette']>>()
  for (const entry of entries) {
    const caption = store.mediaById[entry.scene.mediaId]?.aiCaptions?.[entry.info.index]
    if (caption?.embedding) embeddings.set(entry.scene.id, Float32Array.from(caption.embedding))
    if (entry.info.palette) palettes.set(entry.scene.id, entry.info.palette)
  }
  return { embeddings, palettes }
}

/**
 * Rank the scenes the way the mode ranks them. Keyword is the ranking
 * itself; semantic embeds the query on this machine and falls back to
 * keyword when the ranker answers nothing (a caption without an embedding
 * is dropped by it — semantic-rank.ts's own doc asks callers to) or the
 * embedding fails; color reaches the ranker's own palette lane with an
 * empty query embedding, exactly as the Scene Browser reaches it.
 */
async function rankByMode(
  mode: ScenesSearchMode,
  query: string,
  entries: readonly RankableEntry[],
): Promise<ScoredScene[]> {
  const scenes = entries.map((entry) => entry.scene)
  const { embeddings, palettes } = recordVectors(entries)

  if (mode === 'semantic') {
    try {
      const queryEmbedding = await embeddingsProvider.embed(query.trim())
      const ranked = semanticRank(queryEmbedding, scenes, embeddings, { query, palettes })
      if (ranked.length > 0) return ranked
    } catch {
      // The keyword ranking below answers instead.
    }
    return rankScenes(query, scenes)
  }
  if (mode === 'color') {
    return semanticRank(new Float32Array(0), scenes, new Map(), { query, palettes })
  }
  return rankScenes(query, scenes)
}

/**
 * The `studio.scenes` namespace: `analyze`, `list` and `search` over
 * `mediaAnalysisService` and the library's caption mirror. None of them is an
 * undo step.
 * @example const scenes = createScenesApi()
 */
export function createScenesApi(): ScenesApi {
  return {
    async analyze(ids, options) {
      const requested = ids === undefined ? undefined : [...new Set(requireAnalyzeIds(ids))]
      // Named ids are validated before the pass starts: a batch that names one
      // missing file analyzes nothing, so the caller fixes the list and retries.
      if (requested) {
        for (const id of requested) requireMedia(id, 'scenes.analyze', 'ids')
      }
      // One pass at a time, as the editor runs it: a second call while one is
      // running would silently analyze nothing.
      if (useMediaLibraryStore.getState().analysisProgress) {
        throw studioError({
          code: 'CONFLICT',
          method: 'scenes.analyze',
          message: 'an analysis is already running',
          hint: 'Wait for it and read studio.scenes.list afterwards; the editor shows its progress.',
        })
      }
      const onlyMissing = options?.onlyMissing ?? requested === undefined
      let result: ScenesAnalyzeResult
      try {
        result = await mediaAnalysisService.analyzeBatch({
          ...(requested ? { mediaIds: requested } : {}),
          onlyMissing,
        })
      } catch (error) {
        throw studioError({
          code: 'INTERNAL',
          method: 'scenes.analyze',
          message: `the analysis failed: ${failureMessage(error)}`,
        })
      }
      return result
    },

    list(mediaId) {
      return scenesOf(requireMedia(mediaId, 'scenes.list', 'mediaId'))
    },

    async search(query, options) {
      const text = requireQuery(query)
      const mode = requireSearchMode(options?.mode)
      const limit = requireLimit(options?.limit)
      const requestedIds = requireSearchIds(options?.mediaIds)
      const entries = rankableEntries(requestedIds)
      if (entries.length === 0) return []

      const byId = new Map(entries.map((entry) => [entry.scene.id, entry.info]))
      const ranked = await rankByMode(mode, text, entries)

      return ranked
        .flatMap((scene): SceneMatch[] => {
          const info = byId.get(scene.id)
          return info ? [{ ...info, score: scene.score }] : []
        })
        .slice(0, limit)
    },
  }
}
