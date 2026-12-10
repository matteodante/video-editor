export interface SubtitleCue {
  id: string
  startSeconds: number
  endSeconds: number
  text: string
}

/** SRT text for the export's sidecar file, which needs a string rather than a saved file. */
export function serializeSrt(cues: readonly SubtitleCue[]): string {
  return normalizeCuesForExport(cues)
    .map((cue, index) =>
      [
        String(index + 1),
        `${formatSrtTimestamp(cue.startSeconds)} --> ${formatSrtTimestamp(cue.endSeconds)}`,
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

function normalizeCuesForExport(cues: readonly SubtitleCue[]): SubtitleCue[] {
  return cues
    .filter((cue) => cue.text.trim().length > 0 && cue.endSeconds > cue.startSeconds)
    .map((cue) => ({ ...cue, text: cue.text.trim() }))
    .sort((a, b) => a.startSeconds - b.startSeconds)
}

function pad2(value: number): string {
  return String(value).padStart(2, '0')
}
