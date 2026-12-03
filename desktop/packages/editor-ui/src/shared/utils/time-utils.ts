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
  const totalSeconds = Math.floor(frame / nominal)
  return {
    ...decomposeSeconds(totalSeconds),
    frames: Math.floor(frame % nominal),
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

export function formatTimecodeDotFrames(frame: number, fps: number): string {
  const { hours, minutes, seconds, frames } = decomposeFrame(frame, nominalRate(fps))

  const base = `${pad(minutes)}:${pad(seconds)}.${pad(frames)}`
  return hours > 0 ? `${pad(hours)}:${base}` : base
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
  if (seconds < 60) return `${Math.round(seconds)}s`
  const minutes = Math.floor(seconds / 60)
  const remainingSeconds = Math.round(seconds % 60)
  return `${minutes}m ${remainingSeconds}s`
}

function pad(num: number): string {
  return num.toString().padStart(2, '0')
}
