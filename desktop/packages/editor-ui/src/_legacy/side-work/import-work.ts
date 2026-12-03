import { createLogger } from '@/shared/logging/logger'
import type { Priority, SideWorkScheduler } from './scheduler'

const logger = createLogger('ImportSideWork')

export interface ImportWorkRunners<T> {
  filmstrip(clip: T, signal: AbortSignal): Promise<void>
  motionData(clip: T, signal: AbortSignal): Promise<void>
}

export interface ImportWorkOptions<T> {
  scheduler: SideWorkScheduler
  runners: ImportWorkRunners<T>
  isVideo(clip: T): boolean
  canStabilize(clip: T): boolean
  wantsFilmstrips(): boolean
  nameOf(clip: T): string
}

export interface ImportWork<T> {
  queue(clip: T): void
  idle(): Promise<void>
}

export function createImportWork<T>(options: ImportWorkOptions<T>): ImportWork<T> {
  const { scheduler, runners } = options
  let pendingClips = 0
  let order = 0
  const settled = new Set<Promise<unknown>>()

  const track = (promise: Promise<unknown>): Promise<unknown> => {
    const safe = promise.catch(() => {})
    settled.add(safe)
    void safe.then(() => settled.delete(safe))
    return safe
  }

  return {
    queue(clip) {
      if (!options.isVideo(clip)) return
      const first = pendingClips === 0
      const priority: Priority = first ? 'interactive' : 'import'
      const sequence = order++
      const label = options.nameOf(clip)
      const jobs: Promise<unknown>[] = []

      const submit = (
        kind: string,
        lane: 'decode' | 'motion',
        jobPriority: Priority,
        run: (signal: AbortSignal) => Promise<void>,
      ) => {
        jobs.push(
          scheduler
            .run(
              { lane, priority: jobPriority, order: sequence, label: `${kind}:${label}` },
              (ctx) => run(ctx.signal),
            )
            .catch((error: unknown) => {
              logger.warn(`${kind} of ${label} did not finish`, {
                error: error instanceof Error ? error.message : String(error),
              })
            }),
        )
      }

      if (options.wantsFilmstrips()) {
        submit('filmstrip', 'decode', priority, (signal) => runners.filmstrip(clip, signal))
      }
      if (options.canStabilize(clip)) {
        submit('motion-data', 'motion', priority, (signal) => runners.motionData(clip, signal))
      }

      if (jobs.length === 0) return
      pendingClips += 1
      track(
        Promise.all(jobs).finally(() => {
          pendingClips -= 1
        }),
      )
    },
    async idle() {
      while (settled.size > 0) await Promise.all([...settled])
    },
  }
}
