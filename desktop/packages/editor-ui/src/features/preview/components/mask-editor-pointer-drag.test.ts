import { describe, expect, it } from 'vitest'
import type { MaskVertex } from '@/types/masks'
import type { ShapeItem, VideoItem } from '@/types/timeline'
import type { Transform } from '../types/gizmo'
import {
  canvasToNormPoint,
  dragVerticesByCanvasDelta,
  normToCanvasPoint,
  resolveWorldToLocalMaskTransform,
} from './mask-editor-pointer-drag'
import { fitShapePathToBounds } from '../utils/path-fit'
import {
  applyTransformParentBinding,
  createTransformParentBinding,
} from '@/shared/utils/transform-parenting'

function referenceNormToWorldCanvas(
  pos: readonly [number, number],
  t: Transform,
  canvas: { width: number; height: number },
): [number, number] {
  const left = canvas.width / 2 + t.x - t.width / 2
  const top = canvas.height / 2 + t.y - t.height / 2
  const ax = t.anchorX ?? t.width / 2
  const ay = t.anchorY ?? t.height / 2
  const px = left + ax
  const py = top + ay
  const sx = t.flipHorizontal ? -1 : 1
  const sy = t.flipVertical ? -1 : 1
  const rad = (t.rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  const fx = (pos[0] * t.width - ax) * sx
  const fy = (pos[1] * t.height - ay) * sy
  return [px + fx * cos - fy * sin, py + fx * sin + fy * cos]
}

describe('UI-4 mask editor rotation, anchor, flip, and parenting math', () => {
  const canvas = { width: 1920, height: 1080 }

  it('dragging a vertex by (+20, 0) canvas px on a 90°-rotated, horizontally-flipped mask moves the world vertex by (+20, 0) px', () => {
    const transform: Transform = {
      x: 100,
      y: -50,
      width: 200,
      height: 100,
      anchorX: 40,
      anchorY: 20,
      rotation: 90,
      flipHorizontal: true,
      flipVertical: false,
      opacity: 1,
    }
    const startVertices: MaskVertex[] = [
      { position: [0, 0], inHandle: [0, 0], outHandle: [0, 0] },
      { position: [1, 0], inHandle: [0, 0], outHandle: [0, 0] },
      { position: [1, 1], inHandle: [0, 0], outHandle: [0, 0] },
    ]
    const beforeWorld = referenceNormToWorldCanvas(startVertices[0]!.position, transform, canvas)

    const nextVertices = dragVerticesByCanvasDelta({
      startVertices,
      vertexIndex: 0,
      handleType: null,
      dx: 20,
      dy: 0,
      itemWidth: transform.width,
      itemHeight: transform.height,
      breakTangents: false,
      smoothTangentOnDrag: false,
      rotation: transform.rotation,
      flipHorizontal: transform.flipHorizontal,
      flipVertical: transform.flipVertical,
    })
    const afterWorld = referenceNormToWorldCanvas(nextVertices[0]!.position, transform, canvas)

    expect(afterWorld[0] - beforeWorld[0]).toBeCloseTo(20, 4)
    expect(afterWorld[1] - beforeWorld[1]).toBeCloseTo(0, 4)
  })

  it('fitShapePathToBounds preserves exact world vertex positions for rotated, flipped, custom-anchor paths', () => {
    const baseTransform: Transform = {
      x: 120,
      y: -80,
      width: 200,
      height: 120,
      anchorX: 30,
      anchorY: 90,
      rotation: 45,
      flipHorizontal: true,
      flipVertical: false,
      opacity: 1,
    }
    const vertices: MaskVertex[] = [
      { position: [0.2, 0.1], inHandle: [0, 0], outHandle: [0, 0] },
      { position: [1.3, 0.2], inHandle: [0, 0], outHandle: [0, 0] },
      { position: [0.9, 1.4], inHandle: [0, 0], outHandle: [0, 0] },
    ]
    const beforeWorld = vertices.map((v) =>
      referenceNormToWorldCanvas(v.position, baseTransform, canvas),
    )

    const fitted = fitShapePathToBounds(vertices, baseTransform, {
      anchorX: baseTransform.anchorX,
      anchorY: baseTransform.anchorY,
      flipHorizontal: baseTransform.flipHorizontal,
      flipVertical: baseTransform.flipVertical,
    })
    const fittedTransform: Transform = {
      ...baseTransform,
      x: fitted.transform.x ?? baseTransform.x,
      y: fitted.transform.y ?? baseTransform.y,
      width: fitted.transform.width ?? baseTransform.width,
      height: fitted.transform.height ?? baseTransform.height,
      anchorX: fitted.transform.anchorX ?? baseTransform.anchorX,
      anchorY: fitted.transform.anchorY ?? baseTransform.anchorY,
    }

    const afterWorld = fitted.pathVertices.map((v) =>
      referenceNormToWorldCanvas(v.position, fittedTransform, canvas),
    )

    for (let i = 0; i < beforeWorld.length; i++) {
      expect(afterWorld[i]![0]).toBeCloseTo(beforeWorld[i]![0], 3)
      expect(afterWorld[i]![1]).toBeCloseTo(beforeWorld[i]![1], 3)
    }
  })

  it('normToCanvasPoint and canvasToNormPoint are exact inverses under rotation, flip, and custom anchor', () => {
    const transform: Transform = {
      x: -75,
      y: 130,
      width: 240,
      height: 160,
      anchorX: 50,
      anchorY: 110,
      rotation: 127,
      flipHorizontal: true,
      flipVertical: true,
      opacity: 1,
    }
    const sample: [number, number] = [0.25, 0.8]
    const canvasPt = normToCanvasPoint(sample, transform, canvas)
    const refPt = referenceNormToWorldCanvas(sample, transform, canvas)
    expect(canvasPt[0]).toBeCloseTo(refPt[0], 6)
    expect(canvasPt[1]).toBeCloseTo(refPt[1], 6)

    const back = canvasToNormPoint(canvasPt, transform, canvas)
    expect(back[0]).toBeCloseTo(sample[0], 6)
    expect(back[1]).toBeCloseTo(sample[1], 6)
  })

  it('resolveWorldToLocalMaskTransform converts parented mask world edits back to local space without jumping', () => {
    const parent: VideoItem = {
      id: 'parent-1',
      type: 'video',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Parent',
      mediaId: 'm1',
      src: 'blob:p',
      transform: { x: 200, y: 100, width: 400, height: 300, rotation: 90, opacity: 1 },
    }
    const parentWorld = {
      x: 200,
      y: 100,
      width: 400,
      height: 300,
      anchorX: 200,
      anchorY: 150,
      rotation: 90,
      opacity: 1,
      cornerRadius: 0,
    }
    const childLocal = {
      x: 50,
      y: 25,
      width: 100,
      height: 80,
      anchorX: 50,
      anchorY: 40,
      rotation: 0,
      opacity: 1,
      cornerRadius: 0,
    }
    const binding = createTransformParentBinding({
      childLocal,
      childWorld: childLocal,
      parentItemId: parent.id,
      parentWorld,
    })
    const mask: ShapeItem = {
      id: 'mask-1',
      type: 'shape',
      shapeType: 'path',
      isMask: true,
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Mask',
      fillColor: '#ffffff',
      transform: childLocal,
      transformParent: binding,
    }

    const desiredWorld: Transform = {
      x: 240,
      y: 160,
      width: 120,
      height: 90,
      anchorX: 60,
      anchorY: 45,
      rotation: 90,
      opacity: 1,
      cornerRadius: 0,
    }
    const localCommitted = resolveWorldToLocalMaskTransform({
      item: mask,
      worldTransform: desiredWorld,
      canvas: { width: 1920, height: 1080, fps: 30 },
      frame: 0,
      getItem: (id) => (id === parent.id ? parent : id === mask.id ? mask : undefined),
      getKeyframes: () => undefined,
    })

    // Re-evaluating world from the committed local transform must match desiredWorld (zero jump!)
    const reEvaluatedWorld = applyTransformParentBinding(localCommitted, binding, parentWorld)
    expect(reEvaluatedWorld.x).toBeCloseTo(desiredWorld.x, 4)
    expect(reEvaluatedWorld.y).toBeCloseTo(desiredWorld.y, 4)
    expect(reEvaluatedWorld.width).toBeCloseTo(desiredWorld.width, 4)
    expect(reEvaluatedWorld.height).toBeCloseTo(desiredWorld.height, 4)
  })
})
