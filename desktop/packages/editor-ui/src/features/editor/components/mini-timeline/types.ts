import type { ClipTiming } from '@/studio/speed'
import type { TimelineItem } from '@/types/timeline'

export interface MiniTimelineClip {
  id: string
  trackId: string
  from: number
  durationInFrames: number
  label: string
}

export interface MiniFilmTileClip extends ClipTiming {
  id: string
  type: TimelineItem['type']
  label: string
  trackName: string
  mediaId?: string
  from: number
  durationInFrames: number
  sourceDuration?: number
  trimStartFrames: number
  thumbnailUrl?: string
}
