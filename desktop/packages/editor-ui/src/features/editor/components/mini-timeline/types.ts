import type { TimelineItem } from '@/types/timeline'

export interface MiniTimelineClip {
  id: string
  trackId: string
  from: number
  durationInFrames: number
  label: string
}

export interface MiniFilmTileClip {
  id: string
  type: TimelineItem['type']
  label: string
  trackName: string
  mediaId?: string
  from: number
  durationInFrames: number
  sourceStartFrames: number
  sourceDurationFrames: number
  sourceFps: number
  trimStartFrames: number
  thumbnailUrl?: string
}
