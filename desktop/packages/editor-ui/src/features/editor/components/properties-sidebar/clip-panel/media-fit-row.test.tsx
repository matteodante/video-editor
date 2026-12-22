import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import { buildSetFitCommand, MediaFitRow } from './media-fit-row'
import { calculateMediaCropLayout, resolveMediaCropFitMode } from '@/shared/utils/media-crop'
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
})
