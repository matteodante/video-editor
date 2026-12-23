import type { ExtendedExportSettings } from '@/types/export'
import { scene3dFields } from '../deps/timeline'
import type { ProjectMarker } from '@/types/timeline'
import {
  getActiveExportSequenceId,
  getExportableSequence,
  type ExportableSequence,
} from '@/features/export/deps/timeline-compositions'
import { useProjectStore } from '@/features/export/deps/projects'
import { sanitizeWorkspaceFileName } from '@/infrastructure/storage/workspace-fs/paths'
import {
  buildNativeProjectPayload,
  mapRequestedClientSettings,
  resolveClientSettings,
} from '../deps/renderer'
import { assessSmartCopyEligibility } from './smart-copy'
import type { ClientExportSettings } from '../deps/renderer'
import {
  isImageSequenceCodec,
  resolveDeliveryOutputExtension,
  type ExportAlphaMode,
} from './alpha-delivery'
import type { RenderJob, RenderJobSnapshot } from '../stores/render-queue-store'

export interface FrameRange {
  start: number
  end: number
}

function clone<T>(value: T): T {
  return typeof structuredClone === 'function'
    ? structuredClone(value)
    : (JSON.parse(JSON.stringify(value)) as T)
}

function timelineDurationFrames(
  items: ReadonlyArray<{ from: number; durationInFrames: number }>,
): number {
  if (items.length === 0) return 0
  return Math.max(...items.map((item) => item.from + item.durationInFrames))
}

interface TimelineCapture {
  snapshot: RenderJobSnapshot
  fps: number
  projectId?: string
  projectName: string
  durationFrames: number
  storeInPoint: number | null
  storeOutPoint: number | null
  markers: ProjectMarker[]
}

export function buildRenderSnapshot(seq: ExportableSequence, colorManaged: boolean): RenderJobSnapshot {
  return {
    tracks: seq.tracks,
    items: seq.items,
    transitions: seq.transitions,
    keyframes: seq.keyframes,
    fps: seq.fps,
    width: seq.width,
    height: seq.height,
    backgroundColor: seq.backgroundColor,
    busAudioEq: seq.busAudioEq,
    masterBusDb: seq.masterBusDb,
    audioBuses: seq.audioBuses,
    ...scene3dFields(seq),
    colorManaged,
  }
}

function captureTimeline(
  sequence?: ExportableSequence,
  omitSubtitles?: boolean,
): TimelineCapture {
  const seq = sequence ?? getExportableSequence(getActiveExportSequenceId())
  const currentProject = useProjectStore.getState().currentProject

  const snapshot = clone(buildRenderSnapshot(seq, Boolean(currentProject?.metadata?.colorManagement)))

  if (omitSubtitles !== undefined && (currentProject || seq.id !== null)) {
    snapshot.frozenNativePayload = {
      omitSubtitles,
      payload: buildNativeProjectPayload({
        snapshot: seq.id === null ? undefined : snapshot,
        omitSubtitles,
      }),
    }
  }

  const baseName = currentProject?.name ?? 'export'
  const projectName = seq.id === null ? baseName : `${baseName} - ${seq.name}`

  return {
    snapshot,
    fps: seq.fps,
    projectId: currentProject?.id,
    projectName,
    durationFrames: seq.durationFrames || timelineDurationFrames(seq.items),
    storeInPoint: seq.inPoint,
    storeOutPoint: seq.outPoint,
    markers: seq.markers,
  }
}

function stripExtension(stem: string, container: string): string {
  const suffix = `.${container}`
  const trimmed = stem.trim()
  return trimmed.toLowerCase().endsWith(suffix) && trimmed.length > suffix.length
    ? trimmed.slice(0, -suffix.length)
    : trimmed
}

function rangeLabel(inPoint: number | null, outPoint: number | null, fps: number): string {
  if (inPoint == null || outPoint == null) return ''
  const startSec = Math.round(inPoint / fps)
  const endSec = Math.round(outPoint / fps)
  return ` ${startSec}s-${endSec}s`
}

export function reserveUniqueQueueFileName(
  fileName: string,
  takenNames: ReadonlySet<string>,
  isSequence = false,
): string {
  const takenLower = new Set<string>()
  for (const name of takenNames) {
    takenLower.add(name.trim().toLowerCase())
  }
  const trimmed = fileName.trim()
  if (!takenLower.has(trimmed.toLowerCase())) {
    return trimmed
  }
  const dot = trimmed.lastIndexOf('.')
  const hasExt = !isSequence && dot > 0 && dot < trimmed.length - 1
  const stem = hasExt ? trimmed.slice(0, dot) : trimmed
  const ext = hasExt ? trimmed.slice(dot) : ''
  for (let suffix = 2; suffix < 10_000; suffix++) {
    const candidate = `${stem}-${suffix}${ext}`
    if (!takenLower.has(candidate.toLowerCase())) {
      return candidate
    }
  }
  return trimmed
}

export interface BuildRenderJobOptions {
  settings: ExtendedExportSettings
  inPoint?: number | null
  outPoint?: number | null
  name?: string
  fileStem?: string
  capture?: TimelineCapture
  sequence?: ExportableSequence
  deliveryCodec?: string
  alphaMode?: ExportAlphaMode
  audioCodec?: string
  hdr?: 'pq' | 'hlg'
  existingFileNames?: Iterable<string>
}

interface DeliveryJobOverrides {
  deliveryCodec?: string
  alphaMode?: ExportAlphaMode
  audioCodec?: string
  hdr?: 'pq' | 'hlg'
}

function assembleJob(
  capture: TimelineCapture,
  clientSettings: ClientExportSettings,
  exportMode: 'video' | 'audio',
  inPoint: number | null,
  outPoint: number | null,
  name?: string,
  fileStem?: string,
  delivery?: DeliveryJobOverrides,
  takenNames?: Set<string>,
): RenderJob {
  const hasRange = inPoint != null && outPoint != null
  const durationFrames = hasRange ? outPoint - inPoint : capture.durationFrames

  const label = rangeLabel(inPoint, outPoint, capture.fps)
  const displayName = name ?? `${capture.projectName}${label}`
  const ext = delivery?.deliveryCodec
    ? resolveDeliveryOutputExtension(delivery.deliveryCodec)
    : clientSettings.container
  const stem = sanitizeWorkspaceFileName(
    fileStem === undefined ? `${capture.projectName}${label}` : stripExtension(fileStem, ext),
    'export',
  )
  const isSeq = Boolean(delivery?.deliveryCodec && isImageSequenceCodec(delivery.deliveryCodec))
  const rawFileName = sanitizeWorkspaceFileName(isSeq ? stem : `${stem}.${ext}`)
  const fileName = takenNames
    ? reserveUniqueQueueFileName(rawFileName, takenNames, isSeq)
    : rawFileName
  takenNames?.add(fileName)

  return {
    id: crypto.randomUUID(),
    name: displayName,
    projectId: capture.projectId,
    status: 'queued',
    progress: 0,
    inPoint,
    outPoint,
    durationFrames,
    exportMode,
    clientSettings,
    snapshot: capture.snapshot,
    fileName,
    createdAt: Date.now(),
    ...(delivery?.deliveryCodec ? { nativeCodec: delivery.deliveryCodec } : {}),
    ...(delivery?.alphaMode ? { alphaMode: delivery.alphaMode } : {}),
    ...(delivery?.audioCodec ? { audioCodec: delivery.audioCodec } : {}),
    ...(delivery?.hdr ? { hdr: delivery.hdr } : {}),
  }
}

export async function buildRenderJob({
  settings,
  inPoint = null,
  outPoint = null,
  name,
  fileStem,
  capture,
  sequence,
  deliveryCodec,
  alphaMode,
  audioCodec,
  hdr,
  existingFileNames,
}: BuildRenderJobOptions): Promise<RenderJob> {
  const takenNames = existingFileNames ? new Set(existingFileNames) : undefined
  const requestedForFreeze = mapRequestedClientSettings(
    settings,
    capture?.fps ?? sequence?.fps ?? getExportableSequence(getActiveExportSequenceId()).fps,
  )
  const omitSubtitles = requestedForFreeze.clientSettings.subtitleMode !== 'burn'
  const cap = capture ?? captureTimeline(sequence, omitSubtitles)
  const requested = mapRequestedClientSettings(settings, cap.fps)
  const delivery: DeliveryJobOverrides = {
    ...(deliveryCodec ? { deliveryCodec } : {}),
    ...(alphaMode ? { alphaMode } : {}),
    ...(audioCodec ? { audioCodec } : {}),
    ...(hdr ? { hdr } : {}),
  }
  if (deliveryCodec) {
    return assembleJob(
      cap,
      requested.clientSettings,
      requested.exportMode,
      inPoint,
      outPoint,
      name,
      fileStem,
      delivery,
      takenNames,
    )
  }
  const smartCopy = assessSmartCopyEligibility({
    settings: requested.clientSettings,
    tracks: cap.snapshot.tracks,
    items: cap.snapshot.items,
    transitions: cap.snapshot.transitions,
    keyframes: cap.snapshot.keyframes,
    fps: cap.snapshot.fps,
    width: cap.snapshot.width,
    height: cap.snapshot.height,
    inPoint,
    outPoint,
    busAudioEq: cap.snapshot.busAudioEq,
    masterBusDb: cap.snapshot.masterBusDb,
    colorManaged: cap.snapshot.colorManaged,
  })
  const { clientSettings, exportMode } = smartCopy.eligible
    ? requested
    : await resolveClientSettings(settings, cap.fps)
  return assembleJob(
    cap,
    clientSettings,
    exportMode,
    inPoint,
    outPoint,
    name,
    fileStem,
    delivery,
    takenNames,
  )
}

export function rangesFromMarkers(
  markers: ProjectMarker[],
  rangeStart: number,
  rangeEnd: number,
): FrameRange[] {
  if (rangeEnd <= rangeStart) return []
  const cuts = [
    rangeStart,
    ...markers.map((m) => Math.round(m.frame)).filter((f) => f > rangeStart && f < rangeEnd),
    rangeEnd,
  ]
  const unique = [...new Set(cuts)].sort((a, b) => a - b)
  const ranges: FrameRange[] = []
  for (let i = 0; i < unique.length - 1; i++) {
    const start = unique[i]!
    const end = unique[i + 1]!
    if (end > start) ranges.push({ start, end })
  }
  return ranges
}

export function rangesFromFixedDuration(
  rangeStart: number,
  rangeEnd: number,
  chunkFrames: number,
): FrameRange[] {
  if (rangeEnd <= rangeStart || chunkFrames <= 0) return []
  const ranges: FrameRange[] = []
  for (let start = rangeStart; start < rangeEnd; start += chunkFrames) {
    ranges.push({ start, end: Math.min(start + chunkFrames, rangeEnd) })
  }
  return ranges
}

export async function buildSegmentJobs(
  settings: ExtendedExportSettings,
  ranges: FrameRange[],
  partLabel: (index: number, range: FrameRange) => string,
  sequence?: ExportableSequence,
  delivery?: DeliveryJobOverrides,
  existingFileNames?: Iterable<string>,
): Promise<RenderJob[]> {
  const takenNames = new Set(existingFileNames ?? [])
  const omitSubtitles =
    mapRequestedClientSettings(
      settings,
      sequence?.fps ?? getExportableSequence(getActiveExportSequenceId()).fps,
    ).clientSettings.subtitleMode !== 'burn'
  const capture = captureTimeline(sequence, omitSubtitles)
  const { clientSettings, exportMode } = delivery?.deliveryCodec
    ? mapRequestedClientSettings(settings, capture.fps)
    : await resolveClientSettings(settings, capture.fps)
  return ranges.map((range, i) =>
    assembleJob(
      capture,
      clientSettings,
      exportMode,
      range.start,
      range.end,
      partLabel(i, range),
      undefined,
      delivery,
      takenNames,
    ),
  )
}
