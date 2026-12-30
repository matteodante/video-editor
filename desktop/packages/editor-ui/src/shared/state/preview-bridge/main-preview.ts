import type { HostBridge } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import {
  addFractions, exactSpeed, floorFraction, fraction, multiplyFractions, rateRatio, toRate,
  type Fraction, type Rate,
} from '@/studio/time'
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

interface CompositionStep {
  from: number
  durationInFrames: number
  sourceStart: number
  fractional?: { remainder: Fraction; advance: Fraction }
  speed: number
  parentRate: Rate
  innerRate: Rate
  childDuration: number
}

function compositionStep(
  clip: TimelineItem,
  parentFps: number,
  child: Pick<Composition, 'fps' | 'durationInFrames'>,
  keyframes: Parameters<typeof hasActiveTimeRemap>[1],
): CompositionStep | null {
  if (clip.speedCurve || hasActiveTimeRemap(clip, keyframes)) return null
  const speed = clip.speed ?? 1
  const innerFps = clip.sourceFps && clip.sourceFps > 0 && Number.isFinite(clip.sourceFps)
    ? clip.sourceFps
    : child.fps
  if (![speed, parentFps, innerFps].every(n => Number.isFinite(n) && n > 0)) return null
  const parentRate = toRate(parentFps)
  const innerRate = toRate(innerFps)
  const rem = clip.sourceFrameOffset
  const fractional = rem && Number.isSafeInteger(rem.num) && Number.isSafeInteger(rem.den) && rem.den > 0
    ? {
        remainder: fraction(rem.num, rem.den),
        advance: multiplyFractions(exactSpeed(speed), rateRatio(innerRate, parentRate)),
      }
    : undefined
  return {
    from: clip.from,
    durationInFrames: clip.durationInFrames,
    sourceStart: clip.sourceStart ?? 0,
    fractional,
    speed,
    parentRate,
    innerRate,
    childDuration: child.durationInFrames,
  }
}

/** Matches `editor_core::timeline::precomp::natural_frame` / `composition_frame`. */
function evalStepUnchecked(step: CompositionStep, parentFrame: number): number {
  const relative = parentFrame - step.from
  const sameRate =
    step.speed === 1 &&
    step.parentRate.num * step.innerRate.den === step.innerRate.num * step.parentRate.den
  if (!step.fractional) {
    if (sameRate) return step.sourceStart + relative
    const scaled =
      (relative * step.speed * step.innerRate.num * step.parentRate.den) /
      (step.innerRate.den * step.parentRate.num)
    return step.sourceStart + (scaled < 0 ? -Math.floor(-scaled) : Math.floor(scaled))
  }
  const { remainder, advance } = step.fractional
  const offset = addFractions(remainder, multiplyFractions(advance, fraction(relative)))
  return step.sourceStart + Number(floorFraction(offset))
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

function frameMap(
  id: string,
  steps: readonly CompositionStep[],
  { first, end }: { first: number; end: number },
): MainPreview {
  const chain = [...steps]
  const maxLocal = Math.max(0, chain[chain.length - 1]!.childDuration - 1)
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
  return { id, first, end, toMain, toLocal }
}

/** Navigation follows the chosen instance even if its track is hidden or audio-only. */
export function compositionFrameMap(
  clip: TimelineItem,
  parentFps: number,
  child: Pick<Composition, 'fps' | 'durationInFrames'>,
  keyframes: Parameters<typeof hasActiveTimeRemap>[1],
): MainPreview | null {
  if (!clip.compositionId) return null
  const step = compositionStep(clip, parentFps, child, keyframes)
  if (!step) return null
  const interval = computeRootInterval([step])
  return interval ? frameMap(clip.compositionId, [step], interval) : null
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

    for (const clip of parent.items) {
      if (clip.type !== 'composition' || !clip.compositionId || path.has(clip.compositionId)) continue
      if (isClipHiddenOrDisabled(clip, trackById)) continue
      const child = compositions[clip.compositionId]
      if (!child) continue
      const step = compositionStep(clip, parentFps, child, parent.keyframes)
      if (!step) continue
      steps.push(step)
      const interval = computeRootInterval(steps)
      if (interval) {
        const priority = score + (entryIds.includes(clip.id) ? 2 : 0)
        if (clip.compositionId === id) {
          const { first, end } = interval
          const rank = priority + Number(root.currentFrame >= first && root.currentFrame < end)
          if (rank > bestScore) {
            bestScore = rank
            best = frameMap(id, steps, interval)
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
