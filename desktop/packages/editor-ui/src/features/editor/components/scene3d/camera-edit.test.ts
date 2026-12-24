import { afterEach, describe, expect, it } from 'vitest'
import { useAutoKeyframeStore } from '@/features/keyframes/stores/auto-keyframe-store'
import { cameraAtPlayhead, cameraEditCommands, frameInCamera } from './camera-edit'
import { hydrateCamera3D } from './hydrate-scene'

const shown = {
  ...hydrateCamera3D({ id: 'eye', from: 10, durationInFrames: 90, zoomPx: 1800 })!,
  focalLengthMm: 36,
}
const at = { shown, frame: 30, canvasWidth: 1800, compositionId: null }
const seen = { camera: shown, frame: 30, evaluated: null, keyframes: undefined, canvasWidth: 1800 }

afterEach(() => useAutoKeyframeStore.getState().reset())

describe('camera edits', () => {
  it('steers only the axis that changed', () => {
    const [x, y] = shown.position
    expect(cameraEditCommands({ ...at, next: { ...shown, position: [x, y, -900] } })).toEqual([
      {
        op: 'steerCamera',
        camera_id: 'eye',
        frame: 30,
        move: { type: 'place', position: [null, null, -900] },
        keyed: [],
      },
    ])
    expect(cameraEditCommands({ ...at, next: { ...shown } })).toEqual([])
  })

  it('names the lanes whose automatic keyframes are on', () => {
    useAutoKeyframeStore.getState().setAutoKeyframeEnabled('eye', 'pointOfInterestX', true)
    useAutoKeyframeStore.getState().setAutoKeyframeEnabled('other', 'z', true)
    const [command] = cameraEditCommands({
      ...at,
      next: { ...shown, pointOfInterest: [40, ...shown.pointOfInterest.slice(1)] as never },
    })
    expect(command).toMatchObject({
      move: { type: 'place', pointOfInterest: [40, null, null] },
      keyed: ['pointOfInterestX'],
    })
  })

  it('writes on the nearest frame of the camera when the playhead is outside it', () => {
    expect([0, 10, 99, 100, 500].map((frame) => frameInCamera(shown, frame))).toEqual([
      10, 10, 99, 99, 99,
    ])
    const next = { ...shown, rotation: [0, 15, 0] as const }
    expect(cameraEditCommands({ ...at, frame: 500, next })).toMatchObject([{ frame: 99 }])
  })

  it('reads the lens in millimetres and writes it in pixels', () => {
    expect(cameraAtPlayhead(seen).focalLengthMm).toBe(36)
    const evaluated = { properties: { cameraZoom: 3600, pointOfInterestY: 12.3456 } } as never
    const answered = cameraAtPlayhead({ ...seen, evaluated })
    expect(answered.focalLengthMm).toBe((3600 * shown.filmSizeMm) / 1800)
    expect(answered.pointOfInterest[1]).toBe(12.346)
    expect(cameraEditCommands({ ...at, next: { ...shown, focalLengthMm: 72 } })).toMatchObject([
      { op: 'steerCamera', move: { type: 'place', zoomPx: (1800 * 72) / shown.filmSizeMm } },
    ])
  })

  it('reads the keyframes, not the stored value, until the engine answers', () => {
    const keyframes = {
      itemId: 'eye',
      properties: [
        {
          property: 'z' as const,
          keyframes: [
            { id: 'a', frame: 10, value: -100, easing: 'linear' as const },
            { id: 'b', frame: 30, value: -300, easing: 'linear' as const },
          ],
        },
      ],
    }
    expect(cameraAtPlayhead({ ...seen, keyframes }).position).toEqual([
      shown.position[0],
      shown.position[1],
      -200,
    ])
  })

  it('sends what no keyframe can hold through updateCamera, in the same list', () => {
    const next = {
      ...shown,
      mode: 'oneNode' as const,
      parentId: 'layer',
      durationInFrames: 120,
      dof: { ...shown.dof, enabled: !shown.dof.enabled, blurLevel: 3 },
    }
    expect(cameraEditCommands({ ...at, compositionId: 'inner', next })).toEqual([
      {
        op: 'steerCamera',
        composition_id: 'inner',
        camera_id: 'eye',
        frame: 30,
        move: { type: 'place', blurLevel: 3 },
        keyed: [],
      },
      {
        op: 'updateCamera',
        composition_id: 'inner',
        camera_id: 'eye',
        patch: {
          mode: 'oneNode',
          parentId: 'layer',
          durationInFrames: 120,
          dof: { enabled: !shown.dof.enabled },
        },
      },
    ])
  })
})
