import { useEffect } from 'react'
import { createLogger } from '@/shared/logging/logger'
import { loadRenderQueue, saveRenderQueue } from '@/infrastructure/storage'
import { failInterruptedJob } from '@/studio/export/interrupted-job'
import {
  useRenderQueueStore,
  type RenderJob,
  type RenderJobSnapshot,
} from '../stores/render-queue-store'
import { getNativeRenderQueueBridge } from '../utils/native-render-queue-bridge'

const log = createLogger('RenderQueue')

const SCHEMA_VERSION = 1

type PersistedJob = Omit<RenderJob, 'snapshot'> & { snapshotId: string }

interface PersistedRenderQueue {
  version: number
  isPaused: boolean
  snapshots: Record<string, RenderJobSnapshot>
  jobs: PersistedJob[]
}

function serialize(jobs: RenderJob[], isPaused: boolean): PersistedRenderQueue {
  const idBySnapshot = new Map<RenderJobSnapshot, string>()
  const snapshots: Record<string, RenderJobSnapshot> = {}
  const persistedJobs = jobs.map((job) => {
    let snapshotId = idBySnapshot.get(job.snapshot)
    if (!snapshotId) {
      snapshotId = `s${idBySnapshot.size}`
      idBySnapshot.set(job.snapshot, snapshotId)
      snapshots[snapshotId] = job.snapshot
    }
    const { snapshot: _snapshot, ...rest } = job
    return { ...rest, snapshotId }
  })
  return { version: SCHEMA_VERSION, isPaused, snapshots, jobs: persistedJobs }
}

function deserialize(file: PersistedRenderQueue | null): { jobs: RenderJob[]; isPaused: boolean } {
  if (!file || file.version !== SCHEMA_VERSION || !Array.isArray(file.jobs)) {
    return { jobs: [], isPaused: false }
  }
  const jobs = file.jobs
    .map((persisted): RenderJob | null => {
      const snapshot = file.snapshots?.[persisted.snapshotId]
      if (!snapshot) return null
      const { snapshotId: _snapshotId, ...stored } = persisted
      const rest = failInterruptedJob(stored)
      const status = rest.status
      const requeued = status === 'queued'
      return {
        ...rest,
        status,
        snapshot,
        progress: requeued ? 0 : rest.progress,
        phase: requeued ? undefined : rest.phase,
        renderedFrames: requeued ? undefined : rest.renderedFrames,
        totalFrames: requeued ? undefined : rest.totalFrames,
        startedAt: requeued ? undefined : rest.startedAt,
      }
    })
    .filter((job): job is RenderJob => job !== null)
  const hasQueued = jobs.some((job) => job.status === 'queued')
  return { jobs, isPaused: hasQueued }
}

function queueSignature(): string {
  const { jobs, isPaused } = useRenderQueueStore.getState()
  return `${isPaused ? 'p' : ''}|${jobs.map((j) => `${j.id}:${j.status}`).join('|')}`
}

export function useRenderQueuePersistence(projectId: string): void {
  useEffect(() => {
    let cancelled = false
    let hydrated = false
    let unsubscribe = () => {}
    let saveQueued = false
    let lastSignature = ''

    const save = () => {
      const { jobs, isPaused } = useRenderQueueStore.getState()
      void saveRenderQueue(projectId, serialize(jobs, isPaused)).catch((err) =>
        log.warn('Failed to persist render queue', err),
      )
    }

    const scheduleSave = () => {
      if (saveQueued) return
      saveQueued = true
      queueMicrotask(() => {
        saveQueued = false
        if (!cancelled) save()
      })
    }

    useRenderQueueStore.getState().hydrate([], false)

    void (async () => {
      const nativeBridge = getNativeRenderQueueBridge()
      if (nativeBridge) {
        try {
          const synced = await useRenderQueueStore.getState().syncFromNativeQueue()
          if (cancelled) return
          if (synced) {
            hydrated = false
            return
          }
        } catch (err) {
          log.warn('Failed to sync native Rust render queue, falling back to local store', err)
        }
      }
      let restored: { jobs: RenderJob[]; isPaused: boolean } = { jobs: [], isPaused: false }
      try {
        restored = deserialize(await loadRenderQueue<PersistedRenderQueue>(projectId))
      } catch (err) {
        log.warn('Failed to load render queue', err)
      }
      if (cancelled) return

      useRenderQueueStore.getState().hydrate(restored.jobs, restored.isPaused)
      hydrated = true
      lastSignature = queueSignature()

      unsubscribe = useRenderQueueStore.subscribe(() => {
        const signature = queueSignature()
        if (signature === lastSignature) return
        lastSignature = signature
        scheduleSave()
      })
    })()

    return () => {
      cancelled = true
      unsubscribe()
      if (hydrated) save()
    }
  }, [projectId])
}
