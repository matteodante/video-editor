import { frameToSeconds, rateValue, secondsToFrame, toRate } from '@/studio/time'

interface TimeComponents {
  hours: number
  minutes: number
  seconds: number
}

interface TimecodeFields extends TimeComponents {
  frames: number
}

function decomposeSeconds(totalSeconds: number): TimeComponents {
  return {
    hours: Math.floor(totalSeconds / 3600),
    minutes: Math.floor((totalSeconds % 3600) / 60),
    seconds: Math.floor(totalSeconds % 60),
  }
}

function validateFps(fps: number): void {
  if (fps <= 0) {
    throw new Error(`Invalid FPS: ${fps}. FPS must be a positive number.`)
  }
}

function nominalRate(fps: number): number {
  validateFps(fps)
  return Math.max(1, Math.round(rateValue(toRate(fps))))
}

function decomposeFrame(frame: number, nominal: number): TimecodeFields {
  const safeFrame = Math.max(0, Math.round(frame))
  const totalSeconds = Math.floor(safeFrame / nominal)
  return {
    ...decomposeSeconds(totalSeconds),
    frames: Math.floor(safeFrame % nominal),
  }
}

export function formatTimecode(frame: number, fps: number): string {
  const { hours, minutes, seconds, frames } = decomposeFrame(frame, nominalRate(fps))

  return `${pad(hours)}:${pad(minutes)}:${pad(seconds)}:${pad(frames)}`
}

export function formatTimecodeCompact(frame: number, fps: number): string {
  const { hours, minutes, seconds, frames } = decomposeFrame(frame, nominalRate(fps))

  if (hours > 0) {
    return `${pad(hours)}:${pad(minutes)}:${pad(seconds)}:${pad(frames)}`
  }
  return `${pad(minutes)}:${pad(seconds)}:${pad(frames)}`
}

/**
 * The frame of a time as the functions above write it: `1:15` and `00:01.15` are one second and 15
 * frames. Null when the text has no `:` or is not a time.
 */
export function parseTimecode(text: string, fps: number): number | null {
  const fields = text.trim().split(/[:;.]/)
  if (!text.includes(':') || fields.length > 4 || !fields.every((field) => /^\d+$/.test(field))) {
    return null
  }
  const nominal = nominalRate(fps)
  const [frames = 0, seconds = 0, minutes = 0, hours = 0] = fields.map(Number).toReversed()
  return ((hours * 60 + minutes) * 60 + seconds) * nominal + frames
}

/**
 * Parses user input for "Go to time": accepts a raw non-negative frame number (`42`),
 * `mm:ss:ff`, `hh:mm:ss:ff`, `mm:ss.ff`, or `ss.ff`, and clamps the result to `[0, maxFrame]`.
 */
export function parseGoToTimeInput(text: string, fps: number, maxFrame: number): number | null {
  const trimmed = text.trim()
  if (!trimmed) return null
  const upperBound = Math.max(0, Math.floor(maxFrame))

  if (/^\d+$/.test(trimmed)) {
    const frame = Number(trimmed)
    return Number.isSafeInteger(frame) ? Math.min(upperBound, Math.max(0, frame)) : null
  }

  const parsedTimecode = parseTimecode(trimmed, fps)
  if (parsedTimecode !== null) {
    return Math.min(upperBound, Math.max(0, parsedTimecode))
  }

  const fields = trimmed.split(/[:;.]/)
  if (fields.length >= 2 && fields.length <= 4 && fields.every((field) => /^\d+$/.test(field))) {
    const nominal = nominalRate(fps)
    const [frames = 0, seconds = 0, minutes = 0, hours = 0] = fields.map(Number).toReversed()
    const total = ((hours * 60 + minutes) * 60 + seconds) * nominal + frames
    return Math.min(upperBound, Math.max(0, total))
  }

  return null
}

export function formatSignedFrameDelta(frameDelta: number, fps: number): string {
  const parts = formatTimecode(Math.abs(frameDelta), fps).split(':')
  while (parts.length > 2 && parts[0] === '00') {
    parts.shift()
  }

  return `${frameDelta > 0 ? '+' : '-'}${parts.join(':')}`
}

export function secondsToFrames(seconds: number, fps: number): number {
  validateFps(fps)
  return secondsToFrame(toRate(fps), seconds)
}

export function framesToSeconds(frames: number, fps: number): number {
  validateFps(fps)
  return frameToSeconds(toRate(fps), frames)
}

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '0s'
  const total = Math.round(seconds)
  if (total < 60) return `${total}s`
  const minutes = Math.floor(total / 60)
  const remainingSeconds = total % 60
  return remainingSeconds > 0 ? `${minutes}m ${remainingSeconds}s` : `${minutes}m`
}

export function formatCompactSeconds(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '0.0s'
  if (seconds < 10) return `${seconds.toFixed(1)}s`
  return `${Math.round(seconds)}s`
}

function pad(num: number): string {
  return num.toString().padStart(2, '0')
}
