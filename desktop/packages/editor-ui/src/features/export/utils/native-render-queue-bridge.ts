import type { ExportBridge } from '@editor/host-bridge'
import type { ExportAlphaMode } from './alpha-delivery'

export interface NativeRenderQueueJobSpec {
  readonly name: string
  readonly projectId?: string
  readonly projectJson: string
  readonly mediaFiles: Record<string, string>
  readonly outPath: string
  readonly codec: string
  readonly audioCodec: string
  readonly alphaMode?: ExportAlphaMode
  readonly hdr?: 'pq' | 'hlg'
  readonly width?: number
  readonly height?: number
  readonly bitsPerPixel?: number
  readonly bitRate?: number
  readonly audioBitRate?: number
  readonly fromFrame?: number
  readonly toFrame?: number
  readonly overwrite?: boolean
}

export interface NativeRenderQueueJob {
  readonly id: string
  readonly name: string
  readonly projectId?: string | null
  readonly outPath: string
  readonly codec: string
  readonly audioCodec: string
  readonly alphaMode: string
  readonly hdr?: string | null
  readonly width?: number | null
  readonly height?: number | null
  readonly fromFrame?: number | null
  readonly toFrame?: number | null
  readonly status: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled' | string
  readonly doneFrames: number
  readonly totalFrames: number
  readonly progress: number
  readonly fps: number
  readonly elapsedMs: number
  readonly etaMs?: number | null
  readonly bytes: number
  readonly error?: string | null
  readonly createdAtMs: number
  readonly startedAtMs?: number | null
  readonly finishedAtMs?: number | null
}

export interface NativeRenderQueueSnapshot {
  readonly version: number
  readonly paused: boolean
  readonly activeJobId?: string | null
  readonly jobs: readonly NativeRenderQueueJob[]
}

export interface NativeRenderQueueBridge {
  snapshot(): Promise<NativeRenderQueueSnapshot>
  enqueue(spec: NativeRenderQueueJobSpec): Promise<NativeRenderQueueJob>
  remove(jobId: string): Promise<boolean>
  reorder(jobId: string, newIndex: number): Promise<boolean>
  moveJob(jobId: string, delta: number): Promise<boolean>
  setPaused(paused: boolean): Promise<void>
  cancel(jobId: string): Promise<boolean>
  retry(jobId: string): Promise<boolean>
  clearCompleted(): Promise<number>
  clearAll(): Promise<number>
  subscribe?(listener: (snapshot: NativeRenderQueueSnapshot) => void): () => void
}

interface ExportBridgeWithRenderQueue extends ExportBridge {
  readonly renderQueue?: NativeRenderQueueBridge
}

let testBridgeOverride: NativeRenderQueueBridge | null | undefined

export function setNativeRenderQueueBridgeForTests(
  bridge: NativeRenderQueueBridge | null | undefined,
): void {
  testBridgeOverride = bridge
}

export function getNativeRenderQueueBridge(): NativeRenderQueueBridge | null {
  if (testBridgeOverride !== undefined) {
    return testBridgeOverride
  }
  if (typeof window === 'undefined') {
    return null
  }
  const exportBridge = window.editorHost?.export as ExportBridgeWithRenderQueue | undefined
  return exportBridge?.renderQueue ?? null
}
