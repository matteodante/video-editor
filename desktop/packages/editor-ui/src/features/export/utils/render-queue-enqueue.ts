import { buildNativeProjectPayload } from '../deps/renderer'
import type { RenderJob } from '../stores/render-queue-store'
import { isImageSequenceCodec, resolveDeliveryAudioCodec } from './alpha-delivery'
import { reserveUniqueQueueFileName } from './build-render-job'
import {
  formatSubtitleCuesAsSrt,
  prepareSubtitleExport,
  sidecarSrtPathForVideo,
} from './export-subtitles'
import { assertShadowPiecesPresent } from './native-render-pipeline'
import type { NativeRenderQueueJobSpec } from './native-render-queue-bridge'
import { convertTimelineToComposition } from './timeline-to-composition'

export interface QueueWorkspaceResolver {
  resolvePath(relativePath: string): Promise<string>
}

export type StatPathsFn = (
  paths: string[],
) => Promise<Record<string, { size: number } | null | undefined>>

function baseNameOf(p: string): string {
  const parts = p.split(/[/\\]/)
  return parts[parts.length - 1] ?? p
}

export function collectTakenQueueFileNames(existingJobs: readonly RenderJob[]): Set<string> {
  const taken = new Set<string>()
  for (const job of existingJobs) {
    if (job.fileName) {
      taken.add(job.fileName)
      // Restored native jobs do not expose their subtitle settings.
      if (job.managedByNativeQueue || job.clientSettings.subtitleMode === 'sidecar') {
        taken.add(sidecarSrtPathForVideo(job.fileName))
      }
    }
    if (job.savedPath) {
      const savedName = baseNameOf(job.savedPath)
      taken.add(savedName)
      if (job.managedByNativeQueue || job.clientSettings.subtitleMode === 'sidecar') {
        taken.add(sidecarSrtPathForVideo(savedName))
      }
    }
  }
  return taken
}

export function dedupeRenderJobsFileNames(
  jobs: readonly RenderJob[],
  existingJobs: readonly RenderJob[],
): RenderJob[] {
  const taken = collectTakenQueueFileNames(existingJobs)
  return jobs.map((job) => {
    const isSeq = isImageSequenceCodec(job.nativeCodec)
    const uniqueName = reserveUniqueQueueFileName(job.fileName, taken, isSeq)
    taken.add(uniqueName)
    return uniqueName === job.fileName ? job : { ...job, fileName: uniqueName }
  })
}

async function reserveDiskUniqueOutPath(
  fileName: string,
  taken: Set<string>,
  isSeq: boolean,
  withSrt: boolean,
  workspace: QueueWorkspaceResolver,
  statPaths?: StatPathsFn,
): Promise<{ fileName: string; outPath: string }> {
  for (let attempt = 0; attempt < 256; attempt++) {
    const candidateName = reserveUniqueQueueFileName(fileName, taken, isSeq)
    const outPath = await workspace.resolvePath(`exports/${candidateName}`)
    const sidecar = withSrt ? sidecarSrtPathForVideo(outPath) : undefined
    const paths = sidecar ? [outPath, sidecar] : [outPath]
    const conflict = sidecar && [...taken].some((name) => name.toLowerCase() === baseNameOf(sidecar).toLowerCase())
    taken.add(candidateName)
    if (conflict) continue
    const stats = await statPaths?.(paths)
    if (paths.some((file) => stats?.[file])) continue
    if (sidecar) taken.add(baseNameOf(sidecar))
    return { fileName: candidateName, outPath }
  }
  throw new Error('Unable to reserve a unique export path')
}

function resolveNativeQueueCodec(job: RenderJob): string {
  if (job.nativeCodec) return job.nativeCodec
  if (job.clientSettings.container === 'webm') return 'webm_vp9_alpha'
  if (job.clientSettings.codec === 'av1') return 'av1'
  if (job.clientSettings.codec === 'avc') return 'h264'
  return 'hevc_main10'
}

export async function prepareNativeQueueSpecs(
  jobs: readonly RenderJob[],
  existingJobs: readonly RenderJob[],
  workspace: QueueWorkspaceResolver,
  statPaths?: StatPathsFn,
): Promise<NativeRenderQueueJobSpec[]> {
  const taken = collectTakenQueueFileNames(existingJobs)
  const specs: NativeRenderQueueJobSpec[] = []
  for (const job of jobs) {
    if (job.exportMode === 'audio' || job.clientSettings.mode === 'audio') {
      throw new Error(
        'Audio-only export is not supported by the native exporter. Choose a video export format instead.',
      )
    }
    const { snapshot } = job
    const composition = convertTimelineToComposition(
      snapshot.tracks,
      snapshot.items,
      snapshot.transitions,
      snapshot.fps,
      snapshot.width,
      snapshot.height,
      job.inPoint,
      job.outPoint,
      snapshot.keyframes,
      snapshot.backgroundColor,
      snapshot.busAudioEq,
      snapshot.masterBusDb,
    )
    const subtitles = prepareSubtitleExport(job.clientSettings.subtitleMode, composition)
    const payload = buildNativeProjectPayload({
      snapshot,
      inPoint: job.inPoint ?? 0,
      outPoint: job.outPoint ?? job.durationFrames,
      omitSubtitles: subtitles.omitFromVideo,
    })
    await assertShadowPiecesPresent(payload.projectJson, payload.mediaFiles, {
      fromFrame: payload.fromFrame,
      toFrame: payload.toFrame,
    })

    const codec = resolveNativeQueueCodec(job)
    const isSeq = isImageSequenceCodec(codec)
    const { outPath } = await reserveDiskUniqueOutPath(
      job.fileName,
      taken,
      isSeq,
      Boolean(subtitles.sidecarCues?.length),
      workspace,
      statPaths,
    )
    const sidecarSrtContent =
      subtitles.sidecarCues && subtitles.sidecarCues.length > 0
        ? formatSubtitleCuesAsSrt(subtitles.sidecarCues)
        : undefined
    const sidecarSrtPath = sidecarSrtContent ? sidecarSrtPathForVideo(outPath) : undefined
    specs.push({
      name: job.name,
      projectId: job.projectId,
      projectFps: snapshot.fps,
      projectJson: payload.projectJson,
      mediaFiles: payload.mediaFiles,
      outPath,
      codec,
      audioCodec: job.audioCodec ?? resolveDeliveryAudioCodec(codec, 'aac'),
      alphaMode: job.alphaMode ?? 'none',
      hdr: job.hdr,
      width: job.clientSettings.resolution.width,
      height: job.clientSettings.resolution.height,
      bitRate: job.clientSettings.videoBitrate || undefined,
      audioBitRate: job.clientSettings.audioBitrate || 192_000,
      fromFrame: payload.fromFrame,
      toFrame: payload.toFrame,
      overwrite: false,
      ...(job.clientSettings.noEditList &&
      !isSeq &&
      (codec === 'h264' || codec.startsWith('hevc'))
        ? { noEditList: true }
        : {}),
      ...(sidecarSrtPath && sidecarSrtContent ? { sidecarSrtPath, sidecarSrtContent } : {}),
    })
  }
  return specs
}
