import type { SceneCaptionData } from '../captioning/types'

export interface TranscriptSegment {
  text: string
  start: number
  end: number
}

export interface BuildEmbeddingTextInput {
  caption: { text: string; timeSec: number }
  sceneData?: SceneCaptionData
  fileName?: string
  transcriptSegments?: TranscriptSegment[] | null
  colorPhrase?: string
}

const DEFAULT_TRANSCRIPT_RADIUS_SEC = 2

const TRANSCRIPT_MAX_CHARS = 220

export function sliceTranscript(
  segments: TranscriptSegment[] | null | undefined,
  timeSec: number,
  radiusSec: number = DEFAULT_TRANSCRIPT_RADIUS_SEC,
): string {
  if (!segments || segments.length === 0) return ''
  const from = timeSec - radiusSec
  const to = timeSec + radiusSec
  const chunks: string[] = []
  for (const segment of segments) {
    if (segment.end < from || segment.start > to) continue
    const text = segment.text.trim()
    if (text) chunks.push(text)
  }
  const joined = chunks.join(' ').replace(/\s+/g, ' ').trim()
  if (joined.length <= TRANSCRIPT_MAX_CHARS) return joined
  const clipped = joined.slice(0, TRANSCRIPT_MAX_CHARS)
  const lastSpace = clipped.lastIndexOf(' ')
  return lastSpace > TRANSCRIPT_MAX_CHARS * 0.6 ? clipped.slice(0, lastSpace) : clipped
}

export function buildEmbeddingText(input: BuildEmbeddingTextInput): string {
  const lines: string[] = []
  const caption = input.caption.text.trim()
  lines.push(`SCENE: ${caption}`)

  const shotType = input.sceneData?.shotType?.trim()
  if (shotType) lines.push(`SHOT: ${shotType}`)

  const timeOfDay = input.sceneData?.timeOfDay?.trim()
  if (timeOfDay) lines.push(`TIME: ${timeOfDay}`)

  const weather = input.sceneData?.weather?.trim()
  if (weather) lines.push(`WEATHER: ${weather}`)

  const speech = sliceTranscript(input.transcriptSegments, input.caption.timeSec)
  if (speech) lines.push(`SPEECH: ${speech}`)

  const colors = input.colorPhrase?.trim()
  if (colors) lines.push(`COLORS: ${colors}`)

  return lines.join('\n')
}
