import type { TimelineItem, TimelineTrack, ProjectMarker } from '@/types/timeline'
import type { AudioEqSettings } from '@/types/audio'
import type { Transition } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'
import type { SubComposition } from '../compositions-store'
import type { ProjectResolution } from '@/types/project'

export interface TimelineSnapshot {
  items: TimelineItem[]
  tracks: TimelineTrack[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
  markers: ProjectMarker[]
  compositions: SubComposition[]
  topLevelSequenceIds: string[]
  inPoint: number | null
  outPoint: number | null
  fps: number
  scrollPosition: number
  snapEnabled: boolean
  currentFrame: number
  busAudioEq?: AudioEqSettings
  masterBusDb: number
  projectId: string | null
  projectMetadata: ProjectResolution | null
}

export interface TimelineCommand {
  type: string
  payload?: Record<string, unknown>
}

export interface CommandEntry {
  command: TimelineCommand
  beforeSnapshot: TimelineSnapshot
  timestamp: number
}
