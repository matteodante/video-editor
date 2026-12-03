const WARMUP_FRAMES = 2

const MIN_GAPS_FOR_RATE = 4

const EMA_ALPHA = 0.2

export class RenderProgress {
  private frames = 0
  private readonly gaps: number[] = []
  private emaFrameMs: number | null = null
  private lastTickMs: number | null = null

  constructor(
    private readonly totalSeconds: number,
    private readonly fallbackFps: number,
  ) {}

  tick(nowMs: number, gapSeconds: number | null): void {
    this.frames++
    if (gapSeconds !== null && gapSeconds > 0) {
      this.gaps.push(gapSeconds)
    }

    const previous = this.lastTickMs
    this.lastTickMs = nowMs
    if (previous === null || this.frames <= WARMUP_FRAMES) {
      return
    }

    const elapsed = nowMs - previous
    this.emaFrameMs =
      this.emaFrameMs === null ? elapsed : EMA_ALPHA * elapsed + (1 - EMA_ALPHA) * this.emaFrameMs
  }

  get estimatedTotalFrames(): number {
    const fps = this.gaps.length >= MIN_GAPS_FOR_RATE ? 1 / medianOf(this.gaps) : this.fallbackFps
    const estimate = Number.isFinite(fps) && fps > 0 ? Math.round(this.totalSeconds * fps) : 0
    return Math.max(this.frames, estimate, 1)
  }

  get fraction(): number {
    return Math.min(1, this.frames / this.estimatedTotalFrames)
  }

  get etaSeconds(): number | null {
    if (this.emaFrameMs === null) return null
    const remaining = this.estimatedTotalFrames - this.frames
    if (remaining <= 0) return 0
    return (this.emaFrameMs * remaining) / 1000
  }
}

function medianOf(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b)
  const mid = sorted.length >> 1
  return sorted.length % 2 === 0 ? (sorted[mid - 1]! + sorted[mid]!) / 2 : sorted[mid]!
}
