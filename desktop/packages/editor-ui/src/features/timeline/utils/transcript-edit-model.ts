import type { TimelineItem } from '@/types/timeline'
import type { MediaTranscript, MediaTranscriptWord } from '@/types/storage'
import { getItemSourceSpanSeconds, sourceSecondsToTimelineFrame } from './media-item-frames'
import type { RemoveSilenceRange } from '../stores/actions/edit/range-removal-actions'

export interface TranscriptToken {
  key: string
  itemId: string
  mediaId: string
  text: string
  sourceStart: number
  sourceEnd: number
  startFrame: number
  endFrame: number
}

export type TranscriptableItem = Extract<TimelineItem, { type: 'video' | 'audio' }> & {
  mediaId: string
}

export function isTranscriptableItem(item: TimelineItem | undefined): item is TranscriptableItem {
  return (
    !!item &&
    (item.type === 'video' || item.type === 'audio') &&
    item.isReversed !== true &&
    !!item.mediaId
  )
}

function collectWords(transcript: MediaTranscript): MediaTranscriptWord[] {
  return transcript.segments
    .flatMap((segment) => segment.words ?? [])
    .filter((word) => word.end > word.start && word.text.trim().length > 0)
    .toSorted((left, right) => left.start - right.start)
}

export function buildTranscriptTokens(
  items: readonly TimelineItem[],
  transcriptsByMediaId: Readonly<Record<string, MediaTranscript | undefined>>,
  timelineFps: number,
): TranscriptToken[] {
  const tokens: TranscriptToken[] = []
  const acceptedRangesByMedia = new Map<string, Array<{ from: number; to: number }>>()

  const ordered = [...items].sort((a, b) => Number(a.type !== 'video') - Number(b.type !== 'video'))

  for (const item of ordered) {
    if (!isTranscriptableItem(item)) continue
    const transcript = transcriptsByMediaId[item.mediaId]
    if (!transcript) continue
    const span = getItemSourceSpanSeconds(item, timelineFps)
    if (!span) continue

    const from = item.from
    const to = item.from + item.durationInFrames
    const accepted = acceptedRangesByMedia.get(item.mediaId) ?? []
    if (accepted.some((other) => other.from < to && from < other.to)) continue
    accepted.push({ from, to })
    acceptedRangesByMedia.set(item.mediaId, accepted)

    const words = collectWords(transcript)
    words.forEach((word, index) => {
      if (word.end <= span.start || word.start >= span.end) return

      const clampedStart = Math.max(word.start, span.start)
      const clampedEnd = Math.min(word.end, span.end)
      tokens.push({
        key: `${item.id}:${index}`,
        itemId: item.id,
        mediaId: item.mediaId,
        text: word.text.trim(),
        sourceStart: clampedStart,
        sourceEnd: clampedEnd,
        startFrame: sourceSecondsToTimelineFrame(item, clampedStart, timelineFps),
        endFrame: sourceSecondsToTimelineFrame(item, clampedEnd, timelineFps),
      })
    })
  }

  const sorted = tokens.toSorted((left, right) => left.startFrame - right.startFrame)

  const seen = new Set<string>()
  return sorted.filter((token) => {
    const signature = `${token.startFrame}:${token.endFrame}:${token.text}`
    if (seen.has(signature)) return false
    seen.add(signature)
    return true
  })
}

export function findActiveTokenIndex(
  tokens: readonly TranscriptToken[],
  currentFrame: number,
): number {
  return tokens.findIndex(
    (token) => currentFrame >= token.startFrame && currentFrame < token.endFrame,
  )
}

export function buildRemovalRangesByMediaId(
  selectedTokens: readonly TranscriptToken[],
): Record<string, RemoveSilenceRange[]> {
  const rangesByMediaId: Record<string, RemoveSilenceRange[]> = {}
  let runItemId: string | null = null
  let runStart = 0
  let runEnd = 0
  let runMediaId = ''

  const flush = () => {
    if (runItemId === null) return
    const list = rangesByMediaId[runMediaId] ?? (rangesByMediaId[runMediaId] = [])
    list.push({ start: runStart, end: runEnd })
    runItemId = null
  }

  for (const token of selectedTokens) {
    if (token.itemId === runItemId) {
      runEnd = Math.max(runEnd, token.sourceEnd)
      continue
    }
    flush()
    runItemId = token.itemId
    runMediaId = token.mediaId
    runStart = token.sourceStart
    runEnd = token.sourceEnd
  }
  flush()

  return rangesByMediaId
}

export function getSelectedTokenSlice(
  tokens: readonly TranscriptToken[],
  anchorIndex: number,
  focusIndex: number,
): TranscriptToken[] {
  if (anchorIndex < 0 || focusIndex < 0) return []
  const lo = Math.min(anchorIndex, focusIndex)
  const hi = Math.max(anchorIndex, focusIndex)
  return tokens.slice(lo, hi + 1)
}
