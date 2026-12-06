import { describe, expect, it } from 'vitest'
import type { GizmoState, Transform } from '../types/gizmo'
import { calculateTransform } from './transform-calculations'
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
