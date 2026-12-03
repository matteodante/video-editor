export interface PreviewPumpTraceEvent {
  ch: 'pump'
  f: number
  act: 'transition-overlay' | 'fast-scrub' | 'hide' | 'fallback-hide'
  shouldShow: boolean
  hasActive: boolean
  hold: boolean
  forceFast: boolean
  fallback: boolean
}

export interface PreviewRenderTraceEvent {
  ch: 'render'
  f: number
  id: string
  rev: boolean
  src: number
  hasDom: boolean
  useMb: boolean
}

export type PreviewTraceEvent = PreviewPumpTraceEvent | PreviewRenderTraceEvent

const MAX_EVENTS = 20000

let enabled = false
let events: PreviewTraceEvent[] = []

export function isPreviewTraceEnabled(): boolean {
  return enabled
}

export function startPreviewTrace(): void {
  events = []
  enabled = true
}

export function stopPreviewTrace(): void {
  enabled = false
}

export function clearPreviewTrace(): void {
  events = []
}

export function getPreviewTraceEvents(): readonly PreviewTraceEvent[] {
  return events
}

export function recordPumpTrace(event: Omit<PreviewPumpTraceEvent, 'ch'>): void {
  if (!enabled || events.length >= MAX_EVENTS) return
  events.push({ ch: 'pump', ...event })
}

export function recordRenderTrace(event: Omit<PreviewRenderTraceEvent, 'ch'>): void {
  if (!enabled || events.length >= MAX_EVENTS) return
  events.push({ ch: 'render', ...event })
}

export interface PreviewTraceWindow {
  startFrame: number
  cutPoint: number
  endFrame: number
  leftClipId?: string
  rightClipId?: string
}

export interface PreviewTraceHalfStats {
  pumpFrames: number
  compositedFrames: number
  gapFrames: number
  acts: Record<string, number>
}

export interface PreviewTraceAnalysis {
  window: PreviewTraceWindow
  windowFrames: number
  firstHalf: PreviewTraceHalfStats
  secondHalf: PreviewTraceHalfStats
  gapRanges: Array<{ from: number; to: number }>
  forceFastFlipped: boolean
  verdict: string
}

function compressRanges(frames: number[]): Array<{ from: number; to: number }> {
  const sorted = [...new Set(frames)].sort((a, b) => a - b)
  const ranges: Array<{ from: number; to: number }> = []
  for (const f of sorted) {
    const last = ranges[ranges.length - 1]
    if (last && f === last.to + 1) {
      last.to = f
    } else {
      ranges.push({ from: f, to: f })
    }
  }
  return ranges
}

function summarizeHalf(
  pump: PreviewPumpTraceEvent[],
  render: PreviewRenderTraceEvent[],
  from: number,
  to: number,
): PreviewTraceHalfStats {
  const inHalf = (f: number) => f >= from && f < to
  const pumpFrameSet = new Set<number>()
  const acts: Record<string, number> = {}
  for (const e of pump) {
    if (!inHalf(e.f)) continue
    pumpFrameSet.add(e.f)
    acts[e.act] = (acts[e.act] ?? 0) + 1
  }
  const compositedFrameSet = new Set<number>()
  for (const e of render) {
    if (inHalf(e.f)) compositedFrameSet.add(e.f)
  }
  let gapFrames = 0
  for (let f = from; f < to; f++) {
    if (!pumpFrameSet.has(f)) gapFrames++
  }
  return {
    pumpFrames: pumpFrameSet.size,
    compositedFrames: compositedFrameSet.size,
    gapFrames,
    acts,
  }
}

export function analyzePreviewTrace(
  events: readonly PreviewTraceEvent[],
  window: PreviewTraceWindow,
): PreviewTraceAnalysis {
  const pump = events.filter((e): e is PreviewPumpTraceEvent => e.ch === 'pump')
  const render = events.filter((e): e is PreviewRenderTraceEvent => e.ch === 'render')

  const firstHalf = summarizeHalf(pump, render, window.startFrame, window.cutPoint)
  const secondHalf = summarizeHalf(pump, render, window.cutPoint, window.endFrame)

  const pumpFrameSet = new Set(
    pump.filter((e) => e.f >= window.startFrame && e.f < window.endFrame).map((e) => e.f),
  )
  const gapFrames: number[] = []
  for (let f = window.startFrame; f < window.endFrame; f++) {
    if (!pumpFrameSet.has(f)) gapFrames.push(f)
  }
  const gapRanges = compressRanges(gapFrames)

  const forceFastValues = new Set(
    pump.filter((e) => e.f >= window.startFrame && e.f < window.endFrame).map((e) => e.forceFast),
  )
  const forceFastFlipped = forceFastValues.size > 1

  const verdict = buildVerdict(window, firstHalf, secondHalf, gapRanges, forceFastFlipped)

  return {
    window,
    windowFrames: window.endFrame - window.startFrame,
    firstHalf,
    secondHalf,
    gapRanges,
    forceFastFlipped,
    verdict,
  }
}

function buildVerdict(
  window: PreviewTraceWindow,
  firstHalf: PreviewTraceHalfStats,
  secondHalf: PreviewTraceHalfStats,
  gapRanges: Array<{ from: number; to: number }>,
  forceFastFlipped: boolean,
): string {
  const secondHalfFrames = window.endFrame - window.cutPoint
  const biggestGap = gapRanges.reduce((m, r) => Math.max(m, r.to - r.from + 1), 0)
  const secondHalfStarved =
    secondHalfFrames > 4 && secondHalf.compositedFrames * 3 < firstHalf.compositedFrames

  if (secondHalfStarved || biggestGap > secondHalfFrames / 2) {
    const cause = forceFastFlipped
      ? 'the continuous (fast-scrub) overlay dropped mid-window, switching to the buffered/Player path'
      : 'the transition compositing stopped'
    return `LIKELY BUG: second half barely renders (${secondHalf.compositedFrames} composited vs ${firstHalf.compositedFrames} in the first half; biggest stall ${biggestGap} frames) — ${cause}.`
  }
  if (forceFastFlipped) {
    return 'WARNING: forceFast changed within the window (overlay path switched mid-wipe); watch for a stall around the cut.'
  }
  return 'OK: transition composited consistently across both halves (no overlay path switch or large stall).'
}
