export interface Subclip {
  id: string
  mediaId: string
  name: string
  startFrame: number
  endFrame: number
  sourceFps: number
  createdAt: number
}

export type SubclipInvalidReason = 'parent-missing' | 'range-past-end' | 'rate-changed'

export type SubclipValidity = { valid: true } | { valid: false; reason: SubclipInvalidReason }

export interface SubclipParentInfo {
  duration: number
  fps?: number
}
