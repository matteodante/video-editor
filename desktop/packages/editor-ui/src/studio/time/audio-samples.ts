import { toRate, type Rate } from './rate'

const DEFAULT_SAMPLE_RATE = 48_000

function assertFrameCount(functionName: string, argumentName: string, value: number): void {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${functionName}: ${argumentName} must be an integer >= 0, got ${value}`)
  }
}

function assertSampleRate(functionName: string, value: number): void {
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new RangeError(`${functionName}: sampleRate must be an integer > 0, got ${value}`)
  }
}

function scaleToSamples(
  functionName: string,
  count: number,
  sampleRate: number,
  rate: Rate,
  rounding: 'floor' | 'ceil',
): number {
  const product = count * sampleRate * rate.den
  if (product <= Number.MAX_SAFE_INTEGER) {
    const samples = product / rate.num
    return rounding === 'floor' ? Math.floor(samples) : Math.ceil(samples)
  }
  const numerator = BigInt(count) * BigInt(sampleRate) * BigInt(rate.den)
  const divisor = BigInt(rate.num)
  const samples = rounding === 'floor' ? numerator / divisor : (numerator + divisor - 1n) / divisor
  if (samples > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new RangeError(
      `${functionName}: ${count} frames at ${sampleRate} Hz give more samples than a number can hold`,
    )
  }
  return Number(samples)
}

export function sampleAt(frame: number, rate: Rate, sampleRate = DEFAULT_SAMPLE_RATE): number {
  assertFrameCount('sampleAt', 'frame', frame)
  assertSampleRate('sampleAt', sampleRate)
  return scaleToSamples('sampleAt', frame, sampleRate, toRate(rate), 'floor')
}

export function bufferSamples(
  totalFrames: number,
  rate: Rate,
  sampleRate = DEFAULT_SAMPLE_RATE,
): number {
  assertFrameCount('bufferSamples', 'totalFrames', totalFrames)
  assertSampleRate('bufferSamples', sampleRate)
  return scaleToSamples('bufferSamples', totalFrames, sampleRate, toRate(rate), 'ceil')
}
