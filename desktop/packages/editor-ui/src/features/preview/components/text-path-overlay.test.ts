import { describe, expect, it } from 'vitest'
import {
  buildOverlayBezierPath,
  normToPlayerPoint,
  screenPointToNorm,
} from './text-path-overlay'
import type { CoordinateParams, Transform } from '../types/gizmo'

describe('text-path-overlay coordinates and bezier SVG', () => {
  const params: CoordinateParams = {
    containerRect: {
      left: 100,
      top: 50,
      width: 960,
      height: 540,
      right: 1060,
      bottom: 590,
      x: 100,
      y: 50,
      toJSON: () => ({}),
    } as DOMRect,
    playerSize: { width: 960, height: 540 },
    projectSize: { width: 1920, height: 1080 },
    zoom: -1,
  }

  const box: Transform = {
    x: 40,
    y: -20,
    width: 600,
    height: 200,
    rotation: 25,
    opacity: 1,
    cornerRadius: 0,
  }

  it('round-trips normalized text-box coordinates through rotated player screen space', () => {
    const input: [number, number] = [0.25, 0.75]
    const [playerX, playerY] = normToPlayerPoint(input, box, params)
    const clientX = params.containerRect.left + playerX
    const clientY = params.containerRect.top + playerY
    const back = screenPointToNorm(clientX, clientY, box, params)
    expect(back[0]).toBeCloseTo(input[0], 5)
    expect(back[1]).toBeCloseTo(input[1], 5)
  })

  it('generates SVG cubic path data for open and closed text paths', () => {
    const verts = [
      { position: [0, 0.5] as [number, number], inHandle: [0, 0] as [number, number], outHandle: [0.2, -0.3] as [number, number] },
      { position: [1, 0.5] as [number, number], inHandle: [-0.2, -0.3] as [number, number], outHandle: [0, 0] as [number, number] },
    ]
    const open = buildOverlayBezierPath(verts, false, ([x, y]) => [x * 100, y * 100])
    expect(open).toBe('M 0.00 50.00 C 20.00 20.00, 80.00 20.00, 100.00 50.00')
    const closed = buildOverlayBezierPath(verts, true, ([x, y]) => [x * 100, y * 100])
    expect(closed.endsWith(' Z')).toBe(true)
  })
})
