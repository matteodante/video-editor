import { useRef, useSyncExternalStore } from 'react'
import {
  useItemsStore,
  useTimelineSettingsStore,
  useTransitionsStore,
} from '@/features/preview/deps/timeline-store'
import {
  useRippleEditPreviewStore,
  useRollingEditPreviewStore,
  useSlideEditPreviewStore,
  useSlipEditPreviewStore,
} from '@/features/preview/deps/timeline-edit-preview'
import {
  readTrimEdit,
  resolveTrimPreviewFrames,
  type TrimPreviewFrames,
} from '../utils/trim-preview-frames'

let cached: { inputs: readonly unknown[]; frames: TrimPreviewFrames | null } | null = null

/** The 2-up trim preview frames for the timeline's current edit preview state, recomputed only when it changes. */
export function getTrimPreviewFrames(): TrimPreviewFrames | null {
  const ripple = useRippleEditPreviewStore.getState()
  const rolling = useRollingEditPreviewStore.getState()
  const slip = useSlipEditPreviewStore.getState()
  const slide = useSlideEditPreviewStore.getState()
  const { items } = useItemsStore.getState()
  const { transitions } = useTransitionsStore.getState()
  const { fps } = useTimelineSettingsStore.getState()
  const inputs = [ripple, rolling, slip, slide, items, transitions, fps]
  if (cached && inputs.every((input, index) => input === cached!.inputs[index])) return cached.frames
  const edit = readTrimEdit({ ripple, rolling, slip, slide })
  cached = { inputs, frames: edit ? resolveTrimPreviewFrames(edit, items, transitions, fps) : null }
  return cached.frames
}

/** Calls `listener` whenever anything the trim preview frames derive from changes. */
export function subscribeTrimPreviewFrames(listener: () => void): () => void {
  const unsubscribes = [
    useRippleEditPreviewStore.subscribe(listener),
    useRollingEditPreviewStore.subscribe(listener),
    useSlipEditPreviewStore.subscribe(listener),
    useSlideEditPreviewStore.subscribe(listener),
    useItemsStore.subscribe(listener),
    useTransitionsStore.subscribe(listener),
    useTimelineSettingsStore.subscribe(listener),
  ]
  return () => {
    for (const unsubscribe of unsubscribes) unsubscribe()
  }
}

/**
 * `select` of the trim preview frames; the component renders again only when the selection changes by
 * `isEqual`, so a pointer move re-renders only the components whose selection it changes.
 */
export function useTrimPreviewSelector<T>(
  select: (frames: TrimPreviewFrames | null) => T,
  isEqual: (a: T, b: T) => boolean = Object.is,
): T {
  const last = useRef<{ value: T } | null>(null)
  const getSnapshot = () => {
    const next = select(getTrimPreviewFrames())
    if (last.current && isEqual(last.current.value, next)) return last.current.value
    last.current = { value: next }
    return next
  }
  return useSyncExternalStore(subscribeTrimPreviewFrames, getSnapshot, getSnapshot)
}
