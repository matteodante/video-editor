import { beforeEach, describe, expect, it, vi } from 'vitest'
import { usePlaybackStore } from '@/shared/state/playback'
import { createMasterFaderDragController } from './master-strip'

describe('MasterStrip drag controller', () => {
  beforeEach(() => {
    usePlaybackStore.getState().setMasterBusDb(-6)
  })

  it('restores the pre-drag masterBusDb on pointercancel without committing', () => {
    const commitDb = vi.fn()
    const drag = createMasterFaderDragController({
      getCommittedDb: () => usePlaybackStore.getState().masterBusDb,
      setLiveDb: (db) => usePlaybackStore.getState().setMasterBusDb(db),
      commitDb,
    })

    drag.start(-18)
    expect(usePlaybackStore.getState().masterBusDb).toBe(-18)

    drag.move(-30)
    expect(usePlaybackStore.getState().masterBusDb).toBe(-30)

    drag.cancel()
    expect(usePlaybackStore.getState().masterBusDb).toBe(-6)
    expect(commitDb).not.toHaveBeenCalled()
    expect(drag.isDragging()).toBe(false)
  })

  it('commits the final dragged dB once on pointerup', () => {
    const commitDb = vi.fn()
    const drag = createMasterFaderDragController({
      getCommittedDb: () => usePlaybackStore.getState().masterBusDb,
      setLiveDb: (db) => usePlaybackStore.getState().setMasterBusDb(db),
      commitDb,
    })

    drag.start(-12)
    drag.move(-15.5)
    drag.finish()

    expect(commitDb).toHaveBeenCalledTimes(1)
    expect(commitDb).toHaveBeenCalledWith(-15.5)
    expect(drag.isDragging()).toBe(false)
  })
})
