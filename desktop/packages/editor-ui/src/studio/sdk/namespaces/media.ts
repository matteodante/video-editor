/**
 * `studio.media`: the media library (design §4.2).
 *
 * The library is workspace state, not timeline state: importing and removing
 * media never runs a command and never enters the timeline's undo history
 * (design §3.4), so no method here comes from `transaction` and none of them
 * adds an undo step.
 *
 * Reads build plain JSON copies field by field from the library's records
 * (`MediaMetadata`); a caller never gets a store object it could mutate.
 */

import type { AiBridge } from '@editor/host-bridge'
import type { MediaMetadata, MediaTranscript } from '@/types/storage'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { getMediaType } from '@/features/media-library/utils/validation'
import { resolveMediaUrl } from '@/features/media-library/utils/media-resolver'
import {
  cancelMediaTranscriptionJob,
  runMediaTranscriptionJob,
  type MediaTranscriptionJobResult,
} from '@/features/media-library/services/media-transcription-runner'
import { requireMedia } from '../context'
import { invalidArgumentError, studioError } from '../errors'
import type {
  MediaApi,
  MediaFilter,
  MediaInfo,
  MediaTranscriptInfo,
} from '../types'

/** The message of a failed promise, for an `INTERNAL` error. */
function failureMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** The JSON copy of one library record (design §4.2: never a store object). */
function toMediaInfo(media: MediaMetadata): MediaInfo {
  return {
    id: media.id,
    fileName: media.fileName,
    mimeType: media.mimeType,
    type: getMediaType(media.mimeType),
    fileSize: media.fileSize,
    duration: media.duration,
    width: media.width,
    height: media.height,
    fps: media.fps,
    codec: media.codec,
    bitrate: media.bitrate,
    createdAt: media.createdAt,
    updatedAt: media.updatedAt,
  }
}

/**
 * The handles as an array, rejecting a caller that sent something else (the
 * MCP passes JSON, so the type alone does not protect the import).
 */
function requireHandles(value: unknown): FileSystemFileHandle[] {
  if (!Array.isArray(value)) {
    throw invalidArgumentError({
      method: 'media.import',
      argument: 'handles',
      expectation: 'an array of FileSystemFileHandle',
      value,
    })
  }
  return value as FileSystemFileHandle[]
}

/**
 * The storage mode to pass to the library, or `undefined` to leave the app's
 * default in place (design §0, decision 7; task 1.2 makes `link` the default).
 */
function requireStorageMode(value: unknown): 'copy' | 'link' | undefined {
  if (value === undefined) return undefined
  if (value === 'copy' || value === 'link') return value
  throw invalidArgumentError({
    method: 'media.import',
    argument: 'storageMode',
    expectation: 'one of "copy" or "link"',
    value,
    valid: ['copy', 'link'],
  })
}

/** The ids as an array, rejecting a caller that sent something else. */
function requireMediaIds(value: unknown): string[] {
  if (!Array.isArray(value)) {
    throw invalidArgumentError({
      method: 'media.remove',
      argument: 'ids',
      expectation: 'an array of media ids',
      value,
    })
  }
  return value as string[]
}

/**
 * Throw unless this page can read a file handle at all. A page without the
 * File System Access API cannot resolve a handle into a file, so the import
 * never starts; the caller needs the desktop app or a Chromium browser.
 */
function requireFileHandleSupport(): void {
  if (typeof FileSystemFileHandle !== 'undefined') return
  throw studioError({
    code: 'UNSUPPORTED',
    method: 'media.import',
    message: 'this browser cannot read file handles (File System Access is missing)',
    hint: 'Import needs the desktop app or a Chromium browser; studio.media.import takes FileSystemFileHandles.',
  })
}

/** The number of handles, as the subject of an import failure message. */
function importSubject(count: number): string {
  if (count === 1) return 'the file'
  return `all ${count} files`
}

/** `value` as a model id the engine offers, or undefined when the caller left it out. */
async function requireTranscribeModel(ai: AiBridge, value: unknown): Promise<string | undefined> {
  if (value === undefined) return undefined
  const offered = (await ai.models()).map((model) => model.id)
  if (typeof value === 'string' && offered.includes(value)) return value
  throw invalidArgumentError({
    method: 'media.transcribe',
    argument: 'model',
    expectation: 'a model id the transcription engine offers',
    value,
    valid: offered,
  })
}

/** `value` as a language code, or undefined when the caller left it out. */
function requireTranscribeLanguage(value: unknown): string | undefined {
  if (value === undefined) return undefined
  if (typeof value === 'string' && value.trim().length > 0) return value.trim()
  throw invalidArgumentError({
    method: 'media.transcribe',
    argument: 'language',
    expectation: 'a language code like "it", or no language to auto-detect it',
    value,
  })
}

/** The JSON copy of one transcript (design §4.2: never a store object). */
function toTranscriptInfo(transcript: MediaTranscript): MediaTranscriptInfo {
  return {
    mediaId: transcript.mediaId,
    model: transcript.model,
    ...(transcript.language ? { language: transcript.language } : {}),
    text: transcript.text,
    segments: transcript.segments.map((segment) => ({
      text: segment.text,
      start: segment.start,
      end: segment.end,
      ...(segment.words ? { words: segment.words.map((word) => ({ ...word })) } : {}),
    })),
    ...(transcript.silences
      ? { silences: transcript.silences.map(({ start, end }) => ({ start, end })) }
      : {}),
    createdAt: transcript.createdAt,
    updatedAt: transcript.updatedAt,
  }
}

/**
 * The `studio.media` namespace: `list`, `get`, `import`, `remove`, `url`,
 * `transcribe` and `cancelTranscription` over `useMediaLibraryStore`,
 * `importHandles`, `deleteMediaBatch`, `resolveMediaUrl` and the transcription
 * runner. None of them is an undo step.
 * @example const media = createMediaApi()
 */
export function createMediaApi(): MediaApi {
  return {
    list(filter?: MediaFilter): MediaInfo[] {
      const type = filter?.type
      return useMediaLibraryStore
        .getState()
        .mediaItems.filter((item) => type === undefined || getMediaType(item.mimeType) === type)
        .map(toMediaInfo)
    },

    get(id): MediaInfo | null {
      const media = useMediaLibraryStore.getState().mediaById[id]
      return media ? toMediaInfo(media) : null
    },

    async import(handles, options) {
      const requested = requireHandles(handles)
      const storageMode = requireStorageMode(options?.storageMode)
      if (requested.length === 0) return []
      requireFileHandleSupport()

      if (!useMediaLibraryStore.getState().currentProjectId) {
        throw studioError({
          code: 'UNSUPPORTED',
          method: 'media.import',
          message: 'no project is open, so the media library has nothing to import into',
          hint: 'Open the project first with studio.project.open(id); after studio.project.create, pass the id it returned.',
        })
      }

      let imported: MediaMetadata[]
      try {
        imported = await useMediaLibraryStore
          .getState()
          .importHandles(requested, storageMode === undefined ? undefined : { storageMode })
      } catch (error) {
        throw studioError({
          code: 'INTERNAL',
          method: 'media.import',
          message: `the import failed: ${failureMessage(error)}`,
        })
      }

      if (imported.length === 0) {
        throw studioError({
          code: 'MEDIA_UNAVAILABLE',
          method: 'media.import',
          message: `${importSubject(requested.length)} could not be read, so nothing was imported`,
          hint: 'A handle needs permission on its file; the library imports video, audio, images and Lottie.',
        })
      }

      return imported.map(toMediaInfo)
    },

    async remove(ids) {
      const requested = [...new Set(requireMediaIds(ids))]
      for (const id of requested) requireMedia(id, 'media.remove', 'ids')
      if (requested.length === 0) return

      try {
        await useMediaLibraryStore.getState().deleteMediaBatch(requested)
      } catch (error) {
        throw studioError({
          code: 'INTERNAL',
          method: 'media.remove',
          message: `the removal failed: ${failureMessage(error)}`,
        })
      }
    },

    async url(id) {
      requireMedia(id, 'media.url', 'id')
      let resolved: string
      try {
        resolved = await resolveMediaUrl(id)
      } catch (error) {
        throw studioError({
          code: 'INTERNAL',
          method: 'media.url',
          message: `could not resolve media ${JSON.stringify(id)}: ${failureMessage(error)}`,
        })
      }
      return resolved === '' ? null : resolved
    },

    async transcribe(id, options) {
      requireMedia(id, 'media.transcribe', 'id')
      const ai = window.editorHost?.ai
      if (!ai) {
        throw studioError({
          code: 'UNSUPPORTED',
          method: 'media.transcribe',
          message: 'transcription runs in the desktop engine, which this editor runs without',
        })
      }
      const model = await requireTranscribeModel(ai, options?.model)
      const language = requireTranscribeLanguage(options?.language)

      let result: MediaTranscriptionJobResult
      try {
        result = await runMediaTranscriptionJob(id, {
          ...(model ? { model } : {}),
          ...(language ? { language } : {}),
        })
      } catch (error) {
        throw studioError({
          code: 'INTERNAL',
          method: 'media.transcribe',
          message: `the transcription failed: ${failureMessage(error)}`,
        })
      }
      if (result.status === 'cancelled') {
        throw studioError({
          code: 'CONFLICT',
          method: 'media.transcribe',
          message:
            'the transcription was cancelled, or the person declined the model download or the over-budget run',
          hint: 'Run it again once the person agrees; a person or media.cancelTranscription cancels one.',
        })
      }
      return toTranscriptInfo(result.transcript)
    },

    cancelTranscription(id) {
      requireMedia(id, 'media.cancelTranscription', 'id')
      return cancelMediaTranscriptionJob(id)
    },
  }
}
