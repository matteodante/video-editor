import { describe, expect, it } from 'vitest'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { cornerPinGeometry } from '../hooks/use-corner-pin-geometry'
import type { TimelineItemCornerPin } from '@/types/timeline'
import {
  resolveCornerPinForSize,
  resolveCornerPinTargetRect,
  withCornerPinReferenceSize,
} from '../deps/composition-runtime'
import { useCornerPinStore } from '../stores/corner-pin-store'
import { cornerPosition, dragCorner } from './corner-pin-coordinates'

const canvas = { width: 320, height: 180 }
const transform = { x: 0, y: 0, width: 160, height: 160, rotation: 90, opacity: 1 }
const target = resolveCornerPinTargetRect(160, 160, { sourceWidth: 320, sourceHeight: 180 })
const pin: TimelineItemCornerPin = {
  topLeft: [20, 10], topRight: [0, 0], bottomRight: [-4, -5], bottomLeft: [0, 0],
}

describe('Corner pin media coordinates', () => {
  it('uses the contained picture before the turn, as in compose::tests::xform7', () => {
    expect(target).toEqual({ x: 0, y: 35, width: 160, height: 90 })
    expect(cornerPosition('topLeft', pin, target, transform, canvas)).toEqual([expect.closeTo(195, 8), expect.closeTo(30, 8)])
    expect(cornerPosition('bottomRight', pin, target, transform, canvas)).toEqual([expect.closeTo(120, 8), expect.closeTo(166, 8)])
  })

  it('uses the parented world box, frame-relative animated crop and live crop override', () => {
    const item = makeTimelineVideoItem({
      sourceWidth: 320, sourceHeight: 180, from: 12, fit: 'cover',
      transform: { width: 120, height: 60 },
      cornerPin: withCornerPinReferenceSize(pin, 160, 90),
    })
    const world = {
      ...transform, ...canvas, x: 10, y: 8, rotation: 0, flipVertical: true,
      anchorX: 160, anchorY: 90, cornerRadius: 0,
    }
    const result = cornerPinGeometry(item, 22, world, {
      itemId: item.id,
      properties: [{ property: 'cropLeft', keyframes: [
        { id: 'a', frame: 0, value: 0, easing: 'linear' },
        { id: 'b', frame: 20, value: 128, easing: 'linear' },
      ] }],
    })
    expect(result.target).toEqual({ x: 64, y: 0, width: 256, height: 180 })
    expect(result.pin.topLeft).toEqual([32, 20])
    expect(cornerPosition('topLeft', result.pin, result.target, world, canvas)).toEqual([106, 168])
    const live = cornerPinGeometry(item, 22, world, undefined, { properties: { crop: { right: .25 } } })
    expect(live.target).toEqual({ x: 0, y: 0, width: 240, height: 180 })
  })

  it('reflects about an explicit pivot before rotating', () => {
    const t = { ...transform, anchorX: 40, anchorY: 20, flipHorizontal: true }
    expect(cornerPosition('topLeft', pin, target, t, canvas)).toEqual([95, 50])
  })

  for (const flipHorizontal of [false, true]) {
    for (const flipVertical of [false, true]) {
      it('keeps the original grab offset with flips ' + [flipHorizontal, flipVertical], () => {
        const t = { ...transform, anchorX: 40, anchorY: 20, flipHorizontal, flipVertical }
        const start = { startX: 42, startY: 18, scale: .5, transform: t, handle: 'bottomLeft' as const, pin }
        expect(dragCorner(start, 42, 18)).toBe(pin)
        const next = dragCorner(start, 51, 15)
        const [x, y] = cornerPosition(start.handle, pin, target, t, canvas)
        const [afterX, afterY] = cornerPosition(start.handle, next, target, t, canvas)
        expect(afterX - x).toBeCloseTo(18)
        expect(afterY - y).toBeCloseTo(-6)
        expect(next.topLeft).toBe(pin.topLeft)
      })
    }
  }

  it('preserves the evaluated size when the live document supplies a static fallback', () => {
    const original = withCornerPinReferenceSize(pin, 80, 45)
    const scaled = resolveCornerPinForSize(original, target.width, target.height)!
    const draft = withCornerPinReferenceSize(scaled, target.width, target.height)
    const preview = withCornerPinReferenceSize(draft, 80, 45)
    expect(preview).toEqual(draft)
    expect(preview.topLeft).toEqual([40, 20])
    expect(preview.bottomRight).toEqual([-8, -10])
  })

  it('allows a field preview without entering canvas mode and clears the transient owner', () => {
    const store = useCornerPinStore
    store.getState().stopEditing()
    store.getState().setPreview('video', pin)
    expect(store.getState()).toMatchObject({ isEditing: false, editingItemId: 'video', previewCornerPin: pin })
    store.getState().clearPreview()
    expect(store.getState()).toMatchObject({ editingItemId: null, previewCornerPin: null })
    store.getState().startEditing('video')
    store.getState().setDragging('topLeft')
    store.getState().setPreview('video', pin)
    store.getState().clearPreview()
    expect(store.getState()).toMatchObject({
      editingItemId: 'video', isEditing: true, draggingHandle: null, previewCornerPin: null,
    })
    store.getState().stopEditing()
  })
})
