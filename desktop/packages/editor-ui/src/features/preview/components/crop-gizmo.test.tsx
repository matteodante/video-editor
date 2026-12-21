import type { ComponentProps, MouseEvent as ReactMouseEvent } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { useGizmoStore } from '../stores/gizmo-store'
import type { GizmoHandles } from './gizmo-handles'
import { TransformGizmo } from './transform-gizmo'

let handles: ComponentProps<typeof GizmoHandles>
vi.mock('./gizmo-handles', () => ({
  GizmoHandles: (props: typeof handles) => {
    handles = props
    return null
  },
}))

function setup(overrides: Parameters<typeof makeTimelineVideoItem>[0] = {}) {
  const commit = vi.fn()
  const size = { width: 320, height: 180 }
  const item = makeTimelineVideoItem({
    id: 'clip',
    sourceWidth: size.width,
    sourceHeight: size.height,
    ...overrides,
    transform: { ...size, ...overrides.transform },
  })
  renderToStaticMarkup(
    <TransformGizmo
      item={item}
      coordParams={{
        projectSize: size,
        playerSize: size,
        containerRect: { left: 0, top: 0, ...size } as DOMRect,
        zoom: 1,
      }}
      onTransformStart={vi.fn()}
      onTransformEnd={vi.fn()}
      onCropEnd={commit}
    />,
  )
  const frames = new Map<number, FrameRequestCallback>()
  let id = 0
  vi.stubGlobal('requestAnimationFrame', (fn: FrameRequestCallback) => {
    frames.set(++id, fn)
    return id
  })
  vi.stubGlobal('cancelAnimationFrame', (key: number) => frames.delete(key))
  vi.stubGlobal('window', Object.assign(new EventTarget(), { setTimeout: vi.fn() }))
  vi.stubGlobal('document', { body: { style: { cursor: '' } } })
  const flush = () => {
    for (const [key, fn] of frames) {
      frames.delete(key)
      fn(0)
    }
  }
  return { commit, flush }
}

function start(edge: 'left' | 'top') {
  handles.onCropStart!(edge, {
    clientX: 0,
    clientY: 0,
    preventDefault: vi.fn(),
    stopPropagation: vi.fn(),
  } as unknown as ReactMouseEvent)
}

function move(event: 'mousemove' | 'mouseup', clientX: number, clientY: number) {
  window.dispatchEvent(Object.assign(new Event(event), { clientX, clientY }))
}

afterEach(() => {
  vi.unstubAllGlobals()
  useGizmoStore.getState().clearPreview()
})

describe('crop handle interaction', () => {
  it('displays and drags the visible left handle of a mirrored clip', () => {
    const { commit } = setup({ transform: { flipHorizontal: true }, crop: { left: 0.25 } })
    expect(handles.cropRect).toMatchObject({ left: 0, width: 240 })
    start('left')
    move('mouseup', 32, 0)
    expect(commit).toHaveBeenCalledWith('right', 0.1)
  })

  it('reflects around the actual anchor on a vertical flip', () => {
    const { commit } = setup({
      transform: { flipVertical: true, anchorY: 80 },
      crop: { top: 0.25 },
    })
    expect(handles.cropRect).toMatchObject({ top: -20, height: 135 })
    start('top')
    move('mouseup', 0, 18)
    expect(commit).toHaveBeenCalledWith('bottom', 0.1)
  })

  it('does not round a fractional inset on a click without dragging', () => {
    const { commit } = setup({ crop: { left: 10.25 / 320 } })
    start('left')
    move('mouseup', 0, 0)
    expect(commit).not.toHaveBeenCalled()
  })

  it('drops the released crop without reverting a subsequent edit', () => {
    const { flush } = setup()
    start('left')
    move('mouseup', 32, 0)
    useGizmoStore.getState().setPropertiesPreviewNew({ clip: { fadeIn: 3 } })
    flush()
    expect(useGizmoStore.getState().preview?.clip?.properties).toEqual({ fadeIn: 3 })
  })

  it('cancels on focus loss and preserves independent live properties', () => {
    const { commit, flush } = setup()
    start('left')
    move('mousemove', 32, 0)
    flush()
    expect(useGizmoStore.getState().preview?.clip?.properties?.crop?.left).toBe(0.1)
    useGizmoStore.getState().setPropertiesPreviewNew({ clip: { fadeIn: 3 } })
    window.dispatchEvent(new Event('blur'))
    move('mouseup', 48, 0)
    expect(commit).not.toHaveBeenCalled()
    expect(useGizmoStore.getState().preview?.clip?.properties).toEqual({ fadeIn: 3 })
  })
})
