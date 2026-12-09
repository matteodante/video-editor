export interface ToneLayer {
  type: OscillatorType
  freq: number
  freqEnd?: number
  gain?: number
  detune?: number
  delay?: number
}

export interface Recipe {
  layers: ToneLayer[]
  duration: number
  attack?: number
  gain?: number
  filter?: { type: BiquadFilterType; freq: number; q?: number }
  variation?: number
}

const MIN_GAIN = 0.0001

function centsToRatio(cents: number): number {
  return Math.pow(2, cents / 1200)
}

export function renderRecipe(
  ctx: AudioContext,
  destination: AudioNode,
  recipe: Recipe,
  startTime: number,
  masterGain: number,
  rand: () => number,
): void {
  const { layers, duration } = recipe
  if (layers.length === 0 || duration <= 0 || masterGain <= 0) return

  const attack = Math.max(0.001, Math.min(recipe.attack ?? 0.006, duration * 0.5))
  const peak = Math.max(MIN_GAIN, (recipe.gain ?? 1) * masterGain)
  const variation = recipe.variation ?? 0
  const end = startTime + duration

  const envelope = ctx.createGain()
  envelope.gain.setValueAtTime(MIN_GAIN, startTime)
  envelope.gain.linearRampToValueAtTime(peak, startTime + attack)
  envelope.gain.exponentialRampToValueAtTime(MIN_GAIN, end)
  envelope.gain.setValueAtTime(0, end)

  let filter: BiquadFilterNode | null = null
  if (recipe.filter) {
    filter = ctx.createBiquadFilter()
    filter.type = recipe.filter.type
    filter.frequency.setValueAtTime(recipe.filter.freq, startTime)
    if (recipe.filter.q != null) filter.Q.setValueAtTime(recipe.filter.q, startTime)
    envelope.connect(filter)
    filter.connect(destination)
  } else {
    envelope.connect(destination)
  }

  let pending = layers.length
  const releaseShared = () => {
    pending -= 1
    if (pending > 0) return
    envelope.disconnect()
    filter?.disconnect()
  }

  for (const layer of layers) {
    const osc = ctx.createOscillator()
    osc.type = layer.type

    const detuneJitter = variation > 0 ? (rand() * 2 - 1) * variation * 60 : 0
    const freqRatio = centsToRatio((layer.detune ?? 0) + detuneJitter)
    const layerStart = startTime + Math.max(0, layer.delay ?? 0)

    osc.frequency.setValueAtTime(Math.max(1, layer.freq * freqRatio), layerStart)
    if (layer.freqEnd != null) {
      osc.frequency.exponentialRampToValueAtTime(Math.max(1, layer.freqEnd * freqRatio), end)
    }

    const gainJitter = variation > 0 ? (rand() * 2 - 1) * variation * 0.15 : 0
    const layerGain = ctx.createGain()
    layerGain.gain.setValueAtTime(
      Math.max(MIN_GAIN, (layer.gain ?? 1) * (1 + gainJitter)),
      startTime,
    )

    osc.connect(layerGain)
    layerGain.connect(envelope)
    osc.start(layerStart)
    osc.stop(end)
    osc.onended = () => {
      osc.disconnect()
      layerGain.disconnect()
      releaseShared()
    }
  }
}
