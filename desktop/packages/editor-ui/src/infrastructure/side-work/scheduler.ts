export type Lane = 'transcode' | 'decode' | 'cpu' | 'motion'
export type Priority = 'interactive' | 'import' | 'background'

const LANES: readonly Lane[] = ['transcode', 'decode', 'cpu', 'motion']
const RANK: Record<Priority, number> = { interactive: 0, import: 1, background: 2 }

export interface JobSpec {
  lane: Lane
  priority: Priority
  order?: number
  label?: string
  signal?: AbortSignal
}

export interface JobContext {
  signal: AbortSignal
  shouldYield: () => boolean
}

export interface LaneStats {
  width: number
  running: number
  queued: number
  runningByPriority: Record<Priority, number>
}

export class JobCancelledError extends Error {
  constructor(message = 'The side-work job was cancelled before it started') {
    super(message)
    this.name = 'AbortError'
  }
}

interface QueuedJob {
  id: number
  spec: JobSpec
  work: (context: JobContext) => Promise<unknown>
  resolve: (value: unknown) => void
  reject: (reason: unknown) => void
  controller: AbortController
  detach: () => void
}

interface RunningJob {
  id: number
  priority: Priority
}

export type WidthSource = number | (() => number)

export class SideWorkScheduler {
  private readonly widths = new Map<Lane, WidthSource>()
  private readonly queues = new Map<Lane, QueuedJob[]>(LANES.map((lane) => [lane, []]))
  private readonly running = new Map<Lane, RunningJob[]>(LANES.map((lane) => [lane, []]))
  private readonly holds = new Set<string>()
  private readonly listeners = new Set<() => void>()
  private nextId = 1
  private nextSequence = 1
  private readonly sequence = new WeakMap<QueuedJob, number>()

  constructor(widths: Partial<Record<Lane, WidthSource>> = {}) {
    for (const lane of LANES) this.widths.set(lane, widths[lane] ?? 1)
  }

  width(lane: Lane): number {
    const source = this.widths.get(lane) ?? 1
    const value = typeof source === 'function' ? source() : source
    return Number.isFinite(value) ? Math.max(1, Math.floor(value)) : 1
  }

  setWidth(lane: Lane, width: WidthSource): void {
    this.widths.set(lane, width)
    this.pump()
    this.notify()
  }

  hold(reason: string): () => void {
    this.holds.add(reason)
    this.notify()
    let released = false
    return () => {
      if (released) return
      released = true
      this.holds.delete(reason)
      this.pump()
      this.notify()
    }
  }

  setHeld(reason: string, held: boolean): void {
    if (held === this.holds.has(reason)) return
    if (held) this.holds.add(reason)
    else this.holds.delete(reason)
    if (!held) this.pump()
    this.notify()
  }

  isHeld(): boolean {
    return this.holds.size > 0
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  stats(): Record<Lane, LaneStats> {
    const result = {} as Record<Lane, LaneStats>
    for (const lane of LANES) {
      const running = this.running.get(lane) ?? []
      const byPriority: Record<Priority, number> = { interactive: 0, import: 0, background: 0 }
      for (const job of running) byPriority[job.priority] += 1
      result[lane] = {
        width: this.width(lane),
        running: running.length,
        queued: this.queues.get(lane)?.length ?? 0,
        runningByPriority: byPriority,
      }
    }
    return result
  }

  run<T>(spec: JobSpec, work: (context: JobContext) => Promise<T>): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      if (spec.signal?.aborted) {
        reject(new JobCancelledError())
        return
      }
      const controller = new AbortController()
      const job: QueuedJob = {
        id: this.nextId++,
        spec,
        work: work as (context: JobContext) => Promise<unknown>,
        resolve: resolve as (value: unknown) => void,
        reject,
        controller,
        detach: () => {},
      }
      this.sequence.set(job, this.nextSequence++)
      if (spec.signal) {
        const onAbort = () => {
          const queue = this.queues.get(spec.lane) ?? []
          const index = queue.indexOf(job)
          if (index === -1) {
            controller.abort(spec.signal?.reason)
            return
          }
          queue.splice(index, 1)
          job.detach()
          reject(new JobCancelledError())
          this.notify()
        }
        spec.signal.addEventListener('abort', onAbort, { once: true })
        job.detach = () => spec.signal?.removeEventListener('abort', onAbort)
      }
      const queue = this.queues.get(spec.lane)
      if (!queue) {
        reject(new Error(`Unknown side-work lane ${spec.lane}`))
        return
      }
      queue.push(job)
      queue.sort((a, b) => this.compare(a, b))
      this.pump()
      this.notify()
    })
  }

  private compare(a: QueuedJob, b: QueuedJob): number {
    const byPriority = RANK[a.spec.priority] - RANK[b.spec.priority]
    if (byPriority !== 0) return byPriority
    const byOrder = (a.spec.order ?? 0) - (b.spec.order ?? 0)
    if (byOrder !== 0) return byOrder
    return (this.sequence.get(a) ?? 0) - (this.sequence.get(b) ?? 0)
  }

  private moreUrgentWaiting(lane: Lane, priority: Priority): boolean {
    return (this.queues.get(lane) ?? []).some((job) => RANK[job.spec.priority] < RANK[priority])
  }

  private canStart(lane: Lane, priority: Priority): boolean {
    if (this.isHeld() && priority !== 'interactive') return false
    const running = this.running.get(lane) ?? []
    const rank = RANK[priority]
    const sameOrMoreUrgent = running.filter((job) => RANK[job.priority] <= rank).length
    return sameOrMoreUrgent < this.width(lane)
  }

  private pump(): void {
    for (const lane of LANES) {
      const queue = this.queues.get(lane) ?? []
      let progressed = true
      while (progressed) {
        progressed = false
        for (let i = 0; i < queue.length; i++) {
          const job = queue[i]
          if (job && this.canStart(lane, job.spec.priority)) {
            queue.splice(i, 1)
            this.start(lane, job)
            progressed = true
            break
          }
        }
      }
    }
  }

  private start(lane: Lane, job: QueuedJob): void {
    const running = this.running.get(lane) ?? []
    const entry: RunningJob = { id: job.id, priority: job.spec.priority }
    running.push(entry)
    const context: JobContext = {
      signal: job.controller.signal,
      shouldYield: () =>
        (this.isHeld() && job.spec.priority !== 'interactive') ||
        this.moreUrgentWaiting(lane, job.spec.priority),
    }
    this.notify()
    let promise: Promise<unknown>
    try {
      promise = Promise.resolve(job.work(context))
    } catch (error) {
      promise = Promise.reject(error)
    }
    promise
      .then(job.resolve, job.reject)
      .finally(() => {
        job.detach()
        const index = running.indexOf(entry)
        if (index !== -1) running.splice(index, 1)
        this.pump()
        this.notify()
      })
      .catch(() => {})
  }

  private notify(): void {
    for (const listener of [...this.listeners]) listener()
  }
}

export function cpuLaneWidth(cores: number, memoryGb: number, engineGb = 1.6): number {
  const byCores = Math.max(1, cores - 2)
  const byMemory = Math.max(1, Math.floor((memoryGb * 0.5) / engineGb))
  return Math.min(byCores, byMemory)
}

export function decodeLaneWidth(cores: number): number {
  return Math.max(2, Math.min(4, Math.floor(cores / 3)))
}

export function motionLaneWidth(totalMemoryGb: number): number {
  const byMemory = Number.isFinite(totalMemoryGb) ? Math.floor(totalMemoryGb / 8) : 1
  return Math.min(4, Math.max(1, byMemory))
}
