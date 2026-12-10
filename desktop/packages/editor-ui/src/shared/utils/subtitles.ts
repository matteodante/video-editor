export interface SubtitleCue {
  id: string
  startSeconds: number
  endSeconds: number
  text: string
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
