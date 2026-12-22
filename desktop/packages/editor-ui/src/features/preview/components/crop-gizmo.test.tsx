import type { ComponentProps, MouseEvent as ReactMouseEvent } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import type { ImageItem } from '@/types/timeline'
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

  it('respects image fit modes (cover and stretch) in the crop gizmo', () => {
    const size = { width: 200, height: 200 }
    const renderImage = (fit?: 'contain' | 'cover' | 'stretch') => {
      const item: ImageItem = {
        id: `img-${fit ?? 'default'}`,
        type: 'image',
        trackId: 't1',
        from: 0,
        durationInFrames: 30,
        label: 'photo.png',
        src: '',
        mediaId: 'm-img',
        sourceWidth: 200,
        sourceHeight: 100,
        fit,
        crop: { left: 0.25 },
        transform: { width: 200, height: 200, x: 0, y: 0 },
      }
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
          onCropEnd={vi.fn()}
        />,
      )
      return handles.cropRect
    }

    // Contain letterboxes 200x100 inside 200x200 -> top: 50, height: 100
    expect(renderImage('contain')).toMatchObject({ left: 50, top: 50, width: 150, height: 100 })
    // Stretch fills 200x200 -> top: 0, height: 200, left: 50, width: 150
    expect(renderImage('stretch')).toMatchObject({ left: 50, top: 0, width: 150, height: 200 })
    // Cover scales 200x100 to 400x200 centered (-100..300); left crop 25% of 400 is 100 -> left: 0, top: 0, width: 200, height: 200
    expect(renderImage('cover')).toMatchObject({ left: 0, top: 0, width: 200, height: 200 })
  })
})
