/** One telemetry reading of the audio clock and the wall time (ms) it arrived. */
export interface AudioClockSample {
  timeSeconds: number
  playing: boolean
  atMs: number
}

/** How far (s) the clock may stray from where it should be before the move counts as a seek or loop. */
const JUMP_TOLERANCE_SECONDS = 0.25

/** The root timeline frame the clock is at `nowMs`, fractional, run on from the last reading while playing. */
export function clockFrame(clock: AudioClockSample, nowMs: number, fps: number): number {
  const ahead = clock.playing ? Math.max(0, nowMs - clock.atMs) / 1000 : 0
  return Math.max(0, (clock.timeSeconds + ahead) * fps)
}

/**
 * Whether the clock moved somewhere playback could not have taken it: back (a seek or a loop) or past
 * where it would have run to (a seek ahead). A clock that stalls while it waits for audio has not jumped.
 */
export function clockJumped(prev: AudioClockSample, next: AudioClockSample): boolean {
  const expected = prev.timeSeconds + (prev.playing ? Math.max(0, next.atMs - prev.atMs) / 1000 : 0)
  return (
    next.timeSeconds < prev.timeSeconds - 1e-3 ||
    next.timeSeconds > expected + JUMP_TOLERANCE_SECONDS
  )
}

/**
 * The points of one touch pass, stamped from the audio clock: fractional root frames that never go back
 * (the engine refuses a pass that does), a repeat frame replacing the value before it.
 */
export class TouchPass {
  readonly points: [number, number][] = []
  private clock: AudioClockSample

  constructor(
    clock: AudioClockSample,
    private readonly fps: number,
  ) {
    this.clock = clock
  }

  /** Takes a new clock reading; false when it jumped, and the pass should end. */
  sync(next: AudioClockSample): boolean {
    const jumped = clockJumped(this.clock, next)
    this.clock = next
    return !jumped
  }

  stamp(value: number, nowMs: number): void {
    const last = this.points[this.points.length - 1]
    const frame = Math.max(clockFrame(this.clock, nowMs, this.fps), last?.[0] ?? 0)
    if (last && last[0] === frame) {
      last[1] = value
      return
    }
    this.points.push([frame, value])
  }
}
