import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  getNextQueuedJob,
  nativeJobToRenderJob,
  useRenderQueueStore,
  type RenderJob,
} from './render-queue-store'
import {
  setNativeRenderQueueBridgeForTests,
  type NativeRenderQueueBridge,
  type NativeRenderQueueJob,
  type NativeRenderQueueJobSpec,
  type NativeRenderQueueSnapshot,
} from '../utils/native-render-queue-bridge'

function createMockNativeBridge() {
  let jobs: NativeRenderQueueJob[] = []
  let paused = false
  let seq = 0

  const snapshot = (): NativeRenderQueueSnapshot => ({
    version: 1,
    paused,
    activeJobId: jobs.find((j) => j.status === 'running')?.id ?? null,
    jobs: jobs.map((j) => ({ ...j })),
  })

  const bridge: NativeRenderQueueBridge = {
    snapshot: vi.fn(async () => snapshot()),
    enqueue: vi.fn(async (spec: NativeRenderQueueJobSpec) => {
      seq += 1
      const job: NativeRenderQueueJob = {
        id: `rq-${seq}`,
        name: spec.name,
        projectId: spec.projectId ?? null,
        outPath: spec.outPath,
        codec: spec.codec,
        audioCodec: spec.audioCodec,
        alphaMode: spec.alphaMode ?? 'none',
        hdr: spec.hdr ?? null,
        width: spec.width ?? 1920,
        height: spec.height ?? 1080,
        fromFrame: spec.fromFrame ?? null,
        toFrame: spec.toFrame ?? null,
        status: 'queued',
        doneFrames: 0,
        totalFrames: 60,
        progress: 0,
        fps: 0,
        elapsedMs: 0,
        etaMs: null,
        bytes: 0,
        error: null,
        createdAtMs: 1_700_000_000_000 + seq,
        startedAtMs: null,
        finishedAtMs: null,
      }
      jobs.push(job)
      return { ...job }
    }),
    remove: vi.fn(async (id: string) => {
      const before = jobs.length
      jobs = jobs.filter((j) => j.id !== id)
      return jobs.length < before
    }),
    reorder: vi.fn(async (id: string, newIndex: number) => {
      const idx = jobs.findIndex((j) => j.id === id)
      if (idx === -1) return false
      const [item] = jobs.splice(idx, 1)
      jobs.splice(Math.max(0, Math.min(newIndex, jobs.length)), 0, item!)
      return true
    }),
    moveJob: vi.fn(async (id: string, delta: number) => {
      const idx = jobs.findIndex((j) => j.id === id)
      if (idx === -1) return false
      const next = idx + delta
      if (next < 0 || next >= jobs.length) return false
      const [item] = jobs.splice(idx, 1)
      jobs.splice(next, 0, item!)
      return true
    }),
    setPaused: vi.fn(async (nextPaused: boolean) => {
      paused = nextPaused
    }),
    cancel: vi.fn(async (id: string) => {
      const job = jobs.find((j) => j.id === id)
      if (!job) return false
      jobs = jobs.map((j) => (j.id === id ? { ...j, status: 'cancelled' } : j))
      return true
    }),
    retry: vi.fn(async (id: string) => {
      const job = jobs.find((j) => j.id === id)
      if (!job) return false
      jobs = jobs.map((j) => (j.id === id ? { ...j, status: 'queued', error: null } : j))
      return true
    }),
    clearCompleted: vi.fn(async () => {
      const before = jobs.length
      jobs = jobs.filter((j) => j.status === 'queued' || j.status === 'running')
      return before - jobs.length
    }),
    clearAll: vi.fn(async () => {
      const count = jobs.length
      jobs = []
      return count
    }),
  }

  return { bridge, getInternalJobs: () => jobs }
}

function makeFallbackJob(id: string): RenderJob {
  return {
    id,
    name: `Fallback ${id}`,
    status: 'queued',
    progress: 0,
    inPoint: null,
    outPoint: null,
    durationFrames: 30,
    exportMode: 'video',
    clientSettings: {
      mode: 'video',
      container: 'mp4',
      codec: 'hevc',
      quality: 'high',
      resolution: { width: 1920, height: 1080 },
      fps: 30,
      videoBitrate: 10_000_000,
      audioBitrate: 192_000,
    },
    snapshot: {
      tracks: [],
      items: [],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      colorManaged: false,
    },
    fileName: `${id}.mp4`,
    createdAt: 1000,
  }
}

describe('render-queue-store native Rust RenderQueue migration', () => {
  beforeEach(() => {
    useRenderQueueStore.setState({
      jobs: [],
      isPaused: false,
      activeJobId: null,
      nativeBacked: false,
    })
  })

  afterEach(() => {
    setNativeRenderQueueBridgeForTests(undefined)
  })

  it('delegates enqueue, reorder, pause, cancel, retry, and clear to the native bridge', async () => {
    const { bridge } = createMockNativeBridge()
    setNativeRenderQueueBridgeForTests(bridge)

    const job1 = await useRenderQueueStore.getState().enqueueNativeJob({
      name: 'Alpha Master',
      projectJson: '{}',
      mediaFiles: {},
      outPath: '/exports/alpha.mov',
      codec: 'prores_4444',
      audioCodec: 'pcm_s24le',
      alphaMode: 'straight',
      width: 1920,
      height: 1080,
    })
    const job2 = await useRenderQueueStore.getState().enqueueNativeJob({
      name: 'WebM Overlay',
      projectJson: '{}',
      mediaFiles: {},
      outPath: '/exports/overlay.webm',
      codec: 'webm_vp9_alpha',
      audioCodec: 'opus',
      alphaMode: 'premultiplied',
    })

    expect(job1?.managedByNativeQueue).toBe(true)
    expect(job1?.nativeCodec).toBe('prores_4444')
    expect(job1?.alphaMode).toBe('straight')
    expect(job2?.audioCodec).toBe('opus')
    expect(useRenderQueueStore.getState().nativeBacked).toBe(true)

    // Native-managed jobs are NOT picked up by the JS fallback runner.
    expect(getNextQueuedJob(useRenderQueueStore.getState().jobs)).toBeUndefined()

    useRenderQueueStore.getState().moveJob(job2!.id, -1)
    await vi.waitFor(() => {
      expect(bridge.moveJob).toHaveBeenCalledWith(job2!.id, -1)
      expect(useRenderQueueStore.getState().jobs[0]?.id).toBe(job2!.id)
    })

    useRenderQueueStore.getState().setPaused(true)
    await vi.waitFor(() => {
      expect(bridge.setPaused).toHaveBeenCalledWith(true)
      expect(useRenderQueueStore.getState().isPaused).toBe(true)
    })

    useRenderQueueStore.getState().cancelJob(job1!.id)
    await vi.waitFor(() => {
      expect(bridge.cancel).toHaveBeenCalledWith(job1!.id)
      expect(useRenderQueueStore.getState().jobs.find((j) => j.id === job1!.id)?.status).toBe(
        'cancelled',
      )
    })

    useRenderQueueStore.getState().retryJob(job1!.id)
    await vi.waitFor(() => {
      expect(bridge.retry).toHaveBeenCalledWith(job1!.id)
      expect(useRenderQueueStore.getState().jobs.find((j) => j.id === job1!.id)?.status).toBe(
        'queued',
      )
    })

    useRenderQueueStore.getState().cancelJob(job2!.id)
    await vi.waitFor(() => {
      expect(useRenderQueueStore.getState().jobs.find((j) => j.id === job2!.id)?.status).toBe(
        'cancelled',
      )
    })

    useRenderQueueStore.getState().clearFinished()
    await vi.waitFor(() => {
      expect(bridge.clearCompleted).toHaveBeenCalledTimes(1)
      expect(useRenderQueueStore.getState().jobs.map((j) => j.id)).toEqual([job1!.id])
    })

    useRenderQueueStore.getState().clearAll()
    await vi.waitFor(() => {
      expect(bridge.clearAll).toHaveBeenCalledTimes(1)
      expect(useRenderQueueStore.getState().jobs).toHaveLength(0)
    })
  })

  it('falls back cleanly to in-memory queue when no native bridge is available', async () => {
    setNativeRenderQueueBridgeForTests(null)

    const nativeResult = await useRenderQueueStore.getState().enqueueNativeJob({
      name: 'No Bridge',
      projectJson: '{}',
      mediaFiles: {},
      outPath: '/exports/out.mp4',
      codec: 'av1',
      audioCodec: 'aac',
    })
    expect(nativeResult).toBeNull()
    expect(await useRenderQueueStore.getState().syncFromNativeQueue()).toBe(false)

    const localJob = makeFallbackJob('local-1')
    useRenderQueueStore.getState().enqueueJobs([localJob])
    expect(getNextQueuedJob(useRenderQueueStore.getState().jobs)?.id).toBe('local-1')

    useRenderQueueStore.getState().cancelJob('local-1')
    expect(useRenderQueueStore.getState().jobs[0]?.status).toBe('cancelled')

    useRenderQueueStore.getState().retryJob('local-1')
    expect(useRenderQueueStore.getState().jobs[0]?.status).toBe('queued')
  })

  it('maps native job fields including progress, alpha mode, and completion bytes', () => {
    const mapped = nativeJobToRenderJob({
      id: 'rq-99',
      name: 'EXR Sequence',
      projectId: 'proj-1',
      outPath: '/exports/exr/frame.exr',
      codec: 'exr_16f',
      audioCodec: 'pcm_s24le',
      alphaMode: 'straight',
      hdr: null,
      width: 3840,
      height: 2160,
      fromFrame: 0,
      toFrame: 120,
      status: 'completed',
      doneFrames: 120,
      totalFrames: 120,
      progress: 1,
      fps: 24,
      elapsedMs: 5000,
      etaMs: 0,
      bytes: 123_456,
      error: null,
      createdAtMs: 100,
      startedAtMs: 200,
      finishedAtMs: 5200,
    })

    expect(mapped.status).toBe('completed')
    expect(mapped.progress).toBe(100)
    expect(mapped.savedPath).toBe('/exports/exr/frame.exr')
    expect(mapped.fileSize).toBe(123_456)
    expect(mapped.alphaMode).toBe('straight')
    expect(mapped.nativeCodec).toBe('exr_16f')
    expect(mapped.managedByNativeQueue).toBe(true)
  })
})
