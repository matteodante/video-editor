import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { TimelineItem } from '@/types/timeline'
import { LAYER_STYLE_KINDS, createLayerStyle } from '@/types/layer-style'
import { getAbsentLayerStyleKinds } from '../../utils/layer-style-edits'
import { getLayerStyleTarget } from '../../utils/layer-style-target'
import { LayerStylesSection } from './layer-styles-section'

// The assertions name translation keys, so `t` returns its key whether or not a store module imported on the way
// has already started i18next.
vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

const clip = {
  id: 'v1',
  type: 'video',
  trackId: 't1',
  from: 0,
  durationInFrames: 60,
  label: 'clip',
  src: 'blob:v',
} as TimelineItem

function render(items: TimelineItem[]): string {
  return renderToStaticMarkup(
    <TooltipProvider>
      <LayerStylesSection items={items} />
    </TooltipProvider>,
  )
}

describe('Layer Styles section', () => {
  it('edits one visual clip at a time', () => {
    expect(getLayerStyleTarget([clip])).toBe(clip)
    expect(getLayerStyleTarget([clip, { ...clip, id: 'v2' } as TimelineItem])).toBeNull()
    expect(getLayerStyleTarget([{ ...clip, type: 'audio' } as TimelineItem])).toBeNull()
    expect(getLayerStyleTarget([{ ...clip, type: 'adjustment' } as TimelineItem])).toBeNull()
    expect(render([clip, { ...clip, id: 'v2' } as TimelineItem])).toBe('')
  })

  it('offers only the kinds the clip has no style of', () => {
    expect(getAbsentLayerStyleKinds([])).toEqual([...LAYER_STYLE_KINDS])
    expect(
      getAbsentLayerStyleKinds([createLayerStyle('ds-1', 'dropShadow'), createLayerStyle('st-1', 'stroke')]),
    ).toEqual(['innerShadow', 'outerGlow', 'innerGlow', 'bevel'])
    const full = LAYER_STYLE_KINDS.map((kind, index) => createLayerStyle(`s-${index}`, kind))
    expect(getAbsentLayerStyleKinds(full)).toEqual([])
    expect(render([{ ...clip, layerStyles: full } as TimelineItem])).not.toContain('layerStyles.add')
    expect(render([clip])).toContain('layerStyles.add')
  })

  it("draws each style with its kind's fields, an enable switch and a remove button", () => {
    const html = render([
      {
        ...clip,
        layerStyles: [
          createLayerStyle('bv-1', 'bevel'),
          { ...createLayerStyle('st-1', 'stroke'), enabled: false },
        ],
      } as TimelineItem,
    ])
    const bevel = html.slice(html.indexOf('layer-style-bevel'), html.indexOf('layer-style-stroke'))
    const stroke = html.slice(html.indexOf('layer-style-stroke'))
    for (const key of ['highlight', 'shadow', 'opacity', 'angle', 'altitude', 'depth', 'size', 'soften']) {
      expect(bevel).toContain(`layerStyles.fields.${key}`)
    }
    expect(bevel).not.toContain('layerStyles.fields.distance')
    expect(bevel).toContain('role="switch"')
    expect(bevel).toContain('aria-checked="true"')
    expect(bevel).toContain('layerStyles.remove')
    for (const key of ['color', 'opacity', 'size', 'position']) {
      expect(stroke).toContain(`layerStyles.fields.${key}`)
    }
    expect(stroke).toContain('aria-checked="false"')
    expect(html).not.toContain('layerStyles.empty')
  })
})
