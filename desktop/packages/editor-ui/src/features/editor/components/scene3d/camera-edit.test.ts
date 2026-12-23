import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createDefaultCamera3D } from '@/features/editor/deps/preview'
import { useKeyframesStore, useSessionStore } from '@/features/editor/deps/timeline-store'
import type { ItemKeyframes } from '@/types/keyframe'
import { cameraAtPlayhead, commitCamera, planCameraEdit } from './camera-edit'

const real = useSessionStore.getState()
const stored = { ...createDefaultCamera3D('eye'), durationInFrames: 90 }
const at = { stored, frame: 30, canvasWidth: 1800, compositionId: null }
let confirm = () => {}

beforeEach(() => useKeyframesStore.getState().setKeyframes([]))
afterEach(() => {
  confirm()
  useSessionStore.setState({ flush: real.flush, submitTypedCommand: real.submitTypedCommand })
})

describe('camera edits', () => {
  it('writes only what changed', () => {
    const next = { ...stored, dof: { ...stored.dof, blurLevel: 9 } }
    expect(planCameraEdit({ ...at, shown: stored, next })).toEqual({
      operations: [],
      patch: { dof: { blurLevel: 9 } },
    })
  })

  it('keeps the first of two quick edits', () => {
    useSessionStore.setState({
      flush: () => new Promise<void>((resolve) => (confirm = resolve)),
      submitTypedCommand: (() => undefined) as never,
    })
    const moved = { ...stored, position: [50, 0, -1400] as const }
    commitCamera({ ...at, shown: stored, next: moved })
    const again = { ...moved, position: [50, 70, -1400] as const }
    expect(planCameraEdit({ ...at, shown: moved, next: again }).patch).toEqual({
      position: [50, 70, -1400],
    })
    // Another composition may have a camera with the same name.
    expect(
      planCameraEdit({ ...at, compositionId: 'inner', shown: moved, next: again }).patch,
    ).toEqual({ position: [0, 70, -1400] })
  })

  it('gives a keyframed value a keyframe at the playhead and leaves the stored camera alone', () => {
    const keyframe = { id: 'k', frame: 0, value: -1400, easing: 'linear' as const }
    useKeyframesStore
      .getState()
      .setKeyframes([{ itemId: 'eye', properties: [{ property: 'z', keyframes: [keyframe] }] } as ItemKeyframes])
    const plan = planCameraEdit({ ...at, shown: stored, next: { ...stored, position: [0, 0, -900] } })
    expect(plan.patch).toEqual({})
    expect(plan.operations).toMatchObject([{ type: 'add', property: 'z', frame: 30, value: -900 }])
  })

  it('reads the lens in millimetres and writes it in pixels where the engine keeps pixels', () => {
    const zoomed = { ...stored, zoomPx: 1800 }
    const shown = cameraAtPlayhead(zoomed, null, 1800)
    expect(shown.focalLengthMm).toBe(36)
    const next = { ...shown, focalLengthMm: 72 }
    expect(planCameraEdit({ ...at, stored: zoomed, shown, next }).patch).toMatchObject({
      focalLengthMm: 72,
      zoomPx: 3600,
    })
  })
})
