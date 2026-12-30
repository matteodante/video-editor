import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { flushSync } from 'react-dom'
import { storePendingDrafts, useEditedTargetChange } from './pending-drafts'

const LIVE_CHANGE_THROTTLE_MS = 16
const CLICK_THRESHOLD = 3
const DEFAULT_TRACK_WIDTH = 200

export interface ScrubModifiers {
  shiftKey?: boolean
  altKey?: boolean
  ctrlKey?: boolean
  metaKey?: boolean
}

export interface ScrubDeltaParams extends ScrubModifiers {
  currentValue: number
  deltaX: number
  trackWidth: number
  min: number
  max: number
}

export function getScrubMultiplier({
  shiftKey,
  altKey,
  ctrlKey,
  metaKey,
}: ScrubModifiers): number {
  if (altKey || ctrlKey || metaKey) return 0.1
  if (shiftKey) return 10
  return 1
}

export function computeScrubValue({
  currentValue,
  deltaX,
  trackWidth,
  min,
  max,
  shiftKey,
  altKey,
  ctrlKey,
  metaKey,
}: ScrubDeltaParams): number {
  if (max <= min) return min
  const safeWidth = trackWidth > 0 ? trackWidth : DEFAULT_TRACK_WIDTH
  const multiplier = getScrubMultiplier({ shiftKey, altKey, ctrlKey, metaKey })
  const deltaValue = (deltaX / safeWidth) * (max - min) * multiplier
  // A stored value can sit outside the track: dragging moves it from there and never jumps to an end.
  const lower = Math.min(min, currentValue)
  const upper = Math.max(max, currentValue)
  return Math.max(lower, Math.min(upper, currentValue + deltaValue))
}

interface PropertyDragProps {
  value: number | 'mixed'
  min?: number
  max?: number
  step: number
  track?: boolean | 'rail'
  disabled?: boolean
  onLiveChange?: (next: number) => void
  liveChangeThrottleMs?: number
  onCommit: (next: number) => void
  onClick: () => void
  onCancel?: () => void
}

let activeDrag: (() => void) | null = null

export function cancelActivePropertyDrag(): void {
  activeDrag?.()
}

// Some previews are shared between the inspector and the monitor. Let the editor
// release those overrides on cancel, including a mixed multi-selection.
const cancellations = new Set<() => void>()
export function onPropertyDragCancelled(cancel: () => void): () => void {
  cancellations.add(cancel)
  return () => { cancellations.delete(cancel) }
}

/** A transaction belongs to one gesture, even if the panel disappears during it. */
export function usePropertyEdit<T>(rollback: (handle: T) => void) {
  const edit = useRef<T | null>(null)
  useEffect(() => {
    const cancel = () => {
      const current = edit.current
      edit.current = null
      if (current !== null) rollback(current)
    }
    const unsubscribe = onPropertyDragCancelled(cancel)
    return () => {
      unsubscribe()
      cancel()
    }
  }, [rollback])
  return edit
}

/** Plain fields travel one step per pixel. A slider travels its range over its width. */
export function usePropertyDrag({
  value, min = -Infinity, max = Infinity, step, track = false, disabled,
  onCommit, onClick, onCancel, onLiveChange, liveChangeThrottleMs = LIVE_CHANGE_THROTTLE_MS,
}: PropertyDragProps) {
  const [draft, setDraft] = useState<number | null>(null)
  const [pressed, setPressed] = useState(false)
  const abort = useRef<(() => void) | null>(null)
  // Flushing the previous field may re-render this one with a newer sibling value.
  // Keep the original pointer baseline, but write through the current inspector.
  const latest = useRef({ value, onCommit, onClick, onLiveChange })
  latest.current = { value, onCommit, onClick, onLiveChange }
  useEditedTargetChange(() => abort.current?.())
  useEffect(() => () => abort.current?.(), [])
  useEffect(() => {
    if (disabled) abort.current?.()
  }, [disabled])

  const onPointerDown = (event: ReactPointerEvent<HTMLElement>) => {
    if (disabled || abort.current || !event.isPrimary || event.button !== 0) return
    const target = event.currentTarget
    // Keep native caret positioning and selection once the number is open for typing.
    if (event.target instanceof HTMLInputElement && document.activeElement === event.target) return

    event.preventDefault()
    cancelActivePropertyDrag()
    // A rail press previews immediately, in the same event as the previous field's commit.
    flushSync(storePendingDrafts)
    // Preventing native selection also leaves focus on the previous tab or field.
    // An arrow used to seek during the drag must not change that control too.
    const focused = document.activeElement
    if (focused && focused !== document.body && focused instanceof HTMLElement) focused.blur()
    const { pointerId, clientX } = event
    const bounds = target.getBoundingClientRect()
    const trackWidth = bounds.width
    const baseline = latest.current.value
    const initial = baseline === 'mixed' ? (track ? (min + max) / 2 : 0) : baseline
    let x = clientX
    let raw = initial
    let lastPreview = -Infinity
    let next: number | null = null
    // A live edit can feed its own result back into the inspector (3D transforms).
    // Capture its callbacks before the first preview, after pending fields have flushed.
    let live: typeof latest.current | undefined
    let pending: ReturnType<typeof setTimeout> | undefined

    function preview() {
      pending = undefined
      if (next === null || !onLiveChange) return
      lastPreview = performance.now()
      live ??= latest.current
      live.onLiveChange?.(next)
    }

    function move(e: PointerEvent) {
      if (e.pointerId !== pointerId || e.clientX === x) return
      if (next === null && Math.abs(e.clientX - clientX) <= CLICK_THRESHOLD) return
      const deltaX = e.clientX - x
      x = e.clientX
      raw = track ? computeScrubValue({
        currentValue: raw, deltaX, trackWidth, min, max,
        shiftKey: e.shiftKey, altKey: e.altKey, ctrlKey: e.ctrlKey, metaKey: e.metaKey,
      }) : Math.max(min, Math.min(max, raw + deltaX * step * getScrubMultiplier(e)))
      updateDraft()
    }

    function updateDraft() {
      const base = track === 'rail' ? min : 0
      const rounded = Number((base + Math.round((raw - base) / step) * step).toPrecision(12))
      const limited = Math.max(Math.min(min, initial), Math.min(Math.max(max, initial), rounded))
      next = limited
      setDraft(limited)
      if (!onLiveChange || pending !== undefined) return
      const wait = liveChangeThrottleMs - (performance.now() - lastPreview)
      if (wait <= 0) preview()
      else pending = setTimeout(preview, wait)
    }

    function finish(cancelled: boolean) {
      clearTimeout(pending)
      target.removeEventListener('pointermove', move)
      target.removeEventListener('pointerup', release)
      target.removeEventListener('pointercancel', interrupt)
      target.removeEventListener('lostpointercapture', interrupt)
      window.removeEventListener('keydown', key, true)
      window.removeEventListener('blur', cancel)
      abort.current = null
      if (activeDrag === cancel) activeDrag = null
      if (target.hasPointerCapture(pointerId)) target.releasePointerCapture(pointerId)
      setPressed(false)
      setDraft(null)
      if (next === null) {
        if (!cancelled) latest.current.onClick()
      } else if (cancelled || next === baseline) {
        if (lastPreview !== -Infinity) {
          if (onCancel) onCancel()
          else if (baseline !== 'mixed') live?.onLiveChange?.(baseline)
          for (const reset of cancellations) reset()
        }
      } else {
        const handlers = live ?? latest.current
        handlers.onCommit(next)
      }
    }

    function release(e: PointerEvent) {
      if (e.pointerId !== pointerId) return
      move(e)
      finish(false)
    }
    function cancel() { finish(true) }
    function interrupt(e: PointerEvent) {
      if (e.pointerId === pointerId) cancel()
    }
    function key(e: KeyboardEvent) {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      cancel()
    }

    target.setPointerCapture(pointerId)
    activeDrag = cancel
    abort.current = cancel
    setPressed(true)
    target.addEventListener('pointermove', move)
    target.addEventListener('pointerup', release)
    target.addEventListener('pointercancel', interrupt)
    target.addEventListener('lostpointercapture', interrupt)
    window.addEventListener('keydown', key, true)
    window.addEventListener('blur', cancel)
    if (track === 'rail') {
      const thumb = target.querySelector<HTMLElement>('[role=slider]')
      thumb?.focus({ preventScroll: true })
      if (event.target !== thumb && trackWidth > 0) {
        raw = min + Math.min(1, Math.max(0, (clientX - bounds.left) / trackWidth)) * (max - min)
        updateDraft()
      }
    }
  }

  return { onPointerDown, draft, pressed }
}
