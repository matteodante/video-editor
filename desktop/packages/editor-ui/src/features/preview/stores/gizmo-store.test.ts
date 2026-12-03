import { beforeEach, describe, expect, it } from 'vitest'
import { useGizmoStore } from './gizmo-store'

describe('useGizmoStore edge and free resize deformation', () => {
  beforeEach(() => {
    useGizmoStore.getState().setCanvasSize(1080, 1920)
    useGizmoStore.getState().setSnappingEnabled(false)
    useGizmoStore.getState().cancelInteraction()
  })

  const baseTransform = {
    x: 0,
    y: 0,
    width: 400,
    height: 200,
    rotation: 0,
    opacity: 1,
    cornerRadius: 0,
  }

  it('deforms freely along one axis on edge handles without Shift and locks with Shift', () => {
    useGizmoStore.getState().startScale('clip-1', 'e', { x: 740, y: 960 }, baseTransform, 'video')
    useGizmoStore.getState().updateInteraction({ x: 840, y: 960 }, false)
    const edgeFree = useGizmoStore.getState().previewTransform!
    expect(edgeFree.width).toBe(600)
    expect(edgeFree.height).toBe(200)
    expect(edgeFree.aspectRatioLocked).toBe(false)

    // Holding Shift while dragging an edge handle locks aspect ratio.
    useGizmoStore.getState().updateInteraction({ x: 840, y: 960 }, true)
    const edgeLocked = useGizmoStore.getState().previewTransform!
    expect(edgeLocked.width).toBe(600)
    expect(edgeLocked.height).toBe(300)
    expect(edgeLocked.aspectRatioLocked).toBeUndefined()
  })

  it('scales proportionally on corner handles without Shift and stretches freely when Shift is held', () => {
    useGizmoStore.getState().startScale('clip-1', 'se', { x: 740, y: 1060 }, baseTransform, 'video')
    useGizmoStore.getState().updateInteraction({ x: 840, y: 1260 }, false)
    const cornerLocked = useGizmoStore.getState().previewTransform!
    expect(Math.round(cornerLocked.width / cornerLocked.height)).toBe(2)
    expect(cornerLocked.aspectRatioLocked).toBeUndefined()

    useGizmoStore.getState().updateInteraction({ x: 840, y: 1260 }, true)
    const cornerFree = useGizmoStore.getState().previewTransform!
    expect(cornerFree.width).toBe(600)
    expect(cornerFree.height).toBe(600)
    expect(cornerFree.aspectRatioLocked).toBe(false)
  })
})
