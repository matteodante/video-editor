import { create } from 'zustand'
import type { TimelineTrack, TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'
import type { AudioEqSettings } from '@/types/audio'
import type { ClientExportSettings, RenderProgress } from '../deps/renderer'
import type { ExportAlphaMode } from '../utils/alpha-delivery'
import type { FrozenNativePayload } from '../utils/native-render-pipeline'
import {
  getNativeRenderQueueBridge,
  type NativeRenderQueueJob,
  type NativeRenderQueueJobSpec,
  type NativeRenderQueueSnapshot,
} from '../utils/native-render-queue-bridge'
import { abortJob } from '../utils/render-queue-control'

export type RenderJobStatus = 'queued' | 'rendering' | 'completed' | 'failed' | 'cancelled'

export interface RenderJobSnapshot {
  tracks: TimelineTrack[]
  items: TimelineItem[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
  fps: number
  width: number
  height: number
  backgroundColor?: string
  busAudioEq?: AudioEqSettings
  masterBusDb?: number
  audioBuses?: unknown[]
  cameras?: unknown[]
  lights?: unknown[]
  colorManaged: boolean
  frozenNativePayload?: FrozenNativePayload
}

export interface RenderJob {
  id: string
  name: string
  projectId?: string
  status: RenderJobStatus
  progress: number
  phase?: RenderProgress['phase']
  progressMessage?: string
  renderedFrames?: number
  totalFrames?: number
  inPoint: number | null
  outPoint: number | null
  durationFrames: number
  exportMode: 'video' | 'audio'
  clientSettings: ClientExportSettings
  snapshot: RenderJobSnapshot
  fileName: string
  savedPath?: string
  fileSize?: number
  error?: string
  createdAt: number
  startedAt?: number
  finishedAt?: number
  /** Optional Rust delivery codec override (e.g. `prores_4444`, `webm_vp9_alpha`, `exr_16f`, `dnxhr_hqx`, `av1`). */
  nativeCodec?: string
  /** Optional alpha preservation mode (`none`, `straight`, `premultiplied`). */
  alphaMode?: ExportAlphaMode
  /** Optional audio codec override (`aac`, `pcm_s16le`, `pcm_s24le`, `opus`, `none`). */
  audioCodec?: string
  /** Optional HDR transfer (`pq`, `hlg`). */
  hdr?: 'pq' | 'hlg'
  /** True when this job is persisted and executed by the Rust background Render Queue. */
  managedByNativeQueue?: boolean
}

interface RenderQueueState {
  jobs: RenderJob[]
  isPaused: boolean
  activeJobId: string | null
  nativeBacked: boolean
}

interface RenderQueueActions {
  enqueueJobs: (jobs: RenderJob[]) => void
  enqueueNativeJob: (spec: NativeRenderQueueJobSpec) => Promise<RenderJob | null>
  syncFromNativeQueue: () => Promise<boolean>
  applyNativeSnapshot: (snapshot: NativeRenderQueueSnapshot) => void
  removeJob: (id: string) => void
  cancelJob: (id: string) => void
  retryJob: (id: string) => void
  clearFinished: () => void
  clearAll: () => void
  moveJob: (id: string, direction: -1 | 1) => void
  setPaused: (paused: boolean) => void
  hydrate: (jobs: RenderJob[], isPaused: boolean) => void

  markRendering: (id: string) => void
  updateJobProgress: (id: string, progress: RenderProgress) => void
  markCompleted: (
    id: string,
    info: { savedPath: string; fileSize: number; fileName?: string },
  ) => void
  markFailed: (id: string, error: string) => void
  markCancelled: (id: string) => void
}

const isFinished = (s: RenderJobStatus): boolean =>
  s === 'completed' || s === 'failed' || s === 'cancelled'

function patchJob(
  jobs: RenderJob[],
  id: string,
  patch: (job: RenderJob) => RenderJob,
): RenderJob[] {
  return jobs.map((job) => (job.id === id ? patch(job) : job))
}

function mapNativeStatus(status: string): RenderJobStatus {
  switch (status) {
    case 'queued':
      return 'queued'
    case 'running':
    case 'rendering':
      return 'rendering'
    case 'completed':
    case 'done':
      return 'completed'
    case 'cancelled':
    case 'canceled':
      return 'cancelled'
    default:
      return 'failed'
  }
}

function normalizeAlphaMode(raw: string): ExportAlphaMode {
  if (raw === 'straight' || raw === 'premultiplied') return raw
  return 'none'
}

function fileNameFromPath(outPath: string): string {
  const parts = outPath.split(/[/\\]/)
  return parts[parts.length - 1] || outPath
}

function mapNativeContainer(codec: string): ClientExportSettings['container'] {
  const c = codec.toLowerCase()
  if (c.startsWith('prores') || c.startsWith('dnxhr')) return 'mov'
  if (c.includes('vp9') || c.includes('webm')) return 'webm'
  return 'mp4'
}

function mapNativeClientCodec(codec: string): ClientExportSettings['codec'] {
  const c = codec.toLowerCase()
  if (c === 'h264' || c === 'avc') return 'avc'
  if (c.includes('vp9')) return 'vp9'
  if (c === 'av1') return 'av1'
  return 'hevc'
}

export function nativeJobToRenderJob(
  native: NativeRenderQueueJob,
  previous?: RenderJob,
): RenderJob {
  const status = mapNativeStatus(native.status)
  const width = native.width ?? previous?.clientSettings.resolution.width ?? 1920
  const height = native.height ?? previous?.clientSettings.resolution.height ?? 1080
  const from = native.fromFrame ?? previous?.inPoint ?? null
  const to = native.toFrame ?? previous?.outPoint ?? null
  const durationFrames =
    native.totalFrames > 0
      ? native.totalFrames
      : from !== null && to !== null && to > from
        ? to - from
        : (previous?.durationFrames ?? 0)
  const pct = Math.min(100, Math.max(0, Math.round(native.progress * 100)))
  const progressMessage =
    status === 'rendering' && native.fps > 0
      ? `${native.fps.toFixed(1)} fps`
      : previous?.progressMessage

  return {
    id: native.id,
    name: native.name,
    projectId: native.projectId ?? previous?.projectId,
    status,
    progress: status === 'completed' ? 100 : pct,
    phase: status === 'rendering' ? 'encoding' : undefined,
    progressMessage,
    renderedFrames: native.doneFrames,
    totalFrames: native.totalFrames,
    inPoint: from,
    outPoint: to,
    durationFrames,
    exportMode: previous?.exportMode ?? 'video',
    clientSettings: previous?.clientSettings ?? {
      mode: 'video',
      container: mapNativeContainer(native.codec),
      codec: mapNativeClientCodec(native.codec),
      quality: 'high',
      resolution: { width, height },
      fps: previous?.snapshot.fps ?? 30,
      videoBitrate: 0,
      audioBitrate: 192_000,
    },
    snapshot: previous?.snapshot ?? {
      tracks: [],
      items: [],
      transitions: [],
      keyframes: [],
      fps: 30,
      width,
      height,
      colorManaged: false,
    },
    fileName: previous?.fileName ?? fileNameFromPath(native.outPath),
    savedPath: status === 'completed' ? native.outPath : previous?.savedPath,
    fileSize: native.bytes > 0 ? native.bytes : previous?.fileSize,
    error: native.error ?? undefined,
    createdAt: native.createdAtMs,
    startedAt: native.startedAtMs ?? undefined,
    finishedAt: native.finishedAtMs ?? undefined,
    nativeCodec: native.codec,
    alphaMode: normalizeAlphaMode(native.alphaMode),
    audioCodec: native.audioCodec,
    hdr: native.hdr === 'pq' || native.hdr === 'hlg' ? native.hdr : undefined,
    managedByNativeQueue: true,
  }
}

export const useRenderQueueStore = create<RenderQueueState & RenderQueueActions>()((set, get) => ({
  jobs: [],
  isPaused: false,
  activeJobId: null,
  nativeBacked: false,

  enqueueJobs: (newJobs) => set((state) => ({ jobs: [...state.jobs, ...newJobs] })),

  enqueueNativeJob: async (spec) => {
    const bridge = getNativeRenderQueueBridge()
    if (!bridge) return null
    const nativeJob = await bridge.enqueue(spec)
    const mapped = nativeJobToRenderJob(nativeJob)
    set((state) => {
      const exists = state.jobs.some((j) => j.id === mapped.id)
      return {
        nativeBacked: true,
        jobs: exists ? patchJob(state.jobs, mapped.id, () => mapped) : [...state.jobs, mapped],
      }
    })
    return mapped
  },

  applyNativeSnapshot: (snapshot) =>
    set((state) => {
      const prevById = new Map(state.jobs.map((j) => [j.id, j]))
      const jobs = snapshot.jobs.map((nj) => nativeJobToRenderJob(nj, prevById.get(nj.id)))
      return {
        nativeBacked: true,
        isPaused: snapshot.paused,
        activeJobId: snapshot.activeJobId ?? null,
        jobs,
      }
    }),

  syncFromNativeQueue: async () => {
    const bridge = getNativeRenderQueueBridge()
    if (!bridge) return false
    const snapshot = await bridge.snapshot()
    get().applyNativeSnapshot(snapshot)
    return true
  },

  removeJob: (id) => {
    const bridge = getNativeRenderQueueBridge()
    const target = get().jobs.find((j) => j.id === id)
    if (bridge && target?.managedByNativeQueue) {
      void bridge.remove(id).then(() => get().syncFromNativeQueue())
    }
    set((state) => {
      if (state.activeJobId === id) abortJob(id)
      return {
        jobs: state.jobs.filter((job) => job.id !== id),
        activeJobId: state.activeJobId === id ? null : state.activeJobId,
      }
    })
  },

  cancelJob: (id) => {
    const job = get().jobs.find((j) => j.id === id)
    if (!job) return
    const bridge = getNativeRenderQueueBridge()
    if (bridge && job.managedByNativeQueue) {
      void bridge.cancel(id).then(() => get().syncFromNativeQueue())
    }
    if (job.status === 'rendering') {
      abortJob(id)
      return
    }
    if (job.status === 'queued') {
      set((state) => ({
        jobs: patchJob(state.jobs, id, (j) => ({
          ...j,
          status: 'cancelled',
          finishedAt: Date.now(),
        })),
      }))
    }
  },

  retryJob: (id) => {
    const bridge = getNativeRenderQueueBridge()
    const target = get().jobs.find((j) => j.id === id)
    if (bridge && target?.managedByNativeQueue) {
      void bridge.retry(id).then(() => get().syncFromNativeQueue())
    }
    set((state) => ({
      jobs: patchJob(state.jobs, id, (job) =>
        isFinished(job.status)
          ? {
              ...job,
              status: 'queued',
              progress: 0,
              phase: undefined,
              progressMessage: undefined,
              renderedFrames: undefined,
              totalFrames: undefined,
              error: undefined,
              savedPath: undefined,
              fileSize: undefined,
              startedAt: undefined,
              finishedAt: undefined,
            }
          : job,
      ),
    }))
  },

  clearFinished: () => {
    const bridge = getNativeRenderQueueBridge()
    if (bridge && get().nativeBacked) {
      void bridge.clearCompleted().then(() => get().syncFromNativeQueue())
    }
    set((state) => ({ jobs: state.jobs.filter((job) => !isFinished(job.status)) }))
  },

  clearAll: () => {
    const bridge = getNativeRenderQueueBridge()
    if (bridge && get().nativeBacked) {
      void bridge.clearAll().then(() => get().syncFromNativeQueue())
    }
    set((state) => {
      if (state.activeJobId) abortJob(state.activeJobId)
      return { jobs: [], activeJobId: null }
    })
  },

  moveJob: (id, direction) => {
    const bridge = getNativeRenderQueueBridge()
    const target = get().jobs.find((j) => j.id === id)
    if (bridge && target?.managedByNativeQueue) {
      void bridge.moveJob(id, direction).then(() => get().syncFromNativeQueue())
    }
    set((state) => {
      const index = state.jobs.findIndex((job) => job.id === id)
      if (index === -1) return state
      const next = index + direction
      if (next < 0 || next >= state.jobs.length) return state
      const jobs = [...state.jobs]
      const [moved] = jobs.splice(index, 1)
      jobs.splice(next, 0, moved!)
      return { jobs }
    })
  },

  setPaused: (paused) => {
    const bridge = getNativeRenderQueueBridge()
    if (bridge && get().nativeBacked) {
      void bridge.setPaused(paused).then(() => get().syncFromNativeQueue())
    }
    set({ isPaused: paused })
  },

  hydrate: (jobs, isPaused) => set({ jobs, isPaused, activeJobId: null }),

  markRendering: (id) =>
    set((state) => ({
      activeJobId: id,
      jobs: patchJob(state.jobs, id, (job) => ({
        ...job,
        status: 'rendering',
        progress: 0,
        phase: 'preparing',
        startedAt: Date.now(),
        error: undefined,
      })),
    })),

  updateJobProgress: (id, progress) =>
    set((state) => ({
      jobs: patchJob(state.jobs, id, (job) =>
        job.status === 'rendering'
          ? {
              ...job,
              progress: progress.progress,
              phase: progress.phase,
              progressMessage: progress.message,
              renderedFrames: progress.currentFrame,
              totalFrames: progress.totalFrames,
            }
          : job,
      ),
    })),

  markCompleted: (id, info) =>
    set((state) => ({
      activeJobId: state.activeJobId === id ? null : state.activeJobId,
      jobs: patchJob(state.jobs, id, (job) => ({
        ...job,
        status: 'completed',
        progress: 100,
        savedPath: info.savedPath,
        fileSize: info.fileSize,
        ...(info.fileName !== undefined && { fileName: info.fileName }),
        finishedAt: Date.now(),
      })),
    })),

  markFailed: (id, error) =>
    set((state) => ({
      activeJobId: state.activeJobId === id ? null : state.activeJobId,
      jobs: patchJob(state.jobs, id, (job) => ({
        ...job,
        status: 'failed',
        error,
        finishedAt: Date.now(),
      })),
    })),

  markCancelled: (id) =>
    set((state) => ({
      activeJobId: state.activeJobId === id ? null : state.activeJobId,
      jobs: patchJob(state.jobs, id, (job) => ({
        ...job,
        status: 'cancelled',
        finishedAt: Date.now(),
      })),
    })),
}))

export function getNextQueuedJob(jobs: RenderJob[]): RenderJob | undefined {
  return jobs.find((job) => job.status === 'queued' && !job.managedByNativeQueue)
}
