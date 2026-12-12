import { describe, expect, it } from 'vitest'
import { beginEditPreviewDrag, clearEditPreviewsAfter } from './edit-preview-drag'
import { useLinkedEditPreviewStore } from './linked-edit-preview-store'
import { useRippleEditPreviewStore } from './ripple-edit-preview-store'
import { useSlipEditPreviewStore } from './slip-edit-preview-store'
import { holdTrimmedItemPreviewAfterMouseUp } from '../hooks/use-timeline-trim'
import { makeTimelineVideoItem } from '../test-helpers'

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

  it('holds both dragged clip and linked partner previews across async edgeTrim until commit settles', async () => {
    const gen = beginEditPreviewDrag()
    const commit = deferred()
    const clip = makeTimelineVideoItem({
      id: 'v1',
      trackId: 't1',
      from: 0,
      durationInFrames: 90,
      sourceStart: 0,
      sourceEnd: 90,
      sourceFps: 30,
      sourceDuration: 300,
    })
    useLinkedEditPreviewStore.getState().setUpdates([{ id: 'a1', from: 10, durationInFrames: 80 }])

    holdTrimmedItemPreviewAfterMouseUp({
      pending: commit.promise,
      handle: 'start',
      deltaFrames: 10,
      isRippleEdit: false,
      itemBeforeCommit: clip,
      itemAfterCommit: clip,
      fps: 30,
    })
    clearEditPreviewsAfter(gen, commit.promise, () => {
      useLinkedEditPreviewStore.getState().clear()
    })

    // While edgeTrim IPC is in flight, both dragged clip and linked partner remain held at dropped bounds.
    expect(useLinkedEditPreviewStore.getState().updatesById['v1']).toMatchObject({
      from: 10,
      durationInFrames: 80,
    })
    expect(useLinkedEditPreviewStore.getState().updatesById['a1']).toMatchObject({
      from: 10,
      durationInFrames: 80,
    })

    // Once Rust projection settles, previews clear cleanly.
    commit.resolve()
    await commit.promise
    await Promise.resolve()
    expect(useLinkedEditPreviewStore.getState().updatesById).toEqual({})

    // Sync fallback (store already mutated before hold) or ripple edit skips linked preview hold.
    const mutatedClip = { ...clip, from: 10, durationInFrames: 80 }
    holdTrimmedItemPreviewAfterMouseUp({
      pending: Promise.resolve(),
      handle: 'start',
      deltaFrames: 10,
      isRippleEdit: false,
      itemBeforeCommit: clip,
      itemAfterCommit: mutatedClip,
      fps: 30,
    })
    expect(useLinkedEditPreviewStore.getState().updatesById).toEqual({})
  })
})
