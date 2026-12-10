import { useLinkedEditPreviewStore } from './linked-edit-preview-store'
import { useRippleEditPreviewStore } from './ripple-edit-preview-store'
import { useRollingEditPreviewStore } from './rolling-edit-preview-store'
import { useSlideEditPreviewStore } from './slide-edit-preview-store'
import { useSlipEditPreviewStore } from './slip-edit-preview-store'
import { useTransitionBreakPreviewStore } from './transition-break-preview-store'

let latestGeneration = 0

/**
 * Starts a drag that writes the shared edit previews and returns its generation. A ripple, roll,
 * slip or slide keeps its previews up after mouseup until the session's result lands, so the next
 * drag can start first: it takes over the previews, and the earlier drag must not clear them.
 */
export function beginEditPreviewDrag(): number {
  useRollingEditPreviewStore.getState().clearPreview()
  useRippleEditPreviewStore.getState().clearPreview()
  useSlipEditPreviewStore.getState().clearPreview()
  useSlideEditPreviewStore.getState().clearPreview()
  useTransitionBreakPreviewStore.getState().clearPreview()
  useLinkedEditPreviewStore.getState().clear()
  latestGeneration += 1
  return latestGeneration
}

/**
 * Runs `clear` once `pending` settles, unless a drag started after the one with `generation`;
 * runs it at once when nothing is pending.
 */
export function clearEditPreviewsAfter(
  generation: number,
  pending: Promise<unknown> | undefined,
  clear: () => void,
): void {
  if (!pending) {
    clear()
    return
  }
  void pending.finally(() => {
    if (generation === latestGeneration) clear()
  })
}
