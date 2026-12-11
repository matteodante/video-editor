export const MAX_MULTICAM_ANGLES = 9
export const MULTICAM_STREAM_KEY = 'multicam'

export type MulticamGridLayout = '2x2' | '3x3'
export type MulticamSyncMethod = 'audio' | 'timecode' | 'manual'

export type MulticamAudioMode =
  | { mode: 'followVideo' }
  | { mode: 'lockedAngle'; angleIndex: number }

export interface MulticamAngle {
  angleIndex: number
  label: string
  mediaId: string
  syncOffsetFrames: number
  sourceStartFrames: number
  sourceDurationFrames?: number
  sourceFps?: number
  audioEnabled: boolean
  confidence?: number
  timecode?: string
}

export interface MulticamCut {
  timelineFrame: number
  angleIndex: number
}

export interface MulticamSequence {
  id: string
  name: string
  angles: MulticamAngle[]
  cuts: MulticamCut[]
  audioMode: MulticamAudioMode
  syncMethod: MulticamSyncMethod
  activeAngle: number
}

export interface MulticamSyncAngleResult {
  angleIndex: number
  offsetFrames: number
  offsetSeconds: number
  confidence: number
}

export interface MulticamSyncResult {
  method: MulticamSyncMethod
  referenceIndex: number
  offsets: MulticamSyncAngleResult[]
  elapsedMs: number
}

export interface CreateMulticamSequenceCommand {
  op: 'createMulticamSequence'
  compositionId?: string
  sequenceId: string
  itemId: string
  trackId: string
  name: string
  from: number
  durationInFrames: number
  angles: MulticamAngle[]
  audioMode: MulticamAudioMode
  syncMethod: MulticamSyncMethod
  activeAngle: number
  replaceItemIds?: string[]
}

export interface SwitchMulticamAngleCommand {
  op: 'switchMulticamAngle'
  compositionId?: string
  itemId: string
  timelineFrame: number
  angleIndex?: number
  rollCutIndex?: number
  audioMode?: MulticamAudioMode
}

export interface FlattenMulticamCommand {
  op: 'flattenMulticam'
  compositionId?: string
  itemId: string
  videoTrackId?: string
  audioTrackId?: string
  idPrefix?: string
}

export type MulticamSessionCommand =
  | CreateMulticamSequenceCommand
  | SwitchMulticamAngleCommand
  | FlattenMulticamCommand

export function buildCreateMulticamCommand(
  args: Omit<CreateMulticamSequenceCommand, 'op'>,
): CreateMulticamSequenceCommand {
  return {
    op: 'createMulticamSequence',
    ...args,
  }
}

export function buildSwitchMulticamAngleCommand(
  args: Omit<SwitchMulticamAngleCommand, 'op'>,
): SwitchMulticamAngleCommand {
  return {
    op: 'switchMulticamAngle',
    ...args,
  }
}

export function buildFlattenMulticamCommand(
  args: Omit<FlattenMulticamCommand, 'op'>,
): FlattenMulticamCommand {
  return {
    op: 'flattenMulticam',
    ...args,
  }
}
