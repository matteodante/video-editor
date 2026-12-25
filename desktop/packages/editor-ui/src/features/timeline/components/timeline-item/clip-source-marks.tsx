import { memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import type { ClipSourceMark } from '@editor/host-bridge'
import { useEditorExtensions } from '@/extensions'
import { clipSourcePosition, type ClipTiming } from '@/studio/speed/position'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../../stores/items-store'

export interface ProjectedSourceMark {
  readonly startFrame: number
  readonly endFrame: number
  readonly label: string
  readonly leftRatio: number
  readonly rightRatio: number
}

function firstClipFrameMatching(
  loInit: number,
  hiInit: number,
  predicate: (clipFrame: number) => boolean,
): number {
  let lo = loInit
  let hi = hiInit
  while (lo < hi) {
    const mid = lo + ((hi - lo) >> 1)
    if (predicate(mid)) hi = mid
    else lo = mid + 1
  }
  return lo
}

export function projectSourceMarksToTimeline(
  item: TimelineItem,
  marks: readonly ClipSourceMark[],
  fps: number,
): ProjectedSourceMark[] {
  const duration = Math.floor(item.durationInFrames)
  if (duration <= 0 || marks.length === 0) return []
  const timing = item as ClipTiming
  const srcAt = (clipFrame: number) => clipSourcePosition(timing, clipFrame, fps).frame
  const reversed = timing.isReversed === true
  const firstSrc = srcAt(0)
  const lastSrc = srcAt(duration - 1)
  const projected: ProjectedSourceMark[] = []

  for (const mark of marks) {
    const startFrame = Math.floor(mark.startFrame)
    const endFrame = Math.ceil(mark.endFrame)
    if (!(endFrame > startFrame)) continue

    let firstClip: number
    let afterClip: number
    if (reversed) {
      if (firstSrc < startFrame || lastSrc >= endFrame) continue
      firstClip = firstClipFrameMatching(0, duration, (frame) => srcAt(frame) < endFrame)
      afterClip = firstClipFrameMatching(firstClip, duration, (frame) => srcAt(frame) < startFrame)
    } else {
      if (lastSrc < startFrame || firstSrc >= endFrame) continue
      firstClip = firstClipFrameMatching(0, duration, (frame) => srcAt(frame) >= startFrame)
      afterClip = firstClipFrameMatching(firstClip, duration, (frame) => srcAt(frame) >= endFrame)
    }

    if (afterClip <= firstClip) continue
    projected.push({
      startFrame,
      endFrame,
      label: mark.label,
      leftRatio: firstClip / duration,
      rightRatio: afterClip / duration,
    })
  }
  return projected
}

export const ClipSourceMarks = memo(function ClipSourceMarks({
  item,
  fps,
}: {
  readonly item: TimelineItem
  readonly fps: number
}) {
  const { i18n } = useTranslation()
  const clipSourceMarks = useEditorExtensions().clipSourceMarks
  // Subscribe to the latest item reference so extension fields (which TimelineItem's memo
  // comparator does not list) still update the edge strip immediately without rerendering thumbnails.
  const liveItem = useItemsStore(useCallback((s) => s.itemById[item.id], [item.id])) ?? item
  const segments = useMemo(() => {
    if (!clipSourceMarks) return []
    const raw = clipSourceMarks(liveItem)
    return raw.length > 0 ? projectSourceMarksToTimeline(liveItem, raw, fps) : []
    // Recompute localized mark labels when UI language switches.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [clipSourceMarks, liveItem, fps, i18n.language])

  if (segments.length === 0) return null

  return (
    <div className="absolute inset-x-0 bottom-0 h-1 z-10 pointer-events-none" data-testid="clip-source-marks">
      {segments.map((seg, index) => {
        const leftPct = Number((seg.leftRatio * 100).toFixed(4))
        const widthPct = Number(((seg.rightRatio - seg.leftRatio) * 100).toFixed(4))
        return (
          <div
            key={`${seg.startFrame}-${seg.endFrame}-${index}`}
            data-testid="clip-source-mark"
            data-tooltip={seg.label}
            data-tooltip-side="top"
            aria-label={seg.label}
            className="pointer-events-auto absolute inset-y-0 rounded-full bg-emerald-400/95 ring-1 ring-black/40"
            style={{
              left: `${leftPct}%`,
              width: `max(3px, ${widthPct}%)`,
            }}
          />
        )
      })}
    </div>
  )
})
