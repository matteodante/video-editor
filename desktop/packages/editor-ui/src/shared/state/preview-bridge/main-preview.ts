import type { HostBridge } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { hasActiveTimeRemap } from '@/shared/utils/media-utils'

type Layers = { items: readonly TimelineItem[]; keyframes: readonly unknown[] }
type Composition = Layers & { fps: number; durationInFrames: number }

export interface MainPreview {
  id: string
  first: number
  end: number
  toMain(frame: number): number
  toLocal(frame: number): number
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
  let best: MainPreview | null = null
  let bestScore = -1
  function visit(parent: Layers, parentFps: number, offset: number, scale: number, start: number, stop: number, score: number) {
    for (const clip of parent.items) {
      if (clip.type !== 'composition' || !clip.compositionId || path.has(clip.compositionId)) continue
      const child = compositions[clip.compositionId]
      if (!child || clip.speedCurve || hasActiveTimeRemap(clip, parent.keyframes)) continue
      const rate = (clip.speed ?? 1) * child.fps / parentFps
      if (!(rate > 0) || !Number.isFinite(rate)) continue
      // root = offset + local * scale. Apply trims before composing with the next layer.
      const at = offset + clip.from * scale
      const step = scale / rate
      const origin = at - (clip.sourceStart ?? 0) * step
      const first = Math.max(start, Math.ceil(at), Math.ceil(origin))
      const end = Math.min(stop, Math.ceil(at + clip.durationInFrames * scale), Math.ceil(origin + child.durationInFrames * step))
      if (end <= first) continue
      const priority = score + (entryIds.includes(clip.id) ? 2 : 0)
      if (clip.compositionId === id) {
        const rank = priority + Number(root.currentFrame >= first && root.currentFrame < end)
        if (rank <= bestScore) continue
        bestScore = rank
        best = {
          id, first, end,
          toMain: n => Math.max(first, Math.min(end - 1, Math.round(origin + n * step))),
          toLocal: n => Math.max(0, Math.min(child.durationInFrames - 1, Math.round((n - origin) / step))),
        }
      } else {
        path.add(clip.compositionId)
        visit(child, child.fps, origin, step, first, end, priority)
        path.delete(clip.compositionId)
      }
    }
  }
  visit(root, fps, 0, 1, 0, Infinity, 0)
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
