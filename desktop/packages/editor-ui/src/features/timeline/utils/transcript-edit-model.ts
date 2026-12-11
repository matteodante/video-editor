import type { TimelineItem } from '@/types/timeline'
import type { MediaTranscript, MediaTranscriptWord } from '@/types/storage'
import { transcriptPauses } from '@/shared/utils/native-transcript'
import { getItemSourceSpanSeconds, sourceSecondsToTimelineFrame } from './media-item-frames'
import { normalizeRanges, type SourceRange } from './source-range-intervals'

export interface TranscriptToken {
  key: string
  itemId: string
  mediaId: string
  text: string
  sourceStart: number
  sourceEnd: number
  startFrame: number
  endFrame: number
  /** Sentence number across the token list: a sentence ends after `.`, `?`, `!` or `…`, or where the clip changes. */
  sentenceIndex: number
}

export type TranscriptableItem = Extract<TimelineItem, { type: 'video' | 'audio' }> & {
  mediaId: string
}

export function isTranscriptableItem(item: TimelineItem | undefined): item is TranscriptableItem {
  return (
    !!item &&
    (item.type === 'video' || item.type === 'audio') &&
    item.isReversed !== true &&
    !item.speedCurve &&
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
        sentenceIndex: 0,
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

  const sorted = tokens.toSorted(
    (left, right) => left.startFrame - right.startFrame || left.sourceStart - right.sourceStart,
  )

  const seen = new Set<string>()
  const unique = sorted.filter((token) => {
    if (seen.has(token.key)) return false
    seen.add(token.key)
    return true
  })
  let sentence = 0
  unique.forEach((token, index) => {
    const prev = unique[index - 1]
    if (prev && (prev.itemId !== token.itemId || endsSentence(prev.text))) sentence += 1
    token.sentenceIndex = sentence
  })
  return unique
}

/** The engine's sentence rule (`ends_sentence`): a closing quote or bracket may follow the mark. */
function endsSentence(text: string): boolean {
  return /[.?!…。！？؟۔]["')\]»”’」』）】》〉]*$/.test(text.trim())
}

export function findActiveTokenIndex(
  tokens: readonly TranscriptToken[],
  currentFrame: number,
): number {
  return tokens.findIndex((token) =>
    token.endFrame > token.startFrame
      ? currentFrame >= token.startFrame && currentFrame < token.endFrame
      : currentFrame === token.startFrame,
  )
}

export function buildRemovalRangesByMediaId(
  selectedTokens: readonly TranscriptToken[],
): Record<string, SourceRange[]> {
  const rangesByMediaId: Record<string, SourceRange[]> = {}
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

/**
 * The engine's pauses of at least `minGapSeconds` in each item's transcript, inside the source span the item plays
 * (so the lead-in before the first word and the tail after the last count), merged per media. Source seconds.
 */
export async function collectTranscriptPauses(
  items: readonly TranscriptableItem[],
  transcriptsByMediaId: Readonly<Record<string, MediaTranscript | undefined>>,
  minGapSeconds: number,
  timelineFps: number,
): Promise<Record<string, SourceRange[]>> {
  const perItem = await Promise.all(
    items.map(async (item) => {
      const transcript = transcriptsByMediaId[item.mediaId]
      const span = getItemSourceSpanSeconds(item, timelineFps)
      if (!transcript || !span) return null
      return { mediaId: item.mediaId, pauses: await transcriptPauses(transcript, minGapSeconds, span) }
    }),
  )
  const byMedia: Record<string, SourceRange[]> = {}
  for (const entry of perItem) {
    if (!entry || entry.pauses.length === 0) continue
    byMedia[entry.mediaId] = normalizeRanges([...(byMedia[entry.mediaId] ?? []), ...entry.pauses])
  }
  return byMedia
}
