import type { TimelineItem } from '@/types/timeline'
import type { ExportableSequence } from '../deps/timeline-compositions'

export interface FrameWindow {
  start: number
  end: number
}

export interface ExportRange extends FrameWindow {
  duration: number
}

export interface SequenceRange {
  inPoint: number | null
  outPoint: number | null
}

export interface TimelineRangeInput {
  renderWholeProject: boolean
  inPoint: number | null
  outPoint: number | null
  timelineDurationFrames: number
}

export function getTimelineDurationFrames(
  items: ReadonlyArray<{ from: number; durationInFrames: number }>,
): number {
  if (items.length === 0) return 0
  return Math.max(...items.map((item) => item.from + item.durationInFrames))
}

export function findDominantVideoMediaId(items: TimelineItem[]): string | undefined {
  let mediaId: string | undefined
  let longestDuration = -1

  for (const item of items) {
    if (item.type !== 'video' || !item.mediaId) continue
    if (item.durationInFrames > longestDuration) {
      mediaId = item.mediaId
      longestDuration = item.durationInFrames
    }
  }

  return mediaId
}

export function hasInOutRange(inPoint: number | null, outPoint: number | null): boolean {
  return inPoint !== null && outPoint !== null && outPoint > inPoint
}

export function getExportRange(input: TimelineRangeInput): ExportRange {
  const { renderWholeProject, inPoint, outPoint, timelineDurationFrames } = input
  const usesInOutRange =
    !renderWholeProject && inPoint !== null && outPoint !== null && outPoint > inPoint

  if (!usesInOutRange) {
    return { start: 0, end: timelineDurationFrames, duration: timelineDurationFrames }
  }

  return { start: inPoint, end: outPoint, duration: outPoint - inPoint }
}

export function getQueueRange(
  seq: ExportableSequence,
  renderWholeProject: boolean,
): SequenceRange {
  const { inPoint, outPoint } = seq
  const usesInOutRange =
    !renderWholeProject && inPoint !== null && outPoint !== null && outPoint > inPoint

  return usesInOutRange ? { inPoint, outPoint } : { inPoint: null, outPoint: null }
}

export function getSegmentWindow(
  seq: ExportableSequence,
  renderWholeProject: boolean,
): FrameWindow {
  const range = getQueueRange(seq, renderWholeProject)

  return { start: range.inPoint ?? 0, end: range.outPoint ?? getTimelineDurationFrames(seq.items) }
}
