import { toRate, type Rate } from '@/studio/time'
import { areaAt, type SpeedCurve } from './curve'

export interface CurveAudioRead {
  curve: SpeedCurve
  projectRate: Rate
  sourceRate: Rate
  sourceSampleRate: number
  outputSampleRate: number
  firstOutputSample: number
  outputSampleCount: number
  clipStartFrame: number
  preRollFrames: number
  averageSpeed: number
  sourceFrameOffset: number
}

interface ReadGeometry {
  curve: SpeedCurve
  project: Rate
  outputSampleRate: number
  clipStartFrame: number
  preRollFrames: number
  averageSpeed: number
  remainderSamples: number
  samplesPerArea: number
}

function assertPositive(functionName: string, argumentName: string, value: number): void {
  if (!Number.isFinite(value) || value <= 0) {
    throw new RangeError(`${functionName}: ${argumentName} must be a positive number, got ${value}`)
  }
}

function geometryOf(read: CurveAudioRead): ReadGeometry {
  assertPositive('resampleThroughCurve', 'sourceSampleRate', read.sourceSampleRate)
  assertPositive('resampleThroughCurve', 'outputSampleRate', read.outputSampleRate)
  assertPositive('resampleThroughCurve', 'averageSpeed', read.averageSpeed)
  if (!Number.isFinite(read.sourceFrameOffset)) {
    throw new RangeError(
      'resampleThroughCurve: sourceFrameOffset must be finite, ' + `got ${read.sourceFrameOffset}`,
    )
  }
  const project = toRate(read.projectRate)
  const source = toRate(read.sourceRate)
  return {
    curve: read.curve,
    project,
    outputSampleRate: read.outputSampleRate,
    clipStartFrame: read.clipStartFrame,
    preRollFrames: read.preRollFrames,
    averageSpeed: read.averageSpeed,
    remainderSamples: (read.sourceFrameOffset * read.sourceSampleRate * source.den) / source.num,
    samplesPerArea: (read.sourceSampleRate * project.den) / project.num,
  }
}

function sourceSampleAt(geometry: ReadGeometry, outputSample: number): number {
  const { project } = geometry
  const timelineFrame = (outputSample * project.num) / (geometry.outputSampleRate * project.den)
  const clipFrame = timelineFrame - geometry.clipStartFrame
  const preRollArea = geometry.preRollFrames * geometry.averageSpeed
  if (clipFrame < 0) {
    return (preRollArea + clipFrame * geometry.averageSpeed) * geometry.samplesPerArea
  }
  return (
    (preRollArea + areaAt(geometry.curve, clipFrame)) * geometry.samplesPerArea +
    geometry.remainderSamples
  )
}

export function curveSourceSeconds(
  read: Pick<CurveAudioRead, 'curve' | 'projectRate' | 'preRollFrames' | 'averageSpeed'>,
  clipFrames: number,
): number {
  assertPositive('curveSourceSeconds', 'averageSpeed', read.averageSpeed)
  if (!Number.isFinite(clipFrames) || clipFrames < 0) {
    throw new RangeError(
      `curveSourceSeconds: clipFrames must be a finite number >= 0, got ${clipFrames}`,
    )
  }
  const project = toRate(read.projectRate)
  const consumed = read.preRollFrames * read.averageSpeed + areaAt(read.curve, clipFrames)
  return (consumed * project.den) / project.num
}

function cubicWeights(t: number): [number, number, number, number] {
  const t2 = t * t
  const t3 = t2 * t
  return [
    -0.5 * t + t2 - 0.5 * t3,
    1 - 2.5 * t2 + 1.5 * t3,
    0.5 * t + 2 * t2 - 1.5 * t3,
    -0.5 * t2 + 0.5 * t3,
  ]
}

function sampleOrSilence(samples: Float32Array, index: number): number {
  return index >= 0 && index < samples.length ? samples[index]! : 0
}

export function resampleThroughCurve(
  channels: readonly Float32Array[],
  read: CurveAudioRead,
): Float32Array[] {
  const geometry = geometryOf(read)
  if (!Number.isInteger(read.outputSampleCount) || read.outputSampleCount < 0) {
    throw new RangeError(
      'resampleThroughCurve: outputSampleCount must be an integer >= 0, ' +
        `got ${read.outputSampleCount}`,
    )
  }
  if (!Number.isFinite(read.firstOutputSample)) {
    throw new RangeError(
      'resampleThroughCurve: firstOutputSample must be finite, ' + `got ${read.firstOutputSample}`,
    )
  }

  const count = read.outputSampleCount
  const output = channels.map(() => new Float32Array(count))
  for (let index = 0; index < count; index++) {
    const position = sourceSampleAt(geometry, read.firstOutputSample + index)
    const base = Math.floor(position)
    const [w0, w1, w2, w3] = cubicWeights(position - base)
    for (const [channel] of output.entries()) {
      const source = channels[channel]!
      output[channel]![index] =
        w0 * sampleOrSilence(source, base - 1) +
        w1 * sampleOrSilence(source, base) +
        w2 * sampleOrSilence(source, base + 1) +
        w3 * sampleOrSilence(source, base + 2)
    }
  }
  return output
}
