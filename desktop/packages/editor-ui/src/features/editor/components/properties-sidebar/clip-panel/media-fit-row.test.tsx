import { afterEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import { buildSetFitCommand, MediaFitRow } from './media-fit-row'
import { calculateMediaCropLayout, resolveMediaCropFitMode } from '@/shared/utils/media-crop'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import type { ImageItem, TextItem, TimelineItem, VideoItem } from '@/types/timeline'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

function makeVideo(id: string, fit?: 'contain' | 'cover' | 'stretch'): VideoItem {
  return {
    id,
    type: 'video',
    trackId: 't1',
    from: 0,
    durationInFrames: 30,
    label: 'clip.mp4',
    src: 'clip.mp4',
    sourceWidth: 1920,
    sourceHeight: 1080,
    ...(fit ? { fit } : {}),
  }
}

function makeImage(id: string, fit?: 'contain' | 'cover' | 'stretch'): ImageItem {
  return {
    id,
    type: 'image',
    trackId: 't1',
    from: 0,
    durationInFrames: 30,
    label: 'pic.png',
    src: 'pic.png',
    sourceWidth: 160,
    sourceHeight: 40,
    ...(fit ? { fit } : {}),
  }
}

function makeText(id: string): TextItem {
  return {
    id,
    type: 'text',
    trackId: 't1',
    from: 0,
    durationInFrames: 30,
    label: 'Title',
    text: 'Title',
    color: '#ffffff',
  }
}

function renderRow(items: TimelineItem[]): string {
  return renderToStaticMarkup(
    <TooltipProvider>
      <MediaFitRow items={items} />
    </TooltipProvider>,
  )
}

describe('MediaFitRow and media-crop cover layout', () => {
  it('renders nothing for non-media items and renders the Fit selector for video/image items', () => {
    expect(renderRow([makeText('txt-1')])).toBe('')

    const videoHtml = renderRow([makeVideo('vid-1')])
    expect(videoHtml).toContain('data-testid="media-fit-select"')
    expect(videoHtml).toContain('editor.layoutSection.fitContain')

    const imageHtml = renderRow([makeImage('img-1', 'cover')])
    expect(imageHtml).toContain('editor.layoutSection.fitCover')
  })

  it('shows Mixed placeholder when selected media items have different fit modes', () => {
    const html = renderRow([makeVideo('vid-1', 'contain'), makeImage('img-1', 'cover')])
    expect(html).toContain('editor.layoutSection.fitMixed')
  })

  it('builds typed single and batch setFit commands', () => {
    expect(buildSetFitCommand([], 'cover', null)).toBeNull()
    expect(buildSetFitCommand(['vid-1'], 'cover', null)).toEqual({
      op: 'setFit',
      item_id: 'vid-1',
      fit: 'cover',
    })
    expect(buildSetFitCommand(['vid-1', 'img-1'], 'stretch', 'comp-2')).toEqual({
      op: 'batch',
      composition_id: 'comp-2',
      commands: [
        { op: 'setFit', composition_id: 'comp-2', item_id: 'vid-1', fit: 'stretch' },
        { op: 'setFit', composition_id: 'comp-2', item_id: 'img-1', fit: 'stretch' },
      ],
    })
  })

  it('matches Rust cover clipping in calculateMediaCropLayout and resolveMediaCropFitMode', () => {
    expect(resolveMediaCropFitMode(makeImage('i1'))).toBe('contain')
    expect(resolveMediaCropFitMode(makeImage('i2', 'cover'))).toBe('cover')
    expect(resolveMediaCropFitMode(makeImage('i3', 'stretch'))).toBe('fill')

    const layout = calculateMediaCropLayout(160, 40, 80, 80, undefined, 'cover')
    expect(layout.mediaRect).toEqual({ x: -120, y: 0, width: 320, height: 80 })
    expect(layout.viewportRect).toEqual({ x: 0, y: 0, width: 80, height: 80 })
  })

  afterEach(() => {
    useSessionStore.setState({ lastCommittedDoc: null })
  })

  it('shows Stretch for a plain 3D image without fit and Contain when fast-path is bypassed or on 3D video', () => {
    const img3d = makeImage('img-3d')
    const vid3d = makeVideo('vid-3d')
    useSessionStore.setState({
      lastCommittedDoc: {
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        media: {},
        timeline: {
          tracks: [{ id: 't1', order: 0, visible: true }],
          items: [
            { id: 'img-3d', type: 'image', trackId: 't1', from: 0, durationInFrames: 30, transform3d: { is3d: true } },
            { id: 'vid-3d', type: 'video', trackId: 't1', from: 0, durationInFrames: 30, transform3d: { is3d: true } },
          ],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      } as never,
    })

    // Plain 3D image with no explicit fit fills its box (stretch), matching main.
    expect(renderRow([img3d])).toContain('editor.layoutSection.fitStretch')

    // Explicit fit: contain overrides the legacy 3D fill fallback.
    expect(renderRow([makeImage('img-3d', 'contain')])).toContain('editor.layoutSection.fitContain')

    // 3D video with omitted fit still defaults to contain.
    expect(renderRow([vid3d])).toContain('editor.layoutSection.fitContain')

    // 3D image with crop/cornerRadius/pin/effects falls back to the 2D contain path.
    expect(renderRow([{ ...img3d, crop: { left: 0.1 } }])).toContain('editor.layoutSection.fitContain')
    expect(renderRow([{ ...img3d, transform: { cornerRadius: 8 } }])).toContain('editor.layoutSection.fitContain')

    // 3D image under a color-managed project or an overlapping visible mask also uses contain.
    useSessionStore.setState({
      lastCommittedDoc: {
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30, colorManagement: { config: 'ocio://aces' } },
        media: {},
        timeline: {
          tracks: [{ id: 't1', order: 0, visible: true }],
          items: [
            { id: 'img-3d', type: 'image', trackId: 't1', from: 0, durationInFrames: 30, transform3d: { is3d: true } },
          ],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      } as never,
    })
    expect(renderRow([img3d])).toContain('editor.layoutSection.fitContain')

    useSessionStore.setState({
      lastCommittedDoc: {
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        media: {},
        timeline: {
          tracks: [
            { id: 'm0', order: 0, visible: true },
            { id: 't1', order: 1, visible: true },
          ],
          items: [
            { id: 'mask-1', type: 'shape', isMask: true, trackId: 'm0', from: 0, durationInFrames: 30 },
            { id: 'img-3d', type: 'image', trackId: 't1', from: 0, durationInFrames: 30, transform3d: { is3d: true } },
          ],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      } as never,
    })
    expect(renderRow([img3d])).toContain('editor.layoutSection.fitContain')
  })
})
