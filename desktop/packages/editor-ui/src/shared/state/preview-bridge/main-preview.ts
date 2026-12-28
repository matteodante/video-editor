import type { HostBridge } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { hasActiveTimeRemap } from '@/shared/utils/media-utils'

type LayerTrack = { id: string; visible?: boolean; parentTrackId?: string }
type Layers = {
  items: readonly TimelineItem[]
  keyframes: readonly unknown[]
  tracks?: readonly LayerTrack[]
}
type Composition = Layers & { fps: number; durationInFrames: number }

export interface MainPreview {
  id: string
  first: number
  end: number
  toMain(frame: number): number
  toLocal(frame: number): number
}

interface Rate {
  num: number
  den: number
}

interface CompositionStep {
  from: number
  durationInFrames: number
  sourceStart: number
  remainderNum: number
  remainderDen: number
  speed: number
  parentRate: Rate
  innerRate: Rate
  childDuration: number
}

const KNOWN_RATES: readonly (readonly [number, number])[] = [
  [24000, 1001],
  [24, 1],
  [25, 1],
  [30000, 1001],
  [30, 1],
  [50, 1],
  [60000, 1001],
  [60, 1],
  [120, 1],
  [240, 1],
  [48000, 1001],
  [120000, 1001],
]

const NAMED_RATES: readonly (readonly [number, number, number])[] = [
  [23.976, 24000, 1001],
  [29.97, 30000, 1001],
  [47.952, 48000, 1001],
  [59.94, 60000, 1001],
  [119.88, 120000, 1001],
]

/** Matches `editor_core::time::to_rate`. */
function toRate(value: number): Rate {
  const fps = Number.isFinite(value) && value > 0 ? value : 30
  for (const [num, den] of KNOWN_RATES) {
    const exact = num / den
    if (Math.abs(fps - exact) <= 1e-12 * exact) return { num, den }
  }
  for (const [name, num, den] of NAMED_RATES) {
    if (fps === name) return { num, den }
  }
  return { num: Math.round(fps * 1e6), den: 1_000_000 }
}

/** Matches `editor_core::timeline::precomp::natural_frame` / `composition_frame`. */
function evalStepUnchecked(step: CompositionStep, parentFrame: number): number {
  const relative = parentFrame - step.from
  const sameRate =
    step.speed === 1 &&
    step.parentRate.num * step.innerRate.den === step.innerRate.num * step.parentRate.den
  if (step.remainderNum === 0) {
    if (sameRate) return step.sourceStart + relative
    const scaled =
      (relative * step.speed * step.innerRate.num * step.parentRate.den) /
      (step.innerRate.den * step.parentRate.num)
    return step.sourceStart + (scaled < 0 ? -Math.floor(-scaled) : Math.floor(scaled))
  }
  const scaled =
    (relative * step.speed * step.innerRate.num * step.parentRate.den) /
    (step.innerRate.den * step.parentRate.num)
  return Math.floor(step.sourceStart + step.remainderNum / step.remainderDen + scaled)
}

function chainToLocalUnchecked(steps: readonly CompositionStep[], mainFrame: number): number {
  let frame = mainFrame
  for (const step of steps) {
    frame = evalStepUnchecked(step, frame)
  }
  return frame
}

function firstParentFrameAtLeast(
  step: CompositionStep,
  minParent: number,
  maxParentExclusive: number,
  targetLocal: number,
): number {
  let lo = minParent
  let hi = maxParentExclusive
  while (lo < hi) {
    const mid = lo + ((hi - lo) >> 1)
    if (evalStepUnchecked(step, mid) >= targetLocal) {
      hi = mid
    } else {
      lo = mid + 1
    }
  }
  return lo
}

function computeRootInterval(steps: readonly CompositionStep[]): { first: number; end: number } | null {
  if (steps.length === 0) return null
  const leaf = steps[steps.length - 1]!
  let lo = 0
  let hi = leaf.childDuration
  for (let i = steps.length - 1; i >= 0; i--) {
    const step = steps[i]!
    const clipStart = Math.max(0, Math.round(step.from))
    const clipEnd = Math.max(clipStart, Math.round(step.from + step.durationInFrames))
    if (clipEnd <= clipStart || hi <= lo) return null
    const nextLo = firstParentFrameAtLeast(step, clipStart, clipEnd, lo)
    const nextHi = firstParentFrameAtLeast(step, clipStart, clipEnd, hi)
    if (nextHi <= nextLo) return null
    lo = nextLo
    hi = nextHi
  }
  return { first: lo, end: hi }
}

function isClipHiddenOrDisabled(
  clip: TimelineItem,
  trackById: ReadonlyMap<string, LayerTrack>,
): boolean {
  if (clip.enabled === false) return true
  if ((clip as TimelineItem & { disabled?: boolean }).disabled === true) return true
  let trackId: string | undefined = clip.trackId
  const seen = new Set<string>()
  while (trackId && !seen.has(trackId)) {
    seen.add(trackId)
    const track = trackById.get(trackId)
    if (!track) return false
    if (track.visible === false) return true
    trackId = track.parentTrackId
  }
  return false
}

/** Follow a particular use of a nested clip. All intervals are half-open in root frames. */
export function mainPreviewFor(
  id: string,
  root: Layers & { currentFrame: number },
  fps: number,
  compositions: Record<string, Composition | undefined>,
  entryIds: readonly string[],
): MainPreview | null {
  if (!(fps > 0)) return null
  const path = new Set<string>()
  const steps: CompositionStep[] = []
  let best: MainPreview | null = null
  let bestScore = -1

  function visit(parent: Layers, parentFps: number, score: number) {
    const trackById = new Map<string, LayerTrack>()
    for (const track of parent.tracks ?? []) {
      trackById.set(track.id, track)
    }
    const parentRate = toRate(parentFps)

    for (const clip of parent.items) {
      if (clip.type !== 'composition' || !clip.compositionId || path.has(clip.compositionId)) continue
      if (isClipHiddenOrDisabled(clip, trackById)) continue
      const child = compositions[clip.compositionId]
      if (!child || clip.speedCurve || hasActiveTimeRemap(clip, parent.keyframes)) continue
      const speed = clip.speed ?? 1
      const innerFps =
        typeof clip.sourceFps === 'number' && Number.isFinite(clip.sourceFps) && clip.sourceFps > 0
          ? clip.sourceFps
          : child.fps
      if (!(speed > 0) || !Number.isFinite(speed) || !(innerFps > 0) || !Number.isFinite(innerFps)) {
        continue
      }
      const rem = clip.sourceFrameOffset
      const hasRem = Boolean(rem && Number.isFinite(rem.num) && Number.isFinite(rem.den) && rem.den > 0)
      const step: CompositionStep = {
        from: clip.from,
        durationInFrames: clip.durationInFrames,
        sourceStart: clip.sourceStart ?? 0,
        remainderNum: hasRem ? rem!.num : 0,
        remainderDen: hasRem ? rem!.den : 1,
        speed,
        parentRate,
        innerRate: toRate(innerFps),
        childDuration: child.durationInFrames,
      }
      steps.push(step)
      const interval = computeRootInterval(steps)
      if (interval) {
        const priority = score + (entryIds.includes(clip.id) ? 2 : 0)
        if (clip.compositionId === id) {
          const { first, end } = interval
          const rank = priority + Number(root.currentFrame >= first && root.currentFrame < end)
          if (rank > bestScore) {
            bestScore = rank
            const chain = [...steps]
            const maxLocal = Math.max(0, child.durationInFrames - 1)
            const toLocal = (mainFrame: number): number => {
              const clamped = Math.max(first, Math.min(end - 1, Math.round(mainFrame)))
              const mapped = chainToLocalUnchecked(chain, clamped)
              return Math.max(0, Math.min(maxLocal, mapped))
            }
            const toMain = (localFrame: number): number => {
              const target = Math.max(0, Math.min(maxLocal, Math.round(localFrame)))
              if (target <= toLocal(first)) return first
              if (target >= toLocal(end - 1)) return end - 1
              let lo = first
              let hi = end - 1
              while (lo < hi) {
                const mid = lo + ((hi - lo) >> 1)
                if (toLocal(mid) >= target) hi = mid
                else lo = mid + 1
              }
              return toLocal(lo) > target && lo > first ? lo - 1 : lo
            }
            best = { id, first, end, toMain, toLocal }
          }
        } else {
          path.add(clip.compositionId)
          visit(child, child.fps, priority)
          path.delete(clip.compositionId)
        }
      }
      steps.pop()
    }
  }
  visit(root, fps, 0)
  return best
}

/** The engine, audio and external display all play the same root stream. */
export function mainPreviewPlayback(playback: HostBridge['playback'], view: MainPreview): HostBridge['playback'] {
  return {
    seek: n => playback.seek(view.toMain(n)),
    stop: () => playback.stop(),
    play: (from, options) => playback.play(view.toMain(from), { ...options, end: view.end }),
    // Reverse shuttle uses the existing local seek loop, bounded by the in point of this use.
  }
}
