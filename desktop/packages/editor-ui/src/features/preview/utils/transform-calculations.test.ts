import { describe, expect, it } from 'vitest'
import type { GizmoState, Transform } from '../types/gizmo'
import { calculateTransform, prepareScaleStartTransform } from './transform-calculations'
import { buildGizmoTransformCommit } from './gizmo-transform-commit'
import { applyGroupRotation, applyGroupScale, calculateGroupBounds, initializeGroupState } from './group-transform-calculations'
import { resolveGizmoWorldPreviewAsLocal } from './gizmo-world-preview'
import { applyTransformParentBinding, createTransformParentBinding, worldToLocalTransform } from '@/shared/utils/transform-parenting'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { calculateCropFromDrag } from './crop-gizmo'
import { getTransformAnchor, rotatePoint } from './coordinate-transform'

function boxCornerWorld(
  t: Transform,
  u: number,
  v: number,
  canvasWidth: number,
  canvasHeight: number,
): { x: number; y: number } {
  const left = canvasWidth / 2 + t.x - t.width / 2
  const top = canvasHeight / 2 + t.y - t.height / 2
  const anchor = getTransformAnchor(t, canvasWidth, canvasHeight)
  return rotatePoint({ x: left + u * t.width, y: top + v * t.height }, anchor, t.rotation)
}

describe('animated gizmo commits', () => {
  const base = {
    x: 0, y: 0, width: 200, height: 100, anchorX: 40, anchorY: 50,
    rotation: 90, opacity: 1, cornerRadius: 0,
  }
  const item: TimelineItem = {
    id: 'clip', type: 'text', label: 'Test', text: 'Test', color: '#ffffff',
    from: 30, durationInFrames: 100, trackId: 'v1', transform: base,
  }
  const keys: ItemKeyframes = {
    itemId: item.id,
    properties: (['x', 'y', 'rotation'] as const).map((property) => ({
      property,
      keyframes: [
        { id: property + '0', frame: 0, value: 0, easing: 'ease-in-out' },
        { id: property + '1', frame: 40, value: 180, easing: 'linear' },
      ],
    })),
    vectorProperties: [{
      property: 'scale',
      keyframes: [{ id: 'scale', frame: 0, value: { x: 200, y: 200 }, easing: 'linear' }],
    }],
  }
  // Rust rescale_anchor pins the off-centre pivot at 200% scale. The displayed
  // X is 150, the underlying position key is 90, the pivot is at X=30.
  const start = { ...base, x: 150, y: 90, width: 400, height: 200, anchorX: 80, anchorY: 100 }
  const params = { item, itemKeyframes: keys, currentFrame: 50, baseTransform: base, startTransform: start }

  it('moves X alone without inserting linear diamonds on other animated curves', () => {
    const commit = buildGizmoTransformCommit({ ...params, transform: { ...start, x: 175 } })
    expect(commit.autoOps.map(op => op.property)).toEqual(['x'])
    expect(commit.autoOps[0]).toMatchObject({ type: 'add', frame: 20, value: 115 })
    expect(commit.transformProps).toEqual({})
  })

  it.each(['expression', 'link'])('removes the pivot offset when scale is driven by %s', (driver) => {
    const itemKeyframes: ItemKeyframes = {
      ...keys, vectorProperties: [],
      expressions: driver === 'expression'
        ? [{ type: 'expression', targetProperty: 'width', source: 'value * 2', enabled: true }]
        : [],
      propertyLinks: driver === 'link' ? [{
        type: 'link', sourceItemId: 'other', sourceProperty: 'scale', targetProperty: 'scale',
        enabled: true, timeOffsetFrames: 0,
      }] : [],
    }
    const transform = { ...start, x: 175 }
    const commit = buildGizmoTransformCommit({ ...params, itemKeyframes, transform })
    expect(commit.autoOps).toEqual([expect.objectContaining({ property: 'x', value: 115 })])
  })

  it('moves a static pivot on a scaled layer without shifting its image at release', () => {
    const transform = { ...start, x: 130, y: 110, anchorX: 100 }
    const commit = buildGizmoTransformCommit({ ...params, transform, editingAnchor: true })
    expect(commit.transformProps).toEqual({ anchorX: 50 })
    expect(commit.autoOps).toEqual([
      expect.objectContaining({ property: 'x', value: 80 }),
      expect.objectContaining({ property: 'y', value: 110 }),
    ])
    // Applying Rust's anchor offset to the new stored centre yields the preview.
    expect(80 + (50 - 100) - (100 - 200)).toBe(transform.x)
  })

  it('matches Rust when a parent rotates about its offset pivot', () => {
    const parentWorld = { ...base, rotation: 0 }
    const child = { ...base, rotation: 0, x: 100, anchorX: 100 }
    const binding = createTransformParentBinding({ childLocal: child, childWorld: child, parentWorld })
    // Pivot at -60, child 160px to its right. A quarter turn places it 160px below.
    const world = applyTransformParentBinding(child, binding, base)
    expect(world.x).toBeCloseTo(-60)
    expect(world.y).toBeCloseTo(160)
    const local = worldToLocalTransform({ ...world, y: 180 }, binding, base)
    expect(local.x).toBeCloseTo(120)
    expect(local.y).toBeCloseTo(0)
    const mirrored = applyTransformParentBinding(child, binding, { ...parentWorld, flipHorizontal: true })
    expect(mirrored.x).toBeCloseTo(-220)
  })

  it('sends the child preview in local coordinates when its parent is dragged with it', () => {
    const parent = { ...item, id: 'parent' }
    const reference = { ...base, anchorX: 100, rotation: 0 }
    const child = { ...item, transformParent: {
      parentItemId: parent.id, parentReference: reference,
      childLocalReference: reference, childWorldReference: reference,
    } }
    const result = resolveGizmoWorldPreviewAsLocal({
      itemId: child.id, worldPreviewTransform: { ...reference, x: 60 },
      worldPreviews: new Map([[parent.id, { ...reference, x: 60 }]]),
      frame: 50, canvas: { width: 1920, height: 1080, fps: 30 },
      getItem: id => id === parent.id ? { ...parent, transform: reference } : child,
      getKeyframes: () => undefined,
    })
    expect(result.x).toBeCloseTo(0)
  })

  it('resizes around the same image point without keying compensated position twice', () => {
    const startTransform = prepareScaleStartTransform(start, item, keys, undefined)
    const pivot = getTransformAnchor(startTransform, 1920, 1080)
    const corner = boxCornerWorld(startTransform, 1, 1, 1920, 1080)
    const resized = calculateTransform({
      interactionId: 1, mode: 'scale', activeHandle: 'se', startPoint: corner,
      startTransform, currentPoint: corner, shiftKey: false, ctrlKey: false, altKey: false, itemId: item.id,
    }, { x: 2 * corner.x - pivot.x, y: 2 * corner.y - pivot.y }, false, 1920, 1080)
    expect(resized).toMatchObject({ x: 270, y: 90, width: 800, height: 400, anchorX: 160, anchorY: 200 })
    const commit = buildGizmoTransformCommit({ ...params, transform: { ...start, ...resized } })
    expect(commit.autoOps).toEqual([expect.objectContaining({ property: 'scale', value: { x: 400, y: 400 } })])
    expect(commit.transformProps).toEqual({})
  })

  it('rotates a group about its visible centre even with an offset pivot and multiple turns', () => {
    const transform = { ...base, rotation: 450 }
    const layers = new Map([['clip', transform]])
    const before = calculateGroupBounds(layers, 1920, 1080)
    expect(before).toMatchObject({ left: 850, right: 950, top: 500, bottom: 700 })
    const group = initializeGroupState(['clip'], layers, 1920, 1080)
    const after = applyGroupRotation(group, 90, 1920, 1080).get('clip')!
    expect(after.rotation).toBeCloseTo(540)
    const centre = boxCornerWorld(after, 0.5, 0.5, 1920, 1080)
    expect(centre.x).toBeCloseTo(900)
    expect(centre.y).toBeCloseTo(600)
  })

  it('keeps the visible centre stable while scaling a group with an animated pivot', () => {
    const group = initializeGroupState(['clip'], new Map([['clip', start]]), 1920, 1080)
    const after = applyGroupScale(group, 2, 2, 1920, 1080).get('clip')!
    const centre = boxCornerWorld(after, 0.5, 0.5, 1920, 1080)
    expect(centre.x).toBeCloseTo(group.groupCenter.x)
    expect(centre.y).toBeCloseTo(group.groupCenter.y)
  })
})

describe('UI-5 Transform Gizmo scale & Crop Gizmo flip math', () => {
  const canvasW = 1920
  const canvasH = 1080

  it('keeps the opposite edge fixed when scaling a 90°-rotated layer with cornerAnchored=true (edge handle)', () => {
    const start: Transform = {
      x: 100,
      y: 200,
      width: 200,
      height: 100,
      rotation: 90,
      opacity: 1,
    }
    const startPoint = boxCornerWorld(start, 1, 0.5, canvasW, canvasH)
    // At rotation=90°, the local +X ('e' handle) points downward (+Y in canvas space)
    const currentPoint = { x: startPoint.x, y: startPoint.y + 100 }
    const gizmo: GizmoState = {
      interactionId: 1,
      mode: 'scale',
      activeHandle: 'e',
      startPoint,
      startTransform: start,
      currentPoint,
      shiftKey: true, // free scale along edge
      ctrlKey: false,
      altKey: false,
      itemId: 'item-1',
    }

    const next = calculateTransform(gizmo, currentPoint, true, canvasW, canvasH, true)

    expect(next.width).toBeCloseTo(300, 4)
    expect(next.x).toBeCloseTo(start.x, 4)
    expect(next.y).toBeCloseTo(start.y + 50, 4)

    const pinnedBefore = boxCornerWorld(start, 0, 0.5, canvasW, canvasH)
    const pinnedAfter = boxCornerWorld(next, 0, 0.5, canvasW, canvasH)
    expect(pinnedAfter.x).toBeCloseTo(pinnedBefore.x, 4)
    expect(pinnedAfter.y).toBeCloseTo(pinnedBefore.y, 4)
  })

  it('keeps the opposite corner fixed when scaling a 90°-rotated layer proportionally with cornerAnchored=true (corner handle)', () => {
    const start: Transform = {
      x: 50,
      y: -40,
      width: 200,
      height: 100,
      rotation: 90,
      opacity: 1,
    }
    const nwBefore = boxCornerWorld(start, 0, 0, canvasW, canvasH)
    const seBefore = boxCornerWorld(start, 1, 1, canvasW, canvasH)
    // Scale 1.5x away from NW corner
    const currentPoint = {
      x: nwBefore.x + (seBefore.x - nwBefore.x) * 1.5,
      y: nwBefore.y + (seBefore.y - nwBefore.y) * 1.5,
    }
    const gizmo: GizmoState = {
      interactionId: 2,
      mode: 'scale',
      activeHandle: 'se',
      startPoint: seBefore,
      startTransform: start,
      currentPoint,
      shiftKey: false, // maintainAspectRatio=true
      ctrlKey: false,
      altKey: false,
      itemId: 'item-1',
    }

    const next = calculateTransform(gizmo, currentPoint, false, canvasW, canvasH, true)

    expect(next.width).toBeCloseTo(300, 3)
    expect(next.height).toBeCloseTo(150, 3)
    const nwAfter = boxCornerWorld(next, 0, 0, canvasW, canvasH)
    expect(nwAfter.x).toBeCloseTo(nwBefore.x, 3)
    expect(nwAfter.y).toBeCloseTo(nwBefore.y, 3)
  })

  it('keeps the opposite visible corner pinned after moving a reflected pivot', () => {
    const start = {
      x: 40, y: 10, width: 100, height: 50, anchorX: 30, anchorY: 20,
      flipHorizontal: true, flipVertical: true, rotation: 0, opacity: 1,
    }
    const bounds = (t: Transform) => calculateGroupBounds(new Map([['item', t]]), 640, 360)
    expect(bounds(start)).toMatchObject({ left: 270, right: 370, top: 155, bottom: 205 })
    expect(getTransformAnchor(start, 640, 360)).toEqual({ x: 340, y: 185 })
    const currentPoint = { x: 390, y: 215 }
    const resized = calculateTransform({
      interactionId: 1, mode: 'scale', activeHandle: 'se', itemId: 'item',
      startTransform: start, startPoint: { x: 370, y: 205 }, currentPoint,
      shiftKey: false, ctrlKey: false, altKey: false,
    }, currentPoint, false, 640, 360, true)
    expect(bounds(resized)).toMatchObject({ left: 270, right: 390, top: 155, bottom: 215 })
  })

  it('pivots around custom anchor point when scaling a rotated layer with cornerAnchored=false', () => {
    const start: Transform = {
      x: 0,
      y: 0,
      width: 200,
      height: 100,
      anchorX: 40,
      anchorY: 20,
      rotation: 90,
      opacity: 1,
    }
    const anchorBefore = getTransformAnchor(start, canvasW, canvasH)
    const seBefore = boxCornerWorld(start, 1, 1, canvasW, canvasH)
    // Drag SE corner to 2x distance from anchor
    const currentPoint = {
      x: anchorBefore.x + (seBefore.x - anchorBefore.x) * 2,
      y: anchorBefore.y + (seBefore.y - anchorBefore.y) * 2,
    }
    const gizmo: GizmoState = {
      interactionId: 3,
      mode: 'scale',
      activeHandle: 'se',
      startPoint: seBefore,
      startTransform: start,
      currentPoint,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      itemId: 'item-1',
    }

    const next = calculateTransform(gizmo, currentPoint, false, canvasW, canvasH, false)

    expect(next.width).toBeCloseTo(400, 3)
    expect(next.height).toBeCloseTo(200, 3)
    const anchorAfter = getTransformAnchor(next, canvasW, canvasH)
    expect(anchorAfter.x).toBeCloseTo(anchorBefore.x, 3)
    expect(anchorAfter.y).toBeCloseTo(anchorBefore.y, 3)
  })

  it('calculateCropFromDrag negates local deltas when flipHorizontal / flipVertical is true', () => {
    const flippedLeft = calculateCropFromDrag({
      edge: 'left',
      startCrop: { left: 0.1, right: 0, top: 0, bottom: 0 },
      startPoint: { x: 200, y: 100 },
      currentPoint: { x: 150, y: 100 }, // drag left (-50px), which is INWARD on a horizontally-flipped layer
      rotation: 0,
      mediaRect: { x: 0, y: 0, width: 500, height: 500 },
      sourceDimension: 1000,
      flipHorizontal: true,
      flipVertical: false,
    })
    // startInset = 50px, inward drag = +50px -> 100px / 500 = 0.2
    expect(flippedLeft.left).toBeCloseTo(0.2, 4)

    const flippedTop = calculateCropFromDrag({
      edge: 'top',
      startCrop: { left: 0, right: 0, top: 0.1, bottom: 0 },
      startPoint: { x: 100, y: 200 },
      currentPoint: { x: 100, y: 150 }, // drag up (-50px), which is INWARD on a vertically-flipped layer
      rotation: 0,
      mediaRect: { x: 0, y: 0, width: 500, height: 500 },
      sourceDimension: 1000,
      flipHorizontal: false,
      flipVertical: true,
    })
    expect(flippedTop.top).toBeCloseTo(0.2, 4)
  })
})
