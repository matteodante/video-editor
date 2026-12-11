import type {
  AiBridge,
  NativeTranscript,
  TranscribeProgress,
  TranscriptionModel,
} from '@editor/host-bridge'
import {
  deleteTranscript,
  getTranscript,
  getTranscriptMediaIds,
  saveTranscript,
} from '@/infrastructure/storage'
import {
  isTranscriptFingerprintStale,
  type FingerprintedMediaTranscript,
  type TranscriptSourceFingerprint,
} from '@/infrastructure/storage/workspace-fs/transcripts'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import {
  mediaCacheDir,
  mediaSourceByFileName,
} from '@/infrastructure/storage/workspace-fs/paths'
import { i18n } from '@/i18n'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { createLogger } from '@/shared/logging/logger'
import { joinTranscriptWords } from '@/shared/utils/transcript-text'
import {
  classifyTranscriptionError,
  type TranscriptionFailure,
} from '@/shared/utils/native-transcript'
import type { TranscriptionProgressSnapshot } from '@/shared/utils/transcription-progress'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import type {
  MediaMetadata,
  MediaTranscript,
  MediaTranscriptModel,
  MediaTranscriptSegment,
  MediaTranscriptWord,
} from '@/types/storage'
import type {
  AudioItem,
  SubtitleSegmentItem,
  TimelineTranscriptCaptionCue,
  TimelineItem,
  TimelineTrack,
  VideoItem,
} from '@/types/timeline'
import { getMediaTranscriptionModelLabel } from '../transcription/registry'
import {
  askToDownloadModel,
  askToTranscribeOverBudget,
  withdrawTranscriptionPrompt,
} from '../transcription/transcription-prompts'
import { transcriptionFailureMessage } from '../transcription/transcription-messages'
import { importMediaLibraryService } from './media-library-service-loader'
import {
  buildSubtitleSegmentForClip,
  getCaptionStyleTemplateFromPreset,
  buildCaptionTrackAbove,
  type CaptionTextItemTemplate,
  findReplaceableCaptionItemsForClip,
  findCompatibleCaptionTrackForRanges,
  isCaptionTrackCandidate,
  getCaptionTextItemTemplate,
  getCaptionRangeForClip,
} from '../utils/caption-items'
import { useProjectStore } from '@/features/media-library/deps/projects'
import {
  commitTimelineItems,
  removeTimelineItemsExact,
  updateItem,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useTimelineSettingsStore,
  useTranscriptIgnoreStore,
} from '@/features/media-library/deps/timeline-stores'
import { useSettingsStore } from '@/features/media-library/deps/settings-contract'
import {
  normalizeTranscriptionModelPreference,
  normalizeWhisperLanguage,
  pickTranscriptionModel,
} from '@/shared/utils/whisper-settings'
import { TranscriptionCancelledError } from '@/shared/utils/transcription-cancellation'

const logger = createLogger('MediaTranscriptionService')
const MAX_TRANSCRIPT_CAPTION_CHARS = 42
const MAX_TRANSCRIPT_CAPTION_WORDS = 8
const MAX_TRANSCRIPT_CAPTION_SECONDS = 2.2
const PREFERRED_TRANSCRIPT_CAPTION_SECONDS = 1.4
const MIN_TRANSCRIPT_CAPTION_WORDS = 2
const TRANSCRIPT_CAPTION_BREAK_GAP_SECONDS = 0.18
const TRANSCRIPT_CAPTION_TIMING_VERSION = 4
const SENTENCE_END_PATTERN = /[.!?。！？]$/
/** The largest file copied to disk for the engine when the editor holds only its bytes (a file handle, OPFS). */
const MAX_COPIED_SOURCE_BYTES = 1024 ** 3

type CaptionableClip = AudioItem | VideoItem

function isCaptionLayerItem(item: TimelineItem): boolean {
  return item.type === 'subtitle' || (item.type === 'text' && item.textRole === 'caption')
}

interface InsertTranscriptAsCaptionsOptions {
  clipIds?: readonly string[]
  replaceExisting?: boolean
  selectUpdatedClips?: boolean
}

interface InsertTranscriptAsCaptionsResult {
  insertedItemCount: number
  removedItemCount: number
}

interface EnableTranscriptCaptionsResult {
  updatedClipCount: number
  removedItemCount: number
}

function definedCaptionStyleFields(
  template: Partial<CaptionTextItemTemplate> | undefined,
): Partial<CaptionTextItemTemplate> {  if (!template) return {}
  const defined: Partial<CaptionTextItemTemplate> = {}
  for (const key of Object.keys(template) as Array<keyof CaptionTextItemTemplate>) {
    const value = template[key]
    if (value !== undefined) {
      ;(defined as Record<string, unknown>)[key] = value
    }
  }
  return defined
}

type QueueState = 'queued' | 'running'

interface TranscriptionRequestOptions {
  language?: string
  model?: MediaTranscriptModel
  onProgress?: (progress: TranscriptionProgressSnapshot) => void
  onQueueStatusChange?: (state: QueueState) => void
}

interface QueuedTranscriptionListener {
  onProgress?: (progress: TranscriptionProgressSnapshot) => void
  onQueueStatusChange?: (state: QueueState) => void
}

interface QueuedTranscriptionJob {
  mediaId: string
  requestKey: string
  model: MediaTranscriptModel
  language?: string
  listeners: QueuedTranscriptionListener[]
  promise: Promise<MediaTranscript>
  resolve: (value: MediaTranscript) => void
  reject: (reason?: unknown) => void
  state: QueueState
  cancelled: boolean
  /** Stops what the running job waits on: a prompt, a model download or the engine's transcription. */
  abort: (() => void) | null
}

/** The file the engine opens, and how to remove it when it is a copy made for this job. */
interface TranscriptionSource {
  absPath: string
  release(): Promise<void>
}

function cancelledError(): Error {
  return new TranscriptionCancelledError()
}

function isAbsolutePath(path: string): boolean {
  return path.startsWith('/') || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith('\\\\')
}

/**
 * The absolute path the engine transcribes. Linked files (`path`) and workspace copies (`workspace`) open where they
 * are; for a file the editor holds only as bytes (`handle`, `opfs`), the desktop file path when Electron knows it,
 * else a copy written to the media's workspace cache and removed after the job.
 */
async function resolveTranscriptionSource(
  media: MediaMetadata,
  readFile: () => Promise<Blob | null>,
): Promise<TranscriptionSource> {
  const host = window.editorHost
  const release = async () => {}
  if (media.storageType === 'path' || media.storageType === 'workspace') {
    const mapped =
      buildProjectMediaMap([media], getWorkspaceRoot())[media.id] ??
      (media.storageType === 'workspace'
        ? mediaSourceByFileName(media.id, media.fileName).join('/')
        : undefined)
    if (!mapped) throw new Error(i18n.t('transcription.errors.noFilePath', { file: media.fileName }))
    if (isAbsolutePath(mapped)) return { absPath: mapped, release }
    if (!host?.workspace) throw new Error(i18n.t('transcription.errors.noEngine'))
    return { absPath: await host.workspace.resolvePath(mapped), release }
  }

  const blob = await readFile()
  if (!blob) throw new Error(i18n.t('transcription.errors.unreadable', { file: media.fileName }))
  const linkedPath = blob instanceof File ? host?.files?.getPathForFile(blob) : undefined
  if (linkedPath) return { absPath: linkedPath, release }

  const workspace = host?.workspace
  if (!workspace) throw new Error(i18n.t('transcription.errors.noEngine'))
  if (blob.size > MAX_COPIED_SOURCE_BYTES) {
    throw new Error(i18n.t('transcription.errors.tooLargeToCopy', { file: media.fileName }))
  }
  const extension = /\.[A-Za-z0-9]{1,8}$/.exec(media.fileName)?.[0] ?? ''
  const relPath = [...mediaCacheDir(media.id), `transcription-source${extension}`].join('/')
  await workspace.writeBytes(relPath, new Uint8Array(await blob.arrayBuffer()))
  return {
    absPath: await workspace.resolvePath(relPath),
    release: () =>
      workspace.remove(relPath).catch((error: unknown) => {
        logger.warn('Could not remove the copy made for transcription', { mediaId: media.id, error })
      }),
  }
}

/** The engine's stages as the progress the media library shows. */
function toProgressSnapshot(progress: TranscribeProgress): TranscriptionProgressSnapshot {
  switch (progress.stage) {
    case 'decoding':
      return { stage: 'decoding', progress: 0, indeterminate: true }
    case 'loading':
      return { stage: 'preparing', progress: 1, indeterminate: true }
    case 'transcribing':
      return { stage: 'transcribing', progress: progress.progress }
  }
}

function sanitizeTranscriptWord(word: MediaTranscriptWord): MediaTranscriptWord {
  return {
    text: word.text.trim(),
    start: word.start,
    end: word.end,
    ...(typeof word.confidence === 'number' ? { confidence: word.confidence } : {}),
  }
}

function hasWordContent(word: MediaTranscriptWord): boolean {
  return word.text.length > 0 && word.end >= word.start
}

function buildTranscriptSegmentFromWords(
  words: MediaTranscriptWord[],
): MediaTranscriptSegment | null {
  const validWords = words.filter(hasWordContent)
  const first = validWords[0]
  const last = validWords.at(-1)
  if (!first || !last) return null

  return {
    text: joinTranscriptWords(validWords.map((word) => word.text)),
    start: first.start,
    end: last.end,
    words: validWords,
  }
}

function shouldBreakTranscriptCaption(
  currentWords: ReturnType<typeof sanitizeTranscriptWord>[],
  nextWord: ReturnType<typeof sanitizeTranscriptWord>,
): boolean {
  const first = currentWords[0]
  const previous = currentWords.at(-1)
  if (!first || !previous) return false

  const nextText = joinTranscriptWords([...currentWords, nextWord].map((word) => word.text))
  const currentDuration = previous.end - first.start
  const nextDuration = nextWord.end - first.start
  const gap = nextWord.start - previous.end

  if (
    currentWords.length >= MIN_TRANSCRIPT_CAPTION_WORDS &&
    gap >= TRANSCRIPT_CAPTION_BREAK_GAP_SECONDS
  ) {
    return true
  }
  if (
    currentWords.length >= MIN_TRANSCRIPT_CAPTION_WORDS &&
    (currentWords.length >= MAX_TRANSCRIPT_CAPTION_WORDS ||
      nextText.length > MAX_TRANSCRIPT_CAPTION_CHARS ||
      nextDuration > MAX_TRANSCRIPT_CAPTION_SECONDS)
  ) {
    return true
  }
  if (
    currentDuration >= PREFERRED_TRANSCRIPT_CAPTION_SECONDS &&
    SENTENCE_END_PATTERN.test(previous.text)
  ) {
    return true
  }

  return false
}

function transcriptCaptionGroupFitsLimits(
  words: ReturnType<typeof sanitizeTranscriptWord>[],
): boolean {
  const first = words[0]
  const last = words.at(-1)
  if (!first || !last) return false

  const hasPhraseBreakingGap = words.some((word, index) => {
    const previous = words[index - 1]
    return (
      previous !== undefined && word.start - previous.end >= TRANSCRIPT_CAPTION_BREAK_GAP_SECONDS
    )
  })

  return (
    words.length <= MAX_TRANSCRIPT_CAPTION_WORDS &&
    joinTranscriptWords(words.map((word) => word.text)).length <= MAX_TRANSCRIPT_CAPTION_CHARS &&
    last.end - first.start <= MAX_TRANSCRIPT_CAPTION_SECONDS &&
    !hasPhraseBreakingGap
  )
}

function segmentTranscriptForCaptions(
  segments: readonly MediaTranscriptSegment[],
): MediaTranscriptSegment[] {
  const sanitizedBySegment = segments.map((segment) =>
    (segment.words?.map(sanitizeTranscriptWord) ?? []).filter(hasWordContent),
  )
  const words = sanitizedBySegment.flat().toSorted((left, right) => left.start - right.start)

  if (words.length === 0) {
    return segments.map((segment) => ({
      text: segment.text.trim(),
      start: segment.start,
      end: segment.end,
    }))
  }

  const captionWordGroups: (typeof words)[] = []
  let currentWords: typeof words = []

  for (const word of words) {
    if (currentWords.length > 0 && shouldBreakTranscriptCaption(currentWords, word)) {
      captionWordGroups.push(currentWords)
      currentWords = []
    }
    currentWords.push(word)
  }

  if (currentWords.length > 0) captionWordGroups.push(currentWords)

  const trailingGroup = captionWordGroups.at(-1)
  const previousGroup = captionWordGroups.at(-2)
  if (trailingGroup?.length === 1 && previousGroup) {
    if (previousGroup.length >= 3) {
      const shortenedPreviousGroup = previousGroup.slice(0, -1)
      const rebalancedTrailingGroup = [previousGroup.at(-1)!, ...trailingGroup]
      if (
        transcriptCaptionGroupFitsLimits(shortenedPreviousGroup) &&
        transcriptCaptionGroupFitsLimits(rebalancedTrailingGroup)
      ) {
        captionWordGroups.splice(-2, 2, shortenedPreviousGroup, rebalancedTrailingGroup)
      }
    } else if (transcriptCaptionGroupFitsLimits([...previousGroup, ...trailingGroup])) {
      previousGroup.push(...trailingGroup)
      captionWordGroups.pop()
    }
  }

  const captionSegments = captionWordGroups
    .map(buildTranscriptSegmentFromWords)
    .filter((segment): segment is MediaTranscriptSegment => segment !== null)

  segments.forEach((segment, index) => {
    if ((sanitizedBySegment[index]?.length ?? 0) > 0) return
    const text = segment.text.trim()
    if (text.length === 0) return
    captionSegments.push({ text, start: segment.start, end: segment.end })
  })

  return captionSegments.toSorted((left, right) => left.start - right.start)
}

function buildTimelineTranscriptCaptionCues(
  mediaId: string,
  segments: readonly MediaTranscriptSegment[],
): TimelineTranscriptCaptionCue[] {
  return segmentTranscriptForCaptions([...segments]).map((segment, index) => ({
    id: `transcript-${mediaId}-${index}`,
    startSeconds: segment.start,
    endSeconds: segment.end,
    text: segment.text,
  }))
}

function buildSyncedTranscriptCaptionItem(
  item: TimelineItem,
  mediaId: string,
  transcript: MediaTranscript,
  sourceCues: TimelineTranscriptCaptionCue[],
): TimelineItem | null {
  if (
    (item.type !== 'video' && item.type !== 'audio') ||
    item.mediaId !== mediaId ||
    item.transcriptCaptions?.type !== 'transcript' ||
    item.transcriptCaptions.mediaId !== mediaId ||
    (item.transcriptCaptions.sourceTranscriptUpdatedAt === transcript.updatedAt &&
      item.transcriptCaptions.timingVersion === TRANSCRIPT_CAPTION_TIMING_VERSION)
  ) {
    return null
  }

  return {
    ...item,
    transcriptCaptions: {
      ...item.transcriptCaptions,
      cues: sourceCues,
      sourceTranscriptUpdatedAt: transcript.updatedAt,
      timingVersion: TRANSCRIPT_CAPTION_TIMING_VERSION,
      updatedAt: Date.now(),
    },
  }
}

function syncTranscriptCaptionItems(
  items: readonly TimelineItem[],
  mediaId: string,
  transcript: MediaTranscript,
  sourceCues: TimelineTranscriptCaptionCue[],
): { items: TimelineItem[]; updatedClipCount: number } {
  let updatedClipCount = 0
  const nextItems = items.map((item) => {
    const updatedItem = buildSyncedTranscriptCaptionItem(item, mediaId, transcript, sourceCues)
    if (!updatedItem) return item
    updatedClipCount += 1
    return updatedItem
  })

  return {
    items: updatedClipCount > 0 ? nextItems : [...items],
    updatedClipCount,
  }
}

/** A native transcript as the stored record: every word timing, the caption-sized segments and the measured silences. */
function toMediaTranscript(
  mediaId: string,
  model: MediaTranscriptModel,
  requestedLanguage: string | undefined,
  native: NativeTranscript,
): MediaTranscript {
  const segments: MediaTranscriptSegment[] = native.segments.map((segment) => ({
    text: segment.text,
    start: segment.start,
    end: segment.end,
    words: segment.words.map((word) => ({ ...word })),
  }))
  const language = native.language ?? requestedLanguage
  const now = Date.now()
  return {
    id: mediaId,
    mediaId,
    model,
    ...(language ? { language } : {}),
    text: joinTranscriptWords(segments.map((segment) => segment.text)),
    segments: segmentTranscriptForCaptions(segments),
    ...(native.silences ? { silences: native.silences.map(({ start, end }) => ({ start, end })) } : {}),
    createdAt: now,
    updatedAt: now,
  }
}

class MediaTranscriptionService {
  private activeJob: QueuedTranscriptionJob | null = null
  private queue: QueuedTranscriptionJob[] = []
  private readonly transcriptChangeListeners = new Set<(mediaId: string) => void>()
  getTranscript = getTranscript
  getTranscriptMediaIds = getTranscriptMediaIds

  onTranscriptChanged(listener: (mediaId: string) => void): () => void {
    this.transcriptChangeListeners.add(listener)
    return () => {
      this.transcriptChangeListeners.delete(listener)
    }
  }

  private emitTranscriptChanged(mediaId: string): void {
    for (const listener of this.transcriptChangeListeners) {
      listener(mediaId)
    }
  }

  async deleteTranscript(mediaId: string): Promise<void> {
    await deleteTranscript(mediaId)
    useTranscriptIgnoreStore.getState().clearMedia(mediaId)
    this.emitTranscriptChanged(mediaId)
  }

  /**
   * Invalidates a stored transcript when a media item is relinked to a different or modified source file.
   * Returns `true` if a stale transcript was removed (or no matching fingerprint could be confirmed).
   */
  async invalidateStaleTranscript(
    mediaId: string,
    nextFingerprint?: TranscriptSourceFingerprint,
  ): Promise<boolean> {
    let existing: FingerprintedMediaTranscript | undefined
    try {
      existing = (await getTranscript(mediaId)) as FingerprintedMediaTranscript | undefined
    } catch {
      existing = undefined
    }
    if (!existing) {
      useTranscriptIgnoreStore.getState().clearMedia(mediaId)
      this.emitTranscriptChanged(mediaId)
      return false
    }
    const stale =
      nextFingerprint === undefined ||
      isTranscriptFingerprintStale(existing.sourceFingerprint, nextFingerprint)
    if (!stale) return false
    this.cancelTranscription(mediaId)
    await deleteTranscript(mediaId).catch(() => undefined)
    useTranscriptIgnoreStore.getState().clearMedia(mediaId)
    this.emitTranscriptChanged(mediaId)
    return true
  }

  async transcribeMedia(
    mediaId: string,
    options: TranscriptionRequestOptions = {},
  ): Promise<MediaTranscript> {
    const settings = useSettingsStore.getState()
    const model = normalizeTranscriptionModelPreference(options.model ?? settings.defaultWhisperModel)
    const language = normalizeWhisperLanguage(options.language ?? settings.defaultWhisperLanguage)
    const requestKey = `${mediaId}:${model}:${language ?? 'auto'}`
    const listener: QueuedTranscriptionListener = {
      onProgress: options.onProgress,
      onQueueStatusChange: options.onQueueStatusChange,
    }
    const existingJob = this.findJobByKey(requestKey)

    if (existingJob) {
      this.attachListener(existingJob, listener)
      return existingJob.promise
    }

    const job = this.createJob({ mediaId, requestKey, model, language, listener })

    if (this.activeJob) {
      this.queue.push(job)
      this.setJobState(job, 'queued')
    } else {
      this.startJob(job)
    }

    return job.promise
  }

  cancelTranscription(mediaId: string): boolean {
    let cancelled = false

    this.queue = this.queue.filter((job) => {
      if (job.mediaId !== mediaId) {
        return true
      }

      cancelled = true
      this.cancelJob(job)
      return false
    })

    if (this.activeJob?.mediaId === mediaId) {
      cancelled = true
      this.cancelJob(this.activeJob)
    }

    return cancelled
  }

  private findJobByKey(requestKey: string): QueuedTranscriptionJob | null {
    if (this.activeJob?.requestKey === requestKey) {
      return this.activeJob
    }

    return this.queue.find((job) => job.requestKey === requestKey) ?? null
  }

  private createJob({
    mediaId,
    requestKey,
    model,
    language,
    listener,
  }: {
    mediaId: string
    requestKey: string
    model: MediaTranscriptModel
    language?: string
    listener: QueuedTranscriptionListener
  }): QueuedTranscriptionJob {
    let resolve!: (value: MediaTranscript) => void
    let reject!: (reason?: unknown) => void
    const promise = new Promise<MediaTranscript>((resolvePromise, rejectPromise) => {
      resolve = resolvePromise
      reject = rejectPromise
    })

    return {
      mediaId,
      requestKey,
      model,
      language,
      listeners: [listener],
      promise,
      resolve,
      reject,
      state: 'queued',
      cancelled: false,
      abort: null,
    }
  }

  private attachListener(job: QueuedTranscriptionJob, listener: QueuedTranscriptionListener): void {
    job.listeners.push(listener)
    listener.onQueueStatusChange?.(job.state)
  }

  private setJobState(job: QueuedTranscriptionJob, state: QueueState): void {
    job.state = state
    for (const listener of job.listeners) {
      listener.onQueueStatusChange?.(state)
    }
  }

  private emitProgress(job: QueuedTranscriptionJob, progress: TranscriptionProgressSnapshot): void {
    for (const listener of job.listeners) {
      listener.onProgress?.(progress)
    }
  }

  private cancelJob(job: QueuedTranscriptionJob): void {
    job.cancelled = true

    if (job.state === 'queued') {
      job.reject(cancelledError())
      return
    }

    job.abort?.()
  }

  /** The user declined the model every waiting job needs: they end as cancelled instead of asking again. */
  private cancelQueuedJobs(): void {
    const queued = this.queue
    this.queue = []
    for (const job of queued) this.cancelJob(job)
  }

  private startJob(job: QueuedTranscriptionJob): void {
    this.activeJob = job
    this.setJobState(job, 'running')

    void (async () => {
      try {
        const transcript = await this.executeTranscriptionJob(job)
        job.resolve(transcript)
      } catch (error) {
        job.reject(error)
      } finally {
        if (this.activeJob === job) {
          this.activeJob = null
        }
        this.processNextJob()
      }
    })()
  }

  private processNextJob(): void {
    if (this.activeJob) {
      return
    }

    const nextJob = this.queue.shift()
    if (nextJob) {
      this.startJob(nextJob)
    }
  }

  private throwIfCancelled(job: QueuedTranscriptionJob): void {
    if (job.cancelled) {
      throw cancelledError()
    }
  }

  /** Awaits a prompt that the job's cancellation withdraws. */
  private async whilePrompting<T>(job: QueuedTranscriptionJob, ask: () => Promise<T>): Promise<T> {
    this.emitProgress(job, { stage: 'queued', progress: 0 })
    job.abort = withdrawTranscriptionPrompt
    try {
      return await ask()
    } finally {
      job.abort = null
      this.throwIfCancelled(job)
    }
  }

  /** The offered model the job asked for (the first offered one for a legacy or unknown id), installed. */
  private async installedModel(job: QueuedTranscriptionJob, ai: AiBridge): Promise<string> {
    const model = pickTranscriptionModel(await ai.models(), job.model)
    if (!model) throw new Error(i18n.t('transcription.errors.noModels'))
    if (!model.installed) await this.downloadModel(job, ai, model)
    return model.id
  }

  private async downloadModel(
    job: QueuedTranscriptionJob,
    ai: AiBridge,
    model: TranscriptionModel,
  ): Promise<void> {
    const outcome = await this.whilePrompting(job, () => askToDownloadModel(ai, model))
    if (outcome.kind === 'declined') {
      this.cancelQueuedJobs()
      throw cancelledError()
    }
    if (outcome.kind === 'failed') {
      throw new Error(transcriptionFailureMessage(classifyTranscriptionError(outcome.error)), {
        cause: outcome.error,
      })
    }
  }

  /** `ai.transcribe`, asking before an over-budget run and before downloading a model removed meanwhile. */
  private async transcribeNative(
    job: QueuedTranscriptionJob,
    ai: AiBridge,
    fileName: string,
    absPath: string,
    modelId: string,
  ): Promise<NativeTranscript> {
    let allowOverBudget = false
    let redownloaded = false
    for (;;) {
      this.throwIfCancelled(job)
      const jobId = crypto.randomUUID()
      job.abort = () => {
        void ai.cancelTranscription(jobId)
      }
      this.emitProgress(job, { stage: 'decoding', progress: 0, indeterminate: true })
      try {
        return await ai.transcribe(
          { jobId, absPath, modelId, ...(job.language ? { language: job.language } : {}), allowOverBudget },
          (progress) => this.emitProgress(job, toProgressSnapshot(progress)),
        )
      } catch (error) {
        job.abort = null
        // Only this job's own cancel ends it as cancelled; an engine error that merely says so is a failure.
        this.throwIfCancelled(job)
        const classified = classifyTranscriptionError(error)
        const failure: TranscriptionFailure =
          classified.kind === 'cancelled'
            ? { kind: 'other', message: error instanceof Error ? error.message : String(error) }
            : classified
        if (failure.kind === 'over-budget' && !allowOverBudget) {
          const reservation = { neededBytes: failure.neededBytes, budgetBytes: failure.budgetBytes }
          const proceed = await this.whilePrompting(job, () =>
            askToTranscribeOverBudget(fileName, reservation),
          )
          if (!proceed) throw cancelledError()
          allowOverBudget = true
          continue
        }
        if (failure.kind === 'model-missing' && !redownloaded) {
          const model = (await ai.models()).find((candidate) => candidate.id === modelId)
          if (model && !model.installed) {
            await this.downloadModel(job, ai, model)
            redownloaded = true
            continue
          }
        }
        throw new Error(transcriptionFailureMessage(failure), { cause: error })
      } finally {
        job.abort = null
      }
    }
  }

  private async executeTranscriptionJob(job: QueuedTranscriptionJob): Promise<MediaTranscript> {
    const mediaId = job.mediaId
    const ai = window.editorHost?.ai
    if (!ai) throw new Error(i18n.t('transcription.errors.noEngine'))

    const { mediaLibraryService } = await importMediaLibraryService()
    const media = await mediaLibraryService.getMedia(mediaId)
    if (!media) {
      throw new Error(i18n.t('transcription.errors.mediaNotFound'))
    }
    if (!media.mimeType.startsWith('audio/') && !media.mimeType.startsWith('video/')) {
      throw new Error(i18n.t('transcription.errors.notAudioVideo'))
    }
    this.throwIfCancelled(job)

    const modelId = await this.installedModel(job, ai)
    this.throwIfCancelled(job)
    const source = await resolveTranscriptionSource(media, () => mediaLibraryService.getMediaFile(media))
    let native: NativeTranscript
    try {
      native = await this.transcribeNative(job, ai, media.fileName, source.absPath, modelId)
    } finally {
      await source.release()
    }
    this.throwIfCancelled(job)

    const transcript = toMediaTranscript(mediaId, modelId, job.language, native)
    const sourceFingerprint: TranscriptSourceFingerprint = {
      ...(typeof media.fileSize === 'number' && Number.isFinite(media.fileSize)
        ? { fileSize: media.fileSize }
        : {}),
      ...(typeof media.fileLastModified === 'number' && Number.isFinite(media.fileLastModified)
        ? { fileLastModified: media.fileLastModified }
        : {}),
      ...(typeof media.duration === 'number' && Number.isFinite(media.duration) && media.duration > 0
        ? { duration: media.duration }
        : {}),
    }
    const fingerprinted: FingerprintedMediaTranscript =
      Object.keys(sourceFingerprint).length > 0 ? { ...transcript, sourceFingerprint } : transcript
    await saveTranscript(fingerprinted)
    this.syncExistingTranscriptCaptions(mediaId, transcript)
    this.emitTranscriptChanged(mediaId)
    logger.info('Saved transcript', {
      mediaId,
      segments: transcript.segments.length,
      silences: transcript.silences?.length ?? 0,
      model: getMediaTranscriptionModelLabel(transcript.model),
    })
    return transcript
  }

  syncExistingTranscriptCaptions(mediaId: string, transcript: MediaTranscript): number {
    const { items } = useItemsStore.getState()
    const sourceCues = buildTimelineTranscriptCaptionCues(mediaId, transcript.segments)
    let updatedClipCount = 0

    for (const item of items ?? []) {
      const updatedItem = buildSyncedTranscriptCaptionItem(item, mediaId, transcript, sourceCues)
      if (!updatedItem) continue
      updateItem(item.id, {
        transcriptCaptions: updatedItem.transcriptCaptions,
      } as Partial<TimelineItem>)
      updatedClipCount += 1
    }

    const compositionsState = useCompositionsStore.getState()
    for (const composition of compositionsState.compositions) {
      const synced = syncTranscriptCaptionItems(
        composition.items,
        mediaId,
        transcript,
        sourceCues,
      )
      if (synced.updatedClipCount === 0) continue
      compositionsState.updateComposition(composition.id, { items: synced.items })
      updatedClipCount += synced.updatedClipCount
    }

    const navigationState = useCompositionNavigationStore.getState()
    let updatedStashedClipCount = 0
    const syncStash = <T extends { items: TimelineItem[] }>(stash: T): T => {
      const synced = syncTranscriptCaptionItems(stash.items, mediaId, transcript, sourceCues)
      updatedStashedClipCount += synced.updatedClipCount
      return synced.updatedClipCount > 0 ? { ...stash, items: synced.items } : stash
    }
    const nextStashStack = navigationState.stashStack.map(syncStash)
    const nextMainHolder = navigationState.mainHolder
      ? syncStash(navigationState.mainHolder)
      : null
    if (updatedStashedClipCount > 0) {
      useCompositionNavigationStore.setState({
        stashStack: nextStashStack,
        mainHolder: nextMainHolder,
      })
      updatedClipCount += updatedStashedClipCount
    }

    return updatedClipCount
  }

  async insertTranscriptAsCaptions(
    mediaId: string,
    options: InsertTranscriptAsCaptionsOptions = {},
  ): Promise<InsertTranscriptAsCaptionsResult> {
    const transcript = await getTranscript(mediaId)
    if (!transcript) {
      throw new Error('No transcript found for this media item')
    }

    const { items, tracks } = useItemsStore.getState()
    const { fps } = useTimelineSettingsStore.getState()
    const project = useProjectStore.getState().currentProject
    const targetClips = this.resolveCaptionTargetClips(mediaId, options.clipIds)
    if (targetClips.length === 0) {
      throw new Error('Select a clip for this media, or place one on the timeline first')
    }

    const canvasWidth = project?.metadata.width ?? DEFAULT_PROJECT_WIDTH
    const canvasHeight = project?.metadata.height ?? DEFAULT_PROJECT_HEIGHT
    const defaultCaptionTemplate = getCaptionStyleTemplateFromPreset(
      useSettingsStore.getState().defaultCaptionStylePresetId,
      canvasWidth,
      canvasHeight,
    )
    const newTracks: TimelineTrack[] = [...tracks]
    const generatedCaptionIdsToRemove = options.replaceExisting
      ? new Set(
          targetClips.flatMap((clip) =>
            findReplaceableCaptionItemsForClip(items, clip, 'transcript').map(
              (item) => item.id,
            ),
          ),
        )
      : new Set<string>()
    const plannedItems = items.filter((item) => !generatedCaptionIdsToRemove.has(item.id))
    const insertedItems: SubtitleSegmentItem[] = []

    const captionFrontOrder = this.resolveCaptionFrontOrder(newTracks, items)
    const captionTrackCandidates = Number.isFinite(captionFrontOrder)
      ? newTracks.filter((track) => track.order < captionFrontOrder)
      : newTracks

    for (const clip of targetClips) {
      const clipRange = getCaptionRangeForClip(clip, transcript.segments, fps)
      if (!clipRange) {
        continue
      }

      const existingGeneratedCaptions = options.replaceExisting
        ? findReplaceableCaptionItemsForClip(items, clip, 'transcript')
        : []
      const preferredTrackId = this.resolvePreferredCaptionTrackId(
        captionTrackCandidates,
        plannedItems,
        existingGeneratedCaptions,
        clipRange,
      )

      let targetTrack = preferredTrackId
        ? (captionTrackCandidates.find((track) => track.id === preferredTrackId) ?? null)
        : findCompatibleCaptionTrackForRanges(captionTrackCandidates, plannedItems, [
            { startFrame: clipRange.startFrame, endFrame: clipRange.endFrame },
          ])

      if (!targetTrack) {
        const referenceOrder = Number.isFinite(captionFrontOrder)
          ? captionFrontOrder
          : (newTracks.find((track) => track.id === clip.trackId)?.order ?? 0)
        targetTrack = buildCaptionTrackAbove(newTracks, referenceOrder)
        newTracks.push(targetTrack)
        newTracks.sort((a, b) => a.order - b.order)
      }

      const clipCaptionItem = buildSubtitleSegmentForClip({
        trackId: targetTrack.id,
        cues: buildTimelineTranscriptCaptionCues(clip.id, transcript.segments),
        clip,
        timelineFps: fps,
        canvasWidth,
        canvasHeight,
        label: 'Transcript',
        source: {
          type: 'transcript',
          mediaId,
          clipId: clip.id,
        },
        styleTemplate: existingGeneratedCaptions[0]
          ? getCaptionTextItemTemplate(existingGeneratedCaptions[0])
          : defaultCaptionTemplate,
      })

      if (!clipCaptionItem) {
        continue
      }

      insertedItems.push(clipCaptionItem)
      plannedItems.push(clipCaptionItem)
    }

    if (insertedItems.length === 0 && generatedCaptionIdsToRemove.size === 0) {
      throw new Error('Transcript does not overlap the selected clip source range')
    }

    const tracksChanged =
      newTracks.length !== tracks.length ||
      newTracks.some((track, index) => track.id !== tracks[index]?.id)

    const clearedVirtualCaptions = targetClips
      .filter((clip) => clip.transcriptCaptions !== undefined)
      .map((clip) => ({
        id: clip.id,
        updates: { transcriptCaptions: undefined } as Partial<TimelineItem>,
      }))

    commitTimelineItems({
      items: insertedItems,
      removeIds: [...generatedCaptionIdsToRemove],
      ...(tracksChanged ? { tracks: newTracks } : {}),
      patches: clearedVirtualCaptions,
    })

    if (insertedItems.length > 0) {
      useSelectionStore.getState().selectItems(insertedItems.map((item) => item.id))
    }

    return {
      insertedItemCount: insertedItems.length,
      removedItemCount: generatedCaptionIdsToRemove.size,
    }
  }

  async enableTranscriptCaptions(
    mediaId: string,
    options: InsertTranscriptAsCaptionsOptions = {},
  ): Promise<EnableTranscriptCaptionsResult> {
    const transcript = await getTranscript(mediaId)
    if (!transcript) {
      throw new Error('No transcript found for this media item')
    }

    const { items } = useItemsStore.getState()
    const { fps } = useTimelineSettingsStore.getState()
    const project = useProjectStore.getState().currentProject
    const targetClips = this.resolveCaptionTargetClips(mediaId, options.clipIds)
    if (targetClips.length === 0) {
      throw new Error('Select a clip for this media, or place one on the timeline first')
    }

    const canvasWidth = project?.metadata.width ?? DEFAULT_PROJECT_WIDTH
    const canvasHeight = project?.metadata.height ?? DEFAULT_PROJECT_HEIGHT
    const defaultCaptionTemplate = getCaptionStyleTemplateFromPreset(
      useSettingsStore.getState().defaultCaptionStylePresetId,
      canvasWidth,
      canvasHeight,
    )
    const sourceCues = buildTimelineTranscriptCaptionCues(mediaId, transcript.segments)
    const generatedCaptionIdsToRemove = options.replaceExisting
      ? new Set(
          targetClips.flatMap((clip) =>
            findReplaceableCaptionItemsForClip(items, clip, 'transcript').map(
              (item) => item.id,
            ),
          ),
        )
      : new Set<string>()

    let updatedClipCount = 0
    for (const clip of targetClips) {
      const clipRange = getCaptionRangeForClip(clip, transcript.segments, fps)
      if (!clipRange) continue

      const existingGeneratedCaptions = options.replaceExisting
        ? findReplaceableCaptionItemsForClip(items, clip, 'transcript')
        : []
      const previousVirtualStyle = clip.transcriptCaptions?.style
      const existingStyle =
        existingGeneratedCaptions[0] !== undefined
          ? getCaptionTextItemTemplate(existingGeneratedCaptions[0])
          : undefined
      const mergedStyleTemplate = {
        ...definedCaptionStyleFields(defaultCaptionTemplate),
        ...definedCaptionStyleFields(previousVirtualStyle),
        ...definedCaptionStyleFields(existingStyle),
      } as CaptionTextItemTemplate
      const styleTemplate =
        Object.keys(mergedStyleTemplate).length > 0 ? mergedStyleTemplate : undefined

      updateItem(clip.id, {
        transcriptCaptions: {
          type: 'transcript',
          mediaId,
          enabled: true,
          updatedAt: Date.now(),
          sourceTranscriptUpdatedAt: transcript.updatedAt,
          timingVersion: TRANSCRIPT_CAPTION_TIMING_VERSION,
          cues: sourceCues,
          ...(styleTemplate ? { style: styleTemplate } : {}),
        },
      } as Partial<TimelineItem>)
      updatedClipCount += 1
    }

    if (updatedClipCount === 0 && generatedCaptionIdsToRemove.size === 0) {
      throw new Error('Transcript does not overlap the selected clip source range')
    }

    if (generatedCaptionIdsToRemove.size > 0) {
      removeTimelineItemsExact([...generatedCaptionIdsToRemove])
    }

    if (updatedClipCount > 0 && options.selectUpdatedClips !== false) {
      useSelectionStore.getState().selectItems(targetClips.map((clip) => clip.id))
    }

    return {
      updatedClipCount,
      removedItemCount: generatedCaptionIdsToRemove.size,
    }
  }

  private resolveCaptionTargetClips(
    mediaId: string,
    clipIds?: readonly string[],
  ): CaptionableClip[] {
    const { items } = useItemsStore.getState()
    const selection = useSelectionStore.getState()
    const playheadFrame = usePlaybackStore.getState().currentFrame

    const matchingClips = items
      .filter(
        (item): item is CaptionableClip =>
          (item.type === 'video' || item.type === 'audio') && item.mediaId === mediaId,
      )
      .sort((a, b) => a.from - b.from)

    if (matchingClips.length === 0) {
      return []
    }

    if (clipIds && clipIds.length > 0) {
      const requestedClipIds = new Set(clipIds)
      return matchingClips.filter((clip) => requestedClipIds.has(clip.id))
    }

    const selectedClips = selection.selectedItemIds
      .map((id) => matchingClips.find((clip) => clip.id === id))
      .filter((clip): clip is CaptionableClip => clip !== undefined)

    if (selectedClips.length > 0) {
      return selectedClips
    }

    if (matchingClips.length === 1) {
      return matchingClips
    }

    const clipAtPlayhead = matchingClips.find(
      (clip) => playheadFrame >= clip.from && playheadFrame < clip.from + clip.durationInFrames,
    )
    if (clipAtPlayhead) {
      return [clipAtPlayhead]
    }

    return []
  }

  private resolveCaptionFrontOrder(
    tracks: readonly TimelineTrack[],
    items: readonly TimelineItem[],
  ): number {
    let frontOrder = Number.POSITIVE_INFINITY
    for (const track of tracks) {
      if (track.kind !== 'video' || track.visible === false) continue
      const trackItems = items.filter((item) => item.trackId === track.id)
      if (trackItems.length > 0 && trackItems.every(isCaptionLayerItem)) continue
      frontOrder = Math.min(frontOrder, track.order)
    }
    return frontOrder
  }

  private resolvePreferredCaptionTrackId(
    tracks: readonly TimelineTrack[],
    items: readonly TimelineItem[],
    existingCaptions: ReadonlyArray<{ trackId: string }>,
    range: { startFrame: number; endFrame: number },
  ): string | null {
    const trackIds = [...new Set(existingCaptions.map((item) => item.trackId))]
    if (trackIds.length !== 1) {
      return null
    }

    const preferredTrack = tracks.find((track) => track.id === trackIds[0])
    if (!preferredTrack || !isCaptionTrackCandidate(preferredTrack, items)) {
      return null
    }

    const hasOverlap = items.some((item) => {
      if (item.trackId !== preferredTrack.id) {
        return false
      }

      const itemEnd = item.from + item.durationInFrames
      return item.from < range.endFrame && itemEnd > range.startFrame
    })

    return hasOverlap ? null : preferredTrack.id
  }
}

export const mediaTranscriptionService = new MediaTranscriptionService()
