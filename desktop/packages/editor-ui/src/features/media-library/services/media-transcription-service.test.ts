import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  ModelDownloadProgress,
  NativeTranscript,
  TranscribeProgress,
  TranscribeRequest,
  TranscriptionModel,
} from '@editor/host-bridge'
import type { MediaMetadata, MediaTranscript } from '@/types/storage'
import {
  transcriptFromLegacy,
  transcriptToLegacy,
} from '@/infrastructure/storage/workspace-fs/ai-outputs/types'

const { stored, library, settings } = vi.hoisted(() => ({
  stored: new Map<string, MediaTranscript>(),
  library: {
    media: null as MediaMetadata | null,
    file: null as Blob | null,
  },
  settings: { defaultWhisperModel: 'whisper-base', defaultWhisperLanguage: '' },
}))

vi.mock('@/i18n', () => ({
  i18n: {
    language: 'en',
    t: (key: string, values?: Record<string, unknown>) =>
      values ? `${key} ${JSON.stringify(values)}` : key,
  },
}))

vi.mock('@/infrastructure/storage', () => ({
  getTranscript: async (mediaId: string) => stored.get(mediaId) ?? null,
  getTranscriptMediaIds: async () => [...stored.keys()],
  deleteTranscript: async (mediaId: string) => {
    stored.delete(mediaId)
  },
  saveTranscript: async (transcript: MediaTranscript) => {
    const written = JSON.parse(JSON.stringify(transcriptFromLegacy(transcript)))
    stored.set(transcript.mediaId, transcriptToLegacy(written))
  },
}))

vi.mock('@/infrastructure/storage/workspace-fs/root', () => ({
  getWorkspaceRoot: () => '/workspace',
}))

vi.mock('./media-library-service-loader', () => ({
  importMediaLibraryService: async () => ({
    mediaLibraryService: {
      getMedia: async (id: string) => (library.media?.id === id ? library.media : null),
      getMediaFile: async () => library.file,
    },
  }),
}))

vi.mock('@/features/media-library/deps/settings-contract', () => ({
  useSettingsStore: { getState: () => settings },
}))

vi.mock('@/features/media-library/deps/projects', () => ({
  useProjectStore: { getState: () => ({ currentProject: null }) },
}))

vi.mock('@/features/media-library/deps/timeline-stores', () => ({
  commitTimelineItems: vi.fn(),
  removeTimelineItemsExact: vi.fn(),
  syncInactiveTranscriptCaptions: vi.fn(() => 0),
  updateItem: vi.fn(),
  useItemsStore: { getState: () => ({ items: [], tracks: [] }) },
  useCompositionsStore: { getState: () => ({ compositions: [], updateComposition: vi.fn() }) },
  useCompositionNavigationStore: {
    getState: () => ({ stashStack: [], mainHolder: null }),
    setState: vi.fn(),
  },
  useTimelineSettingsStore: { getState: () => ({ fps: 30 }) },
  useTranscriptIgnoreStore: { getState: () => ({ clearMedia: vi.fn() }) },
}))

const { runMediaTranscriptionJob, cancelMediaTranscriptionJob } = await import(
  './media-transcription-runner'
)
const { useMediaLibraryStore } = await import('../stores/media-library-store')
const prompts = await import('../transcription/transcription-prompts')

const WHISPER_BASE: TranscriptionModel = {
  id: 'whisper-base',
  label: 'Whisper Base',
  licence: 'MIT',
  installed: true,
  downloadBytes: 150_000_000,
  installedBytes: 150_000_000,
}

const NATIVE: NativeTranscript = {
  language: 'en',
  segments: [
    {
      text: ' Hello world.',
      start: 0,
      end: 1.2,
      words: [
        { text: ' Hello', start: 0, end: 0.5, confidence: 0.9 },
        { text: ' world.', start: 0.5, end: 1.2, confidence: 0.8 },
      ],
    },
    {
      text: ' Um, yes',
      start: 2,
      end: 3,
      words: [
        { text: ' Um,', start: 2, end: 2, confidence: 0.4 },
        { text: ' yes', start: 2.1, end: 3 },
      ],
    },
  ],
  silences: [{ start: 1.2, end: 2 }],
}

type TranscribeCall = {
  request: TranscribeRequest
  onProgress: (progress: TranscribeProgress) => void
  resolve: (transcript: NativeTranscript) => void
  reject: (error: Error) => void
}

function createFakeAi() {
  const transcribeCalls: TranscribeCall[] = []
  let models: TranscriptionModel[] = [WHISPER_BASE]
  let pendingDownload: {
    onProgress?: (progress: ModelDownloadProgress) => void
    resolve: () => void
    reject: (error: Error) => void
  } | null = null
  const ai = {
    models: vi.fn(async () => models),
    downloadModel: vi.fn(
      (_modelId: string, onProgress?: (progress: ModelDownloadProgress) => void) =>
        new Promise<void>((resolve, reject) => {
          pendingDownload = { onProgress, resolve, reject }
        }),
    ),
    cancelModelDownload: vi.fn(async () => {
      pendingDownload?.reject(new Error('model download cancelled'))
    }),
    removeModel: vi.fn(async () => true),
    transcribe: vi.fn(
      (request: TranscribeRequest, onProgress: (progress: TranscribeProgress) => void) =>
        new Promise<NativeTranscript>((resolve, reject) => {
          transcribeCalls.push({ request, onProgress, resolve, reject })
        }),
    ),
    cancelTranscription: vi.fn(async (jobId: string) => {
      transcribeCalls.find((call) => call.request.jobId === jobId)?.reject(
        new Error('transcription cancelled'),
      )
    }),
  }
  return {
    ai,
    transcribeCalls,
    setModels(next: TranscriptionModel[]) {
      models = next
    },
    get download() {
      return pendingDownload
    },
  }
}

let fake: ReturnType<typeof createFakeAi>
let unregisterHost: (() => void) | null = null

function setMedia(overrides: Partial<MediaMetadata> = {}): void {
  library.media = {
    id: 'm1',
    fileName: 'clip.mp4',
    mimeType: 'video/mp4',
    storageType: 'path',
    filePath: '/media/clip.mp4',
    ...overrides,
  } as MediaMetadata
}

async function nextTranscribeCall(index: number): Promise<TranscribeCall> {
  await vi.waitFor(() => expect(fake.transcribeCalls.length).toBeGreaterThan(index))
  return fake.transcribeCalls[index]!
}

function storedWords(transcript: MediaTranscript) {
  return transcript.segments.flatMap((segment) => segment.words ?? [])
}

beforeEach(() => {
  fake = createFakeAi()
  vi.stubGlobal('window', {
    editorHost: {
      ai: fake.ai,
      workspace: {
        resolvePath: vi.fn(async (relPath: string) => `/workspace/${relPath}`),
        writeBytes: vi.fn(async () => undefined),
        remove: vi.fn(async () => undefined),
      },
      files: { getPathForFile: vi.fn(() => '') },
    },
  })
  stored.clear()
  useMediaLibraryStore.getState().setTranscriptStatus('m1', 'idle')
  useMediaLibraryStore.getState().clearTranscriptProgress('m1')
  setMedia()
  library.file = null
  unregisterHost = prompts.registerTranscriptionPromptHost().unregister
})

afterEach(() => {
  unregisterHost?.()
  unregisterHost = null
  prompts.withdrawTranscriptionPrompt()
  vi.unstubAllGlobals()
})

describe('runMediaTranscriptionJob through the native engine', () => {
  it('stores every word timing and the silences, through the stored-transcript converters', async () => {
    const job = runMediaTranscriptionJob('m1')
    const call = await nextTranscribeCall(0)
    expect(call.request).toMatchObject({
      absPath: '/media/clip.mp4',
      modelId: 'whisper-base',
      allowOverBudget: false,
    })
    expect(call.request.language).toBeUndefined()
    call.resolve(NATIVE)

    const result = await job
    expect(result.status).toBe('completed')
    const saved = stored.get('m1')!
    expect(saved.model).toBe('whisper-base')
    expect(saved.language).toBe('en')
    expect(saved.quantization).toBeUndefined()
    expect(saved.silences).toEqual([{ start: 1.2, end: 2 }])
    expect(storedWords(saved)).toEqual(
      NATIVE.segments.flatMap((segment) =>
        segment.words.map((word) => ({ ...word, text: word.text.trim() })),
      ),
    )
    expect(storedWords(saved).some((word) => word.start === word.end)).toBe(true)
    expect(useMediaLibraryStore.getState().transcriptStatus.get('m1')).toBe('ready')
  })

  it('asks before an over-budget run and retries with allowOverBudget under a new job id', async () => {
    const job = runMediaTranscriptionJob('m1')
    const first = await nextTranscribeCall(0)
    first.reject(new Error('over budget: {"neededBytes":3221225472,"budgetBytes":2147483648}'))

    await vi.waitFor(() =>
      expect(prompts.useTranscriptionPromptStore.getState().prompt?.kind).toBe('over-budget'),
    )
    expect(prompts.useTranscriptionPromptStore.getState().prompt).toMatchObject({
      fileName: 'clip.mp4',
      neededBytes: 3221225472,
      budgetBytes: 2147483648,
    })
    expect(useMediaLibraryStore.getState().transcriptProgress.get('m1')?.stage).toBe('queued')
    prompts.answerOverBudget(true)

    const second = await nextTranscribeCall(1)
    expect(second.request.allowOverBudget).toBe(true)
    expect(second.request.jobId).not.toBe(first.request.jobId)
    second.resolve(NATIVE)
    expect((await job).status).toBe('completed')
  })

  it('ends as cancelled when the over-budget run is declined', async () => {
    const job = runMediaTranscriptionJob('m1')
    ;(await nextTranscribeCall(0)).reject(
      new Error('over budget: {"neededBytes":3,"budgetBytes":2}'),
    )
    await vi.waitFor(() => expect(prompts.useTranscriptionPromptStore.getState().prompt).not.toBeNull())
    prompts.answerOverBudget(false)
    expect(await job).toEqual({ status: 'cancelled' })
    expect(fake.transcribeCalls).toHaveLength(1)
  })

  it('cancels a running transcription through ai.cancelTranscription', async () => {
    const job = runMediaTranscriptionJob('m1')
    const call = await nextTranscribeCall(0)

    expect(cancelMediaTranscriptionJob('m1')).toBe(true)
    expect(await job).toEqual({ status: 'cancelled' })
    expect(fake.ai.cancelTranscription).toHaveBeenCalledWith(call.request.jobId)
    expect(useMediaLibraryStore.getState().transcriptStatus.get('m1')).toBe('idle')
    expect(stored.has('m1')).toBe(false)
  })

  it('surfaces an engine failure whose text says cancelled when nobody cancelled the job', async () => {
    const job = runMediaTranscriptionJob('m1')
    ;(await nextTranscribeCall(0)).reject(new Error('could not decode cancelled take.mp4'))

    await expect(job).rejects.toThrow('transcription.errors.failed')
    expect(useMediaLibraryStore.getState().transcriptStatus.get('m1')).toBe('error')
  })

  it('asks to download a missing model and downloads only after the Download click', async () => {
    fake.setModels([{ ...WHISPER_BASE, installed: false, installedBytes: 0 }])
    const job = runMediaTranscriptionJob('m1')

    await vi.waitFor(() =>
      expect(prompts.useTranscriptionPromptStore.getState().prompt).toMatchObject({
        kind: 'download',
        phase: 'confirm',
      }),
    )
    expect(fake.ai.downloadModel).not.toHaveBeenCalled()

    void prompts.startModelDownload()
    expect(fake.ai.downloadModel).toHaveBeenCalledWith('whisper-base', expect.any(Function))
    fake.download!.onProgress?.({ modelId: 'whisper-base', receivedBytes: 50, totalBytes: 150 })
    expect(prompts.useTranscriptionPromptStore.getState().prompt).toMatchObject({
      phase: 'downloading',
      receivedBytes: 50,
      totalBytes: 150,
    })
    fake.download!.resolve()

    ;(await nextTranscribeCall(0)).resolve(NATIVE)
    expect((await job).status).toBe('completed')
    expect(prompts.useTranscriptionPromptStore.getState().prompt).toBeNull()
  })

  it('asks for the download again when the engine reports the model missing', async () => {
    const job = runMediaTranscriptionJob('m1')
    const first = await nextTranscribeCall(0)
    fake.setModels([{ ...WHISPER_BASE, installed: false, installedBytes: 0 }])
    first.reject(new Error('model missing: whisper-base'))

    await vi.waitFor(() =>
      expect(prompts.useTranscriptionPromptStore.getState().prompt?.kind).toBe('download'),
    )
    expect(fake.ai.downloadModel).not.toHaveBeenCalled()
    void prompts.startModelDownload()
    fake.download!.resolve()

    ;(await nextTranscribeCall(1)).resolve(NATIVE)
    expect((await job).status).toBe('completed')
  })

  it('ends as cancelled without touching the network when the download is declined', async () => {
    fake.setModels([{ ...WHISPER_BASE, installed: false, installedBytes: 0 }])
    const job = runMediaTranscriptionJob('m1')
    await vi.waitFor(() => expect(prompts.useTranscriptionPromptStore.getState().prompt).not.toBeNull())

    prompts.closeModelDownloadPrompt()
    expect(await job).toEqual({ status: 'cancelled' })
    expect(fake.ai.downloadModel).not.toHaveBeenCalled()
    expect(fake.ai.transcribe).not.toHaveBeenCalled()
  })

  it('shows a checksum mismatch in the prompt and fails the job with it once closed', async () => {
    fake.setModels([{ ...WHISPER_BASE, installed: false, installedBytes: 0 }])
    const job = runMediaTranscriptionJob('m1')
    await vi.waitFor(() => expect(prompts.useTranscriptionPromptStore.getState().prompt).not.toBeNull())

    const download = prompts.startModelDownload()
    fake.download!.reject(new Error('checksum mismatch for model.onnx'))
    await download
    expect(prompts.useTranscriptionPromptStore.getState().prompt).toMatchObject({
      phase: 'failed',
      failure: { kind: 'checksum-mismatch' },
    })

    prompts.closeModelDownloadPrompt()
    await expect(job).rejects.toThrow('transcription.errors.checksumMismatch')
    expect(useMediaLibraryStore.getState().transcriptStatus.get('m1')).toBe('error')
  })

  it('fails with a clear error when no prompt host is mounted', async () => {
    unregisterHost?.()
    unregisterHost = null
    fake.setModels([{ ...WHISPER_BASE, installed: false, installedBytes: 0 }])

    await expect(runMediaTranscriptionJob('m1')).rejects.toThrow('transcription.errors.noPromptHost')
    expect(fake.ai.downloadModel).not.toHaveBeenCalled()
  })

  it('cancels a job while its download prompt is open', async () => {
    fake.setModels([{ ...WHISPER_BASE, installed: false, installedBytes: 0 }])
    const job = runMediaTranscriptionJob('m1')
    await vi.waitFor(() => expect(prompts.useTranscriptionPromptStore.getState().prompt).not.toBeNull())

    cancelMediaTranscriptionJob('m1')
    expect(await job).toEqual({ status: 'cancelled' })
    expect(prompts.useTranscriptionPromptStore.getState().prompt).toBeNull()
  })

  it('shows decoding, loading and transcribing progress, ending on the transcribing fraction', async () => {
    const stages: string[] = []
    const unsubscribe = useMediaLibraryStore.subscribe((state) => {
      const stage = state.transcriptProgress.get('m1')?.stage
      if (stage && stages.at(-1) !== stage) stages.push(stage)
    })
    const job = runMediaTranscriptionJob('m1')
    const call = await nextTranscribeCall(0)
    call.onProgress({ stage: 'decoding', progress: 0 })
    call.onProgress({ stage: 'loading', progress: 0 })
    call.onProgress({ stage: 'transcribing', progress: 0.25 })
    call.onProgress({ stage: 'transcribing', progress: 0.75 })

    expect(useMediaLibraryStore.getState().transcriptProgress.get('m1')).toMatchObject({
      stage: 'transcribing',
      progress: 0.75,
    })
    expect(stages).toEqual(['queued', 'decoding', 'preparing', 'transcribing'])
    call.resolve(NATIVE)
    await job
    unsubscribe()
    expect(useMediaLibraryStore.getState().transcriptProgress.has('m1')).toBe(false)
  })

  it('copies a file held only as bytes into the media cache and removes the copy after', async () => {
    setMedia({ storageType: 'handle', filePath: undefined })
    library.file = new Blob([new Uint8Array([1, 2, 3])])
    const workspace = (
      window as unknown as {
        editorHost: { workspace: Record<string, ReturnType<typeof vi.fn>> }
      }
    ).editorHost.workspace

    const job = runMediaTranscriptionJob('m1')
    const call = await nextTranscribeCall(0)
    expect(call.request.absPath).toBe('/workspace/media/m1/cache/transcription-source.mp4')
    expect(workspace.writeBytes).toHaveBeenCalledWith(
      'media/m1/cache/transcription-source.mp4',
      new Uint8Array([1, 2, 3]),
    )
    call.resolve(NATIVE)
    await job
    expect(workspace.remove).toHaveBeenCalledWith('media/m1/cache/transcription-source.mp4')
  })

  it('runs the offered model for a legacy model preference', async () => {
    const job = runMediaTranscriptionJob('m1', { model: 'whisper-large' })
    const call = await nextTranscribeCall(0)
    expect(call.request.modelId).toBe('whisper-base')
    call.resolve(NATIVE)
    expect((await job).status).toBe('completed')
  })

  it('fingerprints transcripts and invalidates stale transcripts on relink, emitting onTranscriptChanged (DATA-11)', async () => {
    const { isTranscriptFingerprintStale } = await import(
      '@/infrastructure/storage/workspace-fs/transcripts'
    )
    expect(
      isTranscriptFingerprintStale(
        { fileSize: 100, fileLastModified: 1000, duration: 5.0 },
        { fileSize: 100, fileLastModified: 1000, duration: 5.0 },
      ),
    ).toBe(false)
    expect(
      isTranscriptFingerprintStale(
        { fileSize: 100, fileLastModified: 1000, duration: 5.0 },
        { fileSize: 200, fileLastModified: 1000, duration: 5.0 },
      ),
    ).toBe(true)
    expect(isTranscriptFingerprintStale(undefined, { fileSize: 100 })).toBe(true)

    const job = runMediaTranscriptionJob('m1')
    ;(await nextTranscribeCall(0)).resolve(NATIVE)
    await job

    const { mediaTranscriptionService } = await import('./media-transcription-service')
    const changedIds: string[] = []
    const unsub = mediaTranscriptionService.onTranscriptChanged((id: string) => changedIds.push(id))
    const invalidated = await mediaTranscriptionService.invalidateStaleTranscript('m1', {
      fileSize: 999_999,
      fileLastModified: 999_999,
      duration: 99,
    })
    unsub()

    expect(invalidated).toBe(true)
    expect(changedIds).toContain('m1')
  })

  it('breaks caption segments at sentence punctuation even on short utterances', async () => {
    const job = runMediaTranscriptionJob('m1')
    const call = await nextTranscribeCall(0)
    call.resolve({
      language: 'en',
      segments: [
        {
          text: 'Recording. All recordings.',
          start: 0,
          end: 1.5,
          words: [
            { text: 'Recording.', start: 0.0, end: 0.4, confidence: 0.9 },
            { text: 'All', start: 0.45, end: 0.7, confidence: 0.9 },
            { text: 'recordings.', start: 0.7, end: 1.2, confidence: 0.9 },
          ],
        },
      ],
    })
    await job
    const saved = stored.get('m1')!
    expect(saved.segments.map((s) => s.text)).toEqual(['Recording.', 'All recordings.'])
  })

  it('does not rebalance a single trailing word across a sentence boundary', async () => {
    const job = runMediaTranscriptionJob('m1')
    const call = await nextTranscribeCall(0)
    call.resolve({
      language: 'en',
      segments: [
        {
          text: 'This is done. Thanks.',
          start: 0,
          end: 1.4,
          words: [
            { text: 'This', start: 0.0, end: 0.3, confidence: 0.9 },
            { text: 'is', start: 0.3, end: 0.5, confidence: 0.9 },
            { text: 'done.', start: 0.5, end: 0.9, confidence: 0.9 },
            { text: 'Thanks.', start: 0.95, end: 1.4, confidence: 0.9 },
          ],
        },
      ],
    })
    await job
    const saved = stored.get('m1')!
    expect(saved.segments.map((s) => s.text)).toEqual(['This is done.', 'Thanks.'])
  })
})
