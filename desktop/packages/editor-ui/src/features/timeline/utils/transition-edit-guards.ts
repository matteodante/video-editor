import type { Transition } from '@/types/transition'
import type { TrimHandle } from './trim-utils'

export function hasTransitionBridgeAtHandle(
  transitions: Transition[],
  itemId: string,
  handle: TrimHandle,
): boolean {
  if (handle === 'start') {
    return transitions.some((t) => t.rightClipId === itemId)
  }
  return transitions.some((t) => t.leftClipId === itemId)
}

export function getTransitionBridgeAtHandle(
  transitions: Transition[],
  itemId: string,
  handle: TrimHandle,
): Transition | null {
  if (handle === 'start') {
    return transitions.find((t) => t.rightClipId === itemId) ?? null
  }
  return transitions.find((t) => t.leftClipId === itemId) ?? null
}

export function hasAnyTransitionBridge(
  transitions: Transition[],
  itemIds: Iterable<string>,
): boolean {
  const ids = new Set(itemIds)
  if (ids.size === 0) return false
  return transitions.some((t) => ids.has(t.leftClipId) || ids.has(t.rightClipId))
}
