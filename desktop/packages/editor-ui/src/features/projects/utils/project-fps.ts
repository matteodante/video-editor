import {
  formatRate,
  frameToSeconds,
  LEGACY_RATES,
  RATES,
  rateValue,
  ratesEqual,
  toRate,
  type Rate,
} from '@/studio/time'
import type { Project } from '@/types/project'

export interface ProjectFpsOption {
  label: string
  value: number
}

export interface AutoMatchedProjectFps {
  rate: Rate
  fps: number
  exact: boolean
}

const ALLOWED_PROJECT_RATES: readonly Rate[] = [...RATES, ...LEGACY_RATES]

const DEFAULT_PROJECT_RATE: Rate = toRate(30)

function toProjectRate(fps: number): Rate | null {
  try {
    return toRate(fps)
  } catch {
    return null
  }
}

function optionFor(rate: Rate, suffix = ''): ProjectFpsOption {
  return { label: `${formatRate(rate)} fps${suffix}`, value: rateValue(rate) }
}

export function projectFpsValue(fps: number): number {
  const rate = toProjectRate(fps)
  return rate ? rateValue(rate) : fps
}

export function projectRetime(project: Project, fps: number) {
  const previous = toProjectRate(project.metadata.fps)
  const next = toProjectRate(fps)
  if (!previous || !next || ratesEqual(previous, next)) return null

  const frames = project.timeline?.items?.reduce(
    (end, item) => Math.max(end, item.from + item.durationInFrames),
    0,
  )
  if (!frames) return null
  return {
    frames,
    before: frameToSeconds(previous, frames),
    after: frameToSeconds(next, frames),
  }
}

export function isAllowedProjectFps(value: number): boolean {
  const rate = toProjectRate(value)
  return rate !== null && ALLOWED_PROJECT_RATES.some((allowed) => ratesEqual(rate, allowed))
}

export function getProjectFpsOptions(currentFps?: number): ProjectFpsOption[] {
  const options = RATES.map((rate) => optionFor(rate))
  const currentRate = currentFps === undefined ? null : toProjectRate(currentFps)
  if (!currentRate) {
    return options
  }

  for (const rate of LEGACY_RATES) {
    if (ratesEqual(currentRate, rate)) {
      options.push(optionFor(rate, ' (Legacy)'))
    }
  }
  return options
}

export function formatFpsValue(fps: number): string {
  if (!Number.isFinite(fps)) {
    return '0'
  }

  if (Number.isInteger(fps)) {
    return `${fps}`
  }

  return fps.toFixed(3).replace(/0+$/, '').replace(/\.$/, '')
}

export function formatProjectFps(fps: number): string {
  const rate = toProjectRate(fps)
  return rate ? formatRate(rate) : formatFpsValue(fps)
}

export function resolveAutoMatchProjectFps(sourceFps: number): AutoMatchedProjectFps {
  const sourceRate = toProjectRate(sourceFps)
  if (!sourceRate) {
    return {
      rate: DEFAULT_PROJECT_RATE,
      fps: rateValue(DEFAULT_PROJECT_RATE),
      exact: false,
    }
  }

  const sourceValue = rateValue(sourceRate)
  let closest: Rate = RATES[0]
  for (const candidate of RATES) {
    if (Math.abs(sourceValue - rateValue(candidate)) < Math.abs(sourceValue - rateValue(closest))) {
      closest = candidate
    }
  }

  return {
    rate: closest,
    fps: rateValue(closest),
    exact: ratesEqual(sourceRate, closest),
  }
}
