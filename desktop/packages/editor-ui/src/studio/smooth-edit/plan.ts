export const SMOOTH_SHOT_BARS = [1, 2, 4] as const
export type SmoothShotBars = (typeof SMOOTH_SHOT_BARS)[number]

export interface PlanClip {
  id: string
  availableFrames: number
}

export interface PlanInput {
  /** The frames the song's bars start on, in order. */
  bars: readonly number[]
  barsPerShot: number
  songEnd: number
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
}

/** The frames a shot can start or end on: the bars, and the end of the last one when the song reaches it. */
function cutFrames(bars: readonly number[], songEnd: number): readonly number[] {
  const last = bars.at(-1)
  const previous = bars.at(-2)
  if (last === undefined || previous === undefined) return bars
  const end = last + (last - previous)
  return end <= songEnd + 1 ? [...bars, Math.min(end, songEnd)] : bars
}

/** Lays the clips end to end from the song's first bar, each `barsPerShot` bars long. */
export function planSmoothEdit({ bars, barsPerShot, songEnd, clips, footageFor }: PlanInput): SmoothPlan {
  const cuts = cutFrames(bars, songEnd)
  const plan: SmoothPlan = { shots: [], tooShort: [], afterSong: [] }
  for (const { id, availableFrames } of clips) {
    const from = cuts[plan.shots.length * barsPerShot]
    const end = cuts[(plan.shots.length + 1) * barsPerShot]
    if (from === undefined || end === undefined) {
      plan.afterSong.push(id)
    } else if (availableFrames < footageFor(end - from, id)) {
      plan.tooShort.push(id)
    } else {
      plan.shots.push({ clipId: id, from, durationInFrames: end - from })
    }
  }
  return plan
}
