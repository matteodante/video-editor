type ExtrapolationType = 'clamp' | 'extend' | 'wrap' | 'identity'

interface InterpolateOptions {
  extrapolateLeft?: ExtrapolationType
  extrapolateRight?: ExtrapolationType
  easing?: (t: number) => number
}

export function interpolate(
  input: number,
  inputRange: readonly number[],
  outputRange: readonly number[],
  options: InterpolateOptions = {},
): number {
  const { extrapolateLeft = 'extend', extrapolateRight = 'extend', easing } = options

  if (inputRange.length !== outputRange.length) {
    throw new Error(
      `inputRange (${inputRange.length}) and outputRange (${outputRange.length}) must have the same length`,
    )
  }

  if (inputRange.length < 2) {
    throw new Error('inputRange must have at least 2 values')
  }

  let segmentIndex = 0
  for (let i = 1; i < inputRange.length; i++) {
    if (input < inputRange[i]!) {
      break
    }
    segmentIndex = i
  }

  if (input < inputRange[0]!) {
    const firstInput = inputRange[0]!
    const firstOutput = outputRange[0]!

    switch (extrapolateLeft) {
      case 'clamp':
        return firstOutput
      case 'identity':
        return input
      case 'wrap': {
        const range = inputRange[inputRange.length - 1]! - firstInput
        const wrapped = ((((input - firstInput) % range) + range) % range) + firstInput
        return interpolate(wrapped, inputRange, outputRange, {
          ...options,
          extrapolateLeft: 'extend',
        })
      }
      case 'extend':
      default: {
        if (inputRange.length >= 2) {
          const secondInput = inputRange[1]!
          const secondOutput = outputRange[1]!
          const slope = (secondOutput - firstOutput) / (secondInput - firstInput)
          return firstOutput + slope * (input - firstInput)
        }
        return firstOutput
      }
    }
  }

  const lastIndex = inputRange.length - 1
  if (input > inputRange[lastIndex]!) {
    const lastInput = inputRange[lastIndex]!
    const lastOutput = outputRange[lastIndex]!

    switch (extrapolateRight) {
      case 'clamp':
        return lastOutput
      case 'identity':
        return input
      case 'wrap': {
        const firstInput = inputRange[0]!
        const range = lastInput - firstInput
        const wrapped = ((((input - firstInput) % range) + range) % range) + firstInput
        return interpolate(wrapped, inputRange, outputRange, {
          ...options,
          extrapolateRight: 'extend',
        })
      }
      case 'extend':
      default: {
        if (inputRange.length >= 2) {
          const prevInput = inputRange[lastIndex - 1]!
          const prevOutput = outputRange[lastIndex - 1]!
          const slope = (lastOutput - prevOutput) / (lastInput - prevInput)
          return lastOutput + slope * (input - lastInput)
        }
        return lastOutput
      }
    }
  }

  const inputStart = inputRange[segmentIndex]!
  const inputEnd = inputRange[Math.min(segmentIndex + 1, lastIndex)]!
  const outputStart = outputRange[segmentIndex]!
  const outputEnd = outputRange[Math.min(segmentIndex + 1, lastIndex)]!

  let progress = 0
  if (inputEnd !== inputStart) {
    progress = (input - inputStart) / (inputEnd - inputStart)
  }

  if (easing) {
    progress = easing(progress)
  }

  return outputStart + progress * (outputEnd - outputStart)
}
