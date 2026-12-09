import { renderRecipe, type Recipe } from './synth'

const RATE_LIMIT_S = 0.05

let ctx: AudioContext | null = null
let master: GainNode | null = null
const lastPlayed = new Map<string, number>()

type AudioContextCtor = typeof AudioContext

function getAudioContextCtor(): AudioContextCtor | null {
  if (typeof window === 'undefined') return null
  return (
    window.AudioContext ??
    (window as unknown as { webkitAudioContext?: AudioContextCtor }).webkitAudioContext ??
    null
  )
}

function ensureContext(): { ctx: AudioContext; master: GainNode } | null {
  if (ctx && master) {
    if (ctx.state === 'suspended') void ctx.resume()
    return { ctx, master }
  }

  const Ctor = getAudioContextCtor()
  if (!Ctor) return null

  try {
    ctx = new Ctor({ latencyHint: 'interactive' })
    master = ctx.createGain()
    master.gain.value = 1
    master.connect(ctx.destination)
    return { ctx, master }
  } catch {
    ctx = null
    master = null
    return null
  }
}

export function playSound(token: string, recipe: Recipe, volume: number): void {
  if (volume <= 0) return

  const nodes = ensureContext()
  if (!nodes) return

  const now = nodes.ctx.currentTime
  const last = lastPlayed.get(token)
  if (last != null && now - last < RATE_LIMIT_S) return
  lastPlayed.set(token, now)

  renderRecipe(nodes.ctx, nodes.master, recipe, now + 0.001, volume, Math.random)
}
