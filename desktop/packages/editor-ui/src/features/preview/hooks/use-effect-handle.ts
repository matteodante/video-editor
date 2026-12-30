import { useEffect, useMemo, useRef } from 'react'
import { usePlaybackStore } from '@/shared/state/playback'
import type { TimelineItem } from '@/types/timeline'
import type { ItemEffect } from '@/types/effects'
import { resolveEffectStackForPreview } from '../deps/keyframes'
import { useKeyframesStore } from '../deps/timeline-store'
import { useGizmoStore } from '../stores/gizmo-store'

export function useEffectHandle<T extends { pointerId: number }>(item: TimelineItem, effect: ItemEffect) {
  const drag = useRef<T | null>(null)
  const frame = usePlaybackStore(s => s.currentFrame)
  const keys = useKeyframesStore(s => s.keyframesByItemId[item.id])
  const stack = useMemo(() => resolveEffectStackForPreview(item, keys, frame), [item, keys, frame])
  const preview = useGizmoStore(s => s.preview?.[item.id]?.effects)
  const display = (preview ?? stack).find(entry => entry.id === effect.id) ?? effect
  const clear = useGizmoStore(s => s.clearPreviewForItems)
  const set = useGizmoStore(s => s.setEffectsPreviewNew)
  useEffect(() => {
    const cancel = () => {
      if (!drag.current) return
      drag.current = null
      clear([item.id])
    }
    window.addEventListener('blur', cancel)
    return () => {
      window.removeEventListener('blur', cancel)
      cancel()
    }
  }, [clear, effect.id, frame, item.id])
  const cancelPointer = (event: { pointerId: number }) => {
    if (drag.current?.pointerId !== event.pointerId) return
    drag.current = null
    clear([item.id])
  }
  return { drag, stack, display, keys, frame, clear, set, cancelPointer }
}
