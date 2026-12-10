import { describe, expect, it } from 'vitest'
import { beginEditPreviewDrag, clearEditPreviewsAfter } from './edit-preview-drag'
import { useLinkedEditPreviewStore } from './linked-edit-preview-store'
import { useRippleEditPreviewStore } from './ripple-edit-preview-store'
import { useSlipEditPreviewStore } from './slip-edit-preview-store'

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((done) => {
    resolve = done
  })
  return { promise, resolve }
}

const slipPreview = { itemId: 'b', trackId: 'v1', slipDelta: 4 }
const clearSlip = () => useSlipEditPreviewStore.getState().clearPreview()

describe('edit preview drags', () => {
  it('keeps the previews of a drag that started while an earlier commit was pending', async () => {
    const ripple = beginEditPreviewDrag()
    const rippleCommit = deferred()
    let rippleCleared = false
    clearEditPreviewsAfter(ripple, rippleCommit.promise, () => {
      rippleCleared = true
      useRippleEditPreviewStore.getState().clearPreview()
      useLinkedEditPreviewStore.getState().clear()
    })

    beginEditPreviewDrag()
    useSlipEditPreviewStore.getState().setPreview(slipPreview)
    useLinkedEditPreviewStore.getState().setUpdates([{ id: 'b-linked', sourceStart: 4 }])
    rippleCommit.resolve()
    await rippleCommit.promise
    await Promise.resolve()

    expect(rippleCleared).toBe(false)
    expect(useSlipEditPreviewStore.getState()).toMatchObject({ itemId: 'b', slipDelta: 4 })
    expect(useLinkedEditPreviewStore.getState().updatesById['b-linked']).toMatchObject({ sourceStart: 4 })
  })

  it('clears its own previews once its commit settles when no drag started since', async () => {
    const slip = beginEditPreviewDrag()
    useSlipEditPreviewStore.getState().setPreview(slipPreview)
    const commit = deferred()
    clearEditPreviewsAfter(slip, commit.promise, clearSlip)
    expect(useSlipEditPreviewStore.getState().itemId).toBe('b')

    commit.resolve()
    await commit.promise
    await Promise.resolve()

    expect(useSlipEditPreviewStore.getState().itemId).toBeNull()
  })

  it('clears at once with nothing pending, and a new drag takes over leftover previews', () => {
    const first = beginEditPreviewDrag()
    useSlipEditPreviewStore.getState().setPreview(slipPreview)
    clearEditPreviewsAfter(first, undefined, clearSlip)
    expect(useSlipEditPreviewStore.getState().itemId).toBeNull()

    useSlipEditPreviewStore.getState().setPreview(slipPreview)
    useLinkedEditPreviewStore.getState().setUpdates([{ id: 'left-over', from: 3 }])
    beginEditPreviewDrag()
    expect(useSlipEditPreviewStore.getState().itemId).toBeNull()
    expect(useLinkedEditPreviewStore.getState().updatesById).toEqual({})
  })
})
