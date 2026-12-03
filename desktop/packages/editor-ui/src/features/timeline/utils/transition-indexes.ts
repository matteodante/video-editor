import type { Transition, ClipTransitionIndex } from '@/types/transition'

export interface TransitionIndexes {
  transitionsByClipId: Map<string, ClipTransitionIndex>
  transitionsByTrackId: Map<string, Transition[]>
  transitionsById: Map<string, Transition>
}

export function buildTransitionIndexes(transitions: Transition[]): TransitionIndexes {
  const transitionsByClipId = new Map<string, ClipTransitionIndex>()
  const transitionsByTrackId = new Map<string, Transition[]>()
  const transitionsById = new Map<string, Transition>()

  for (const t of transitions) {
    transitionsById.set(t.id, t)

    if (!transitionsByTrackId.has(t.trackId)) {
      transitionsByTrackId.set(t.trackId, [])
    }
    transitionsByTrackId.get(t.trackId)!.push(t)

    if (!transitionsByClipId.has(t.leftClipId)) {
      transitionsByClipId.set(t.leftClipId, {})
    }
    transitionsByClipId.get(t.leftClipId)!.outgoing = t

    if (!transitionsByClipId.has(t.rightClipId)) {
      transitionsByClipId.set(t.rightClipId, {})
    }
    transitionsByClipId.get(t.rightClipId)!.incoming = t
  }

  return { transitionsByClipId, transitionsByTrackId, transitionsById }
}
