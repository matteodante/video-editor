export interface SubtitleCue {
  id: string
  startSeconds: number
  endSeconds: number
  text: string
}

export interface SubtitleCueFragment {
  readonly start: number
  readonly end: number
  readonly text: string
  readonly trackId: string
  readonly itemId: string
  readonly itemStart: number
  readonly itemEnd: number
  /** Stable key identifying fragments from the same split cue, or null when non-coalesceable. */
  readonly mergeKey: string | null
}

/**
 * Sorts collected subtitle/caption fragments by timeline start and coalesces seamless split
 * fragments belonging to the same original cue on the same track across touching split items.
 * Distinct cues on different tracks, overlapping cues, or unrelated repeats stay separate.
 */
export function coalesceSplitSubtitleCues(
  fragments: readonly SubtitleCueFragment[],
): Array<{ start: number; end: number; text: string }> {
  const sorted = [...fragments].sort(
    (a, b) => a.start - b.start || a.end - b.end || a.trackId.localeCompare(b.trackId),
  )
  interface ActiveCue {
    start: number
    end: number
    text: string
    itemId: string
    itemEnd: number
  }
  const merged: ActiveCue[] = []
  const lastByKey = new Map<string, ActiveCue>()
  const seamToleranceSeconds = 0.005

  for (const frag of sorted) {
    const key = frag.mergeKey !== null ? `${frag.trackId}\0${frag.mergeKey}` : null
    const prev = key !== null ? lastByKey.get(key) : undefined
    if (
      prev &&
      prev.itemId !== frag.itemId &&
      Math.abs(frag.start - prev.end) <= seamToleranceSeconds &&
      Math.abs(frag.itemStart - prev.itemEnd) <= seamToleranceSeconds &&
      prev.text.trim() === frag.text.trim()
    ) {
      prev.end = Math.max(prev.end, frag.end)
      prev.itemId = frag.itemId
      prev.itemEnd = frag.itemEnd
    } else {
      const entry: ActiveCue = {
        start: frag.start,
        end: frag.end,
        text: frag.text,
        itemId: frag.itemId,
        itemEnd: frag.itemEnd,
      }
      merged.push(entry)
      if (key !== null) lastByKey.set(key, entry)
    }
  }

  return merged.map(({ start, end, text }) => ({ start, end, text }))
}

/**
 * SRT text for a subtitle file an export writes where no engine runs (a browser download, an export shell that
 * takes the text); the desktop app writes it with the engine's writer.
 */
export function serializeSrt(cues: readonly { start: number; end: number; text: string }[]): string {
  return normalizeCuesForExport(cues)
    .map((cue, index) =>
      [
        String(index + 1),
        `${formatSrtTimestamp(cue.start)} --> ${formatSrtTimestamp(cue.end)}`,
        cue.text,
      ].join('\n'),
    )
    .join('\n\n')
}

function formatSrtTimestamp(seconds: number): string {
  const totalMs = Math.max(0, Math.round(seconds * 1000))
  const ms = totalMs % 1000
  const totalSeconds = Math.floor(totalMs / 1000)
  const s = totalSeconds % 60
  const totalMinutes = Math.floor(totalSeconds / 60)
  const m = totalMinutes % 60
  const h = Math.floor(totalMinutes / 60)
  return `${pad2(h)}:${pad2(m)}:${pad2(s)},${String(ms).padStart(3, '0')}`
}

function normalizeCuesForExport(
  cues: readonly { start: number; end: number; text: string }[],
): { start: number; end: number; text: string }[] {
  return cues
    .filter((cue) => cue.text.trim().length > 0 && cue.end > cue.start)
    .map((cue) => ({ ...cue, text: cue.text.trim() }))
    .sort((a, b) => a.start - b.start)
}

function pad2(value: number): string {
  return String(value).padStart(2, '0')
}
