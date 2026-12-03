import type { SourceWindow } from '@/shared/state/source-player'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import type { Subclip, SubclipParentInfo } from './model'
import { useSubclipsStore } from './store'
import { getParentFrameCount } from './validate'

export interface SourceMarks {
  in: number | null
  out: number | null
}

export function resolveSourceWindow(window: SourceWindow | null, fileFrames: number): SourceWindow {
  return window ?? { start: 0, end: Math.max(1, fileFrames) }
}

export function clampInMark(frame: number, window: SourceWindow): number {
  return Math.max(window.start, Math.min(window.end - 1, frame))
}

export function clampOutMark(frame: number, window: SourceWindow): number {
  return Math.max(window.start + 1, Math.min(window.end, frame))
}

export function clampPlayFrame(frame: number, window: SourceWindow): number {
  return clampInMark(frame, window)
}

export function getMarkedRange(marks: SourceMarks, window: SourceWindow): SourceWindow | null {
  const start = marks.in === null ? window.start : clampInMark(marks.in, window)
  const end = marks.out === null ? window.end : clampOutMark(marks.out, window)
  return end > start ? { start, end } : null
}

export function isWholeWindow(range: SourceWindow, window: SourceWindow): boolean {
  return range.start === window.start && range.end === window.end
}

export function defaultSubclipName(fileName: string, startFrame: number, fps: number): string {
  const dot = fileName.lastIndexOf('.')
  const stem = dot > 0 ? fileName.slice(0, dot) : fileName
  return `${stem} ${formatTimecodeCompact(startFrame, fps)}`
}

export interface CreateSubclipFromMarksInput {
  mediaId: string
  fileName: string
  parent: SubclipParentInfo
  marks: SourceMarks
  window: SourceWindow
}

export function createSubclipFromMarks(input: CreateSubclipFromMarksInput): Subclip | null {
  if (input.marks.in === null && input.marks.out === null) return null
  const fileFrames = getParentFrameCount(input.parent)
  const limit: SourceWindow = {
    start: input.window.start,
    end: Math.min(input.window.end, fileFrames),
  }
  const range = getMarkedRange(input.marks, limit)
  if (!range) return null
  const fps = input.parent.fps || 30
  return useSubclipsStore.getState().create({
    mediaId: input.mediaId,
    name: defaultSubclipName(input.fileName, range.start, fps),
    startFrame: range.start,
    endFrame: range.end,
    sourceFps: fps,
    parentFrameCount: fileFrames,
  })
}

export interface MonitorDragPayload {
  type: 'media-item'
  mediaId: string
  mediaType: string
  fileName: string
  duration: number
  sourceStart: number
  sourceEnd: number
  subclipId?: string
}

export interface MonitorDragInput {
  mediaId: string
  mediaType: string
  fileName: string
  fps: number
  marks: SourceMarks
  window: SourceWindow
  subclip: Pick<Subclip, 'id' | 'name' | 'mediaId'> | null
}

export function buildMonitorDragPayload(input: MonitorDragInput): MonitorDragPayload | null {
  if (input.marks.in === null && input.marks.out === null) return null
  const range = getMarkedRange(input.marks, input.window)
  if (!range) return null
  const whole =
    input.subclip !== null &&
    input.subclip.mediaId === input.mediaId &&
    isWholeWindow(range, input.window)
  return {
    type: 'media-item',
    mediaId: input.mediaId,
    mediaType: input.mediaType,
    fileName: whole && input.subclip ? input.subclip.name : input.fileName,
    duration: (range.end - range.start) / input.fps,
    sourceStart: range.start,
    sourceEnd: range.end,
    ...(whole && input.subclip ? { subclipId: input.subclip.id } : {}),
  }
}
