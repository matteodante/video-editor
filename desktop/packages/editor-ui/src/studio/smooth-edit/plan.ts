const BEATS_PER_BAR = 4

export const SMOOTH_SHOT_BARS = [1, 2, 4] as const
export type SmoothShotBars = (typeof SMOOTH_SHOT_BARS)[number]

const SNAP_SHARE = 0.15

const GRID_SHARE = 0.2

export interface PlanClip {
  id: string
  availableFrames: number
}

export interface PlanInput {
  beats: readonly number[]
  songEnd: number
  bars: number
  clips: readonly PlanClip[]
  footageFor: (shotFrames: number, clipId: string) => number
}

export interface PlannedShot {
  clipId: string
  from: number
  durationInFrames: number
}

export interface SmoothPlan {
  shots: PlannedShot[]
  tooShort: string[]
  afterSong: string[]
  firstDownbeat: number
  beatFrames: number
}

function median(values: readonly number[]): number {
  const sorted = values.toSorted((a, b) => a - b)
  const middle = Math.floor(sorted.length / 2)
  return sorted.length % 2 === 1 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2
}

export function beatLength(beats: readonly number[]): number {
  if (beats.length < 2) return 0
  const gaps = beats.slice(1).map((beat, index) => beat - beats[index]!)
  let length = median(gaps)
  if (length <= 0) return 0
  const first = beats[0]!
  for (let round = 0; round < 4; round += 1) {
    let along = 0
    let squares = 0
    for (const beat of beats) {
      const count = Math.round((beat - first) / length)
      if (count === 0) continue
      if (Math.abs(beat - first - count * length) > GRID_SHARE * length) continue
      along += count * (beat - first)
      squares += count * count
    }
    if (squares === 0) break
    length = along / squares
  }
  return length
}

function cutFrame(beats: readonly number[], first: number, beat: number, beatsPerShot: number, index: number): number {
  const grid = first + index * beatsPerShot * beat
  let nearest = grid
  let distance = Number.POSITIVE_INFINITY
  for (const candidate of beats) {
    const gap = Math.abs(candidate - grid)
    if (gap < distance) {
      distance = gap
      nearest = candidate
    }
  }
  return Math.round(distance <= SNAP_SHARE * beat ? nearest : grid)
}

export function planSmoothEdit(input: PlanInput): SmoothPlan {
  const beats = [...new Set(input.beats)].toSorted((a, b) => a - b)
  const beat = beatLength(beats)
  const firstDownbeat = beats[0] ?? 0
  const plan: SmoothPlan = { shots: [], tooShort: [], afterSong: [], firstDownbeat, beatFrames: beat }
  if (beat <= 0) {
    plan.afterSong = input.clips.map((clip) => clip.id)
    return plan
  }
  const beatsPerShot = input.bars * BEATS_PER_BAR
  let slot = 0
  let songFull = false
  for (const clip of input.clips) {
    if (songFull) {
      plan.afterSong.push(clip.id)
      continue
    }
    const from = cutFrame(beats, firstDownbeat, beat, beatsPerShot, slot)
    const end = cutFrame(beats, firstDownbeat, beat, beatsPerShot, slot + 1)
    if (end > input.songEnd || end <= from) {
      songFull = true
      plan.afterSong.push(clip.id)
      continue
    }
    if (clip.availableFrames < input.footageFor(end - from, clip.id)) {
      plan.tooShort.push(clip.id)
      continue
    }
    plan.shots.push({ clipId: clip.id, from, durationInFrames: end - from })
    slot += 1
  }
  return plan
}
