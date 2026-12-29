import {
  EngineRefusalError,
  type ColorConfigDescription,
  type EditorCommand,
  type JournalStatus,
  type SessionDelta,
  type SessionSnapshot,
  type SongBeats,
} from '@editor/host-bridge'
import { EngineHostCore } from './engine-host-core'
import type { SubtitleCueInfo, VisionModelInfo } from './engine-host-env'

export class EngineHostMediaRpc extends EngineHostCore {
  async probeMedia(absPath: string): Promise<Record<string, unknown>> {
    const res = await this.request({ type: 'probeMedia', path: absPath }, 60000)
    return res.result as Record<string, unknown>
  }

  async extractThumbnail(
    absPath: string,
    atSeconds: number,
    width: number,
    height: number,
    outPath: string,
  ): Promise<string> {
    const res = await this.request(
      { type: 'extractThumbnail', path: absPath, atSeconds, width, height, outPath },
      60000,
    )
    return String(res.outPath)
  }

  async extractFilmstrip(
    absPath: string,
    timestamps: readonly number[],
    tileWidth: number,
    tileHeight: number,
    outDir: string,
  ): Promise<Array<{ timestamp: number; width: number; height: number; path: string }>> {
    const res = await this.request(
      { type: 'extractFilmstrip', path: absPath, timestamps, tileWidth, tileHeight, outDir },
      120000,
    )
    return res.tiles as Array<{ timestamp: number; width: number; height: number; path: string }>
  }

  async generateProxy(
    mediaId: string,
    source: string,
    outPath: string,
  ): Promise<{ path: string; width: number; height: number; frames: number; bytes: number; codec: string }> {
    const res = await this.request({ type: 'generateProxy', mediaId, source, outPath }, 600000)
    return res.summary as {
      path: string
      width: number
      height: number
      frames: number
      bytes: number
      codec: string
    }
  }

  async cancelProxy(mediaId: string): Promise<void> {
    if (this.child === null || this.shuttingDown) return
    await this.request({ type: 'cancelProxy', mediaId }, 10000)
  }

  async extractWaveform(
    absPath: string,
    samplesPerSecond?: number,
  ): Promise<{ peaks: Float32Array; duration: number; samplesPerSecond: number }> {
    const res = await this.request({ type: 'extractWaveform', path: absPath, samplesPerSecond }, 120000)
    const w = res.waveform as { peaks: Float32Array | number[]; duration: number; samplesPerSecond: number }
    return {
      peaks: w.peaks instanceof Float32Array ? w.peaks : new Float32Array(w.peaks),
      duration: w.duration,
      samplesPerSecond: w.samplesPerSecond,
    }
  }

  /**
   * Local transcription in the engine process; resolves to the transcript JSON (source seconds). Rejects with
   * "cancelled" after `transcribeCancel(jobId)` and with "over budget: {neededBytes, budgetBytes}" when the memory
   * budget cannot grant the reservation and `allowOverBudget` is not set.
   */
  async transcribeMedia(req: {
    readonly jobId: string
    readonly path: string
    readonly modelsRoot: string
    readonly runtimePath: string
    readonly modelId: string
    readonly language?: string
    readonly allowOverBudget?: boolean
  }): Promise<string> {
    const res = await this.request({ type: 'transcribeMedia', ...req }, 6 * 60 * 60 * 1000)
    return String(res.transcript ?? '')
  }

  async transcribeProgress(jobId: string): Promise<{ stage: string; progress: number } | null> {
    const res = await this.request({ type: 'transcribeProgress', jobId }, 10000)
    return (res.progress ?? null) as { stage: string; progress: number } | null
  }

  async transcribeCancel(jobId: string): Promise<boolean> {
    const res = await this.request({ type: 'transcribeCancel', jobId }, 10000)
    return res.cancelled === true
  }

  async transcribeReservation(
    modelId: string,
    seconds: number,
  ): Promise<{ neededBytes: number; budgetBytes: number }> {
    const res = await this.request({ type: 'transcribeReservation', modelId, seconds }, 10000)
    return res.reservation as { neededBytes: number; budgetBytes: number }
  }

  async subtitlesParse(text: string, format: string): Promise<SubtitleCueInfo[]> {
    const res = await this.request({ type: 'subtitlesParse', text, format }, 30000)
    return (res.cues ?? []) as SubtitleCueInfo[]
  }

  async subtitlesWrite(cues: readonly SubtitleCueInfo[], format: string): Promise<string> {
    const res = await this.request({ type: 'subtitlesWrite', cues, format }, 30000)
    return String(res.text ?? '')
  }

  /** The transcript's pauses of at least `minGap` seconds (source seconds; `Transcript::pauses` in editor-core). */
  async transcriptPauses(
    transcriptJson: string,
    minGap: number,
    window?: { readonly start: number; readonly end: number },
  ): Promise<{ start: number; end: number }[]> {
    const res = await this.request({ type: 'transcriptPauses', transcriptJson, minGap, window }, 30000)
    return (res.pauses ?? []) as { start: number; end: number }[]
  }

  /** Every transcript's words as the open session's main timeline plays them (timeline seconds, cut parts left out). */
  async captionsForProject(
    transcripts: readonly { readonly mediaId: string; readonly transcriptJson: string }[],
  ): Promise<SubtitleCueInfo[]> {
    const res = await this.request({ type: 'captionsForProject', transcripts }, 30000)
    return (res.cues ?? []) as SubtitleCueInfo[]
  }

  async visionModels(modelsRoot: string): Promise<VisionModelInfo[]> {
    const res = await this.request({ type: 'visionModels', modelsRoot }, 10000)
    return (res.models ?? []) as VisionModelInfo[]
  }

  async visionInstallPart(modelsRoot: string, modelId: string, fileName: string): Promise<void> {
    await this.request({ type: 'visionInstallPart', modelsRoot, modelId, fileName }, 120000)
  }

  async visionRemoveModel(modelsRoot: string, modelId: string): Promise<boolean> {
    const res = await this.request({ type: 'visionRemoveModel', modelsRoot, modelId }, 30000)
    return res.removed === true
  }

  /** The beats and bars of a media file; `null` when it has no beat. */
  async songBeats(absPath: string, modelsRoot: string, runtimePath: string): Promise<SongBeats | null> {
    const res = await this.request({ type: 'songBeats', path: absPath, modelsRoot, runtimePath }, 600000)
    return JSON.parse(String(res.beats)) as SongBeats | null
  }

  /** The hard cuts of a video file, in seconds. A long take is read whole, so this can last minutes. */
  async sceneCuts(absPath: string): Promise<readonly number[]> {
    const res = await this.request({ type: 'sceneCuts', path: absPath }, 3600000)
    return res.cuts as number[]
  }

  async exportCapabilities(): Promise<{ codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }> {
    const res = await this.request({ type: 'exportCapabilities' }, 10000)
    return res.capabilities as { codecs: string[]; audioCodecs: string[]; hardwareProres: boolean }
  }

  async builtinColorConfigs(): Promise<string[]> {
    const res = await this.request({ type: 'builtinColorConfigs' }, 10000)
    return (res.configs as string[]) ?? []
  }

  async describeColorConfig(config: string): Promise<ColorConfigDescription> {
    const res = await this.request({ type: 'describeColorConfig', config }, 30000)
    return res.description as ColorConfigDescription
  }

  async startExport(req: Record<string, unknown>): Promise<string> {
    const res = await this.request({ type: 'startExport', req }, 30000)
    return String(res.jobId ?? '')
  }

  async exportProgress(jobId: string): Promise<Record<string, unknown>> {
    const res = await this.request({ type: 'exportProgress', jobId }, 10000)
    return (res.progress as Record<string, unknown>) ?? {}
  }

  async cancelExport(jobId: string): Promise<boolean> {
    const res = await this.request({ type: 'cancelExport', jobId }, 10000)
    return Boolean(res.cancelled)
  }

  async stabilizationMethods(): Promise<unknown[]> {
    const res = await this.request({ type: 'stabilizationMethods' }, 15000)
    return Array.isArray(res.methods) ? res.methods : []
  }

  async probeStabilization(absPath: string): Promise<Record<string, unknown>> {
    const res = await this.request({ type: 'probeStabilization', path: absPath }, 60000)
    return (res.result as Record<string, unknown>) ?? {}
  }

  async renderProjectFrame(
    projectJson: string,
    frame: number,
    mediaFiles?: Record<string, string>,
    options?: { readonly width?: number; readonly height?: number },
  ): Promise<string> {
    const res = await this.request(
      {
        type: 'renderProjectFrame',
        projectJson,
        frame,
        mediaFiles,
        ...(typeof options?.width === 'number' ? { outputWidth: options.width } : {}),
        ...(typeof options?.height === 'number' ? { outputHeight: options.height } : {}),
      },
      60000,
    )
    return String(res.dataUri ?? '')
  }

  async closeSession(): Promise<void> {
    this.sessionEpoch += 1
    this.lastSnapshot = null
    this.patchesSinceSnapshot = []
    this.activeSession = null
    if (this.shuttingDown || !this.child || !this.workerReady) return
    await this.sendWorkerRequest(this.child, { type: 'sessionClose' }, 10000)
  }

  async applyCommand(
    command: EditorCommand | string,
    baseRevision?: number,
    media?: Record<string, string>,
  ): Promise<SessionDelta> {
    const commandJson = typeof command === 'string' ? command : JSON.stringify(command)
    if (this.activeSession && media && Object.keys(media).length > 0) {
      this.activeSession.media = { ...this.activeSession.media, ...media }
    }
    const res = await this.request(
      { type: 'applyCommand', commandJson, baseRevision, media, sessionEpoch: this.sessionEpoch },
      15000,
    )
    return res.delta as SessionDelta
  }

  async undo(compositionId?: string): Promise<SessionDelta> {
    const res = await this.request({ type: 'undo', compositionId, sessionEpoch: this.sessionEpoch }, 15000)
    return res.delta as SessionDelta
  }

  async redo(compositionId?: string): Promise<SessionDelta> {
    const res = await this.request({ type: 'redo', compositionId, sessionEpoch: this.sessionEpoch }, 15000)
    return res.delta as SessionDelta
  }

  async revision(): Promise<number> {
    if (this.shuttingDown || !this.child || !this.workerReady) {
      return 0
    }
    const res = await this.sendWorkerRequest(this.child, { type: 'revision' }, 5000)
    return Number(res.revision ?? 0)
  }

  async projectJson(): Promise<string> {
    const res = await this.request({ type: 'projectJson' }, 15000)
    return String(res.projectJson ?? '')
  }

  async sessionSnapshot(compositionId?: string): Promise<SessionSnapshot> {
    const res = await this.request({ type: 'sessionSnapshot', compositionId }, 15000)
    const compositionDepths =
      res.compositionDepths && typeof res.compositionDepths === 'object'
        ? (res.compositionDepths as Record<string, { undoDepth: number; redoDepth: number }>)
        : undefined
    return {
      revision: Number(res.revision ?? 0),
      projectJson: String(res.projectJson ?? ''),
      undoDepth: Number(res.undoDepth ?? 0),
      redoDepth: Number(res.redoDepth ?? 0),
      ...(compositionDepths !== undefined ? { compositionDepths } : {}),
    }
  }

  /** An expression or template question for the session (JSON request, JSON answer). */
  async queryExpression(request: string): Promise<string> {
    const res = await this.request({ type: 'queryExpression', request }, 15000)
    return String(res.answer ?? 'null')
  }

  async setItemExtensionOverlay(
    compositionId: string | null | undefined,
    itemId: string,
    key: string,
    valueJson: string | null,
  ): Promise<void> {
    await this.request(
      {
        type: 'setItemExtensionOverlay',
        compositionId: compositionId ?? undefined,
        itemId,
        key,
        valueJson: valueJson ?? undefined,
      },
      15000,
    )
  }

  async saveProject(
    destination: string,
    uiMetadataJson?: string,
    expectedBaseRevision?: number,
  ): Promise<number> {
    const res = await this.request(
      {
        type: 'saveProject',
        destination,
        uiMetadataJson,
        ...(typeof expectedBaseRevision === 'number' ? { expectedBaseRevision } : {}),
      },
      15000,
    )
    if (this.activeSession) {
      const updatedJson =
        typeof res.projectJson === 'string' && res.projectJson.length > 0
          ? res.projectJson
          : this.activeSession.projectJson
      this.activeSession = {
        ...this.activeSession,
        savedProjectPath: destination,
        projectJson: updatedJson,
      }
    }
    return Number(res.revision ?? 0)
  }

  async writeProjectJsonChecked(
    destination: string,
    projectJson: string,
    expectedBaseRevision?: number,
  ): Promise<number> {
    const res = await this.request(
      {
        type: 'writeProjectJsonChecked',
        destination,
        projectJson,
        ...(typeof expectedBaseRevision === 'number' ? { expectedBaseRevision } : {}),
      },
      15000,
    )
    return Number(res.revision ?? 0)
  }

  async openWithJournal(
    projectJson: string,
    journalPath: string,
    media?: Record<string, string>,
  ): Promise<number> {
    this.sessionEpoch += 1
    const clonedMedia = media ? { ...media } : undefined
    const candidate = { journalPath, projectJson, media: clonedMedia }
    this.activeSession = candidate
    try {
      const res = await this.request({ type: 'openWithJournal', projectJson, journalPath, media: clonedMedia }, 15000)
      return Number(res.revision ?? 0)
    } catch (err) {
      // Only a genuine refusal clears activeSession; on timeout/crash keep it so recovery can restore it.
      if (err instanceof EngineRefusalError && this.activeSession === candidate) {
        this.activeSession = null
      }
      throw err
    }
  }

  async checkJournal(journalPath: string): Promise<JournalStatus> {
    const res = await this.request({ type: 'checkJournal', journalPath }, 10000)
    return res.status as JournalStatus
  }

  async recoverJournalSnapshot(journalPath: string): Promise<string> {
    const res = await this.request({ type: 'recoverJournalSnapshot', journalPath }, 15000)
    return String(res.projectJson ?? '')
  }

  async recoverJournal(journalPath: string, media?: Record<string, string>): Promise<number> {
    this.sessionEpoch += 1
    const clonedMedia = media ? { ...media } : undefined
    const res = await this.request({ type: 'recoverJournal', journalPath, media: clonedMedia }, 15000)
    const rev = Number(res.revision ?? 0)
    const recoveredJson = typeof res.projectJson === 'string' ? res.projectJson : ''
    this.activeSession = {
      journalPath,
      projectJson: recoveredJson || (this.activeSession?.projectJson ?? ''),
      media: clonedMedia,
    }
    return rev
  }

  async discardJournal(journalPath: string): Promise<boolean> {
    if (this.activeSession?.journalPath === journalPath) {
      this.sessionEpoch += 1
      this.activeSession = null
    }
    const res = await this.request({ type: 'discardJournal', journalPath }, 10000)
    return Boolean(res.removed)
  }
}
