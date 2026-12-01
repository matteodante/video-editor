import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { AudioMeterPanel } from './audio-meter-panel'

describe('AudioMeterPanel compositor & containment (Bug 4)', () => {
  it('renders meter bars with compositor-only transform (scaleY/translate3d) and layout/style/paint containment', () => {
    const html = renderToStaticMarkup(createElement(AudioMeterPanel))

    expect(html).toContain('contain:layout style paint')
    expect(html).toContain('transform:scaleY(var(--meter-l-scale, 0))')
    expect(html).toContain('transform:scaleY(var(--meter-r-scale, 0))')
    expect(html).toContain('translate3d(0, calc(100% - var(--meter-l-peak, 0%)), 0)')
    expect(html).toContain('translate3d(0, calc(100% - var(--meter-r-peak, 0%)), 0)')
    expect(html).toContain('will-change:transform')
    expect(html).not.toContain('transition-[height]')
    expect(html).not.toContain('transition-[bottom]')
    expect(html).not.toContain('height:var(--meter-')
    expect(html).not.toContain('bottom:calc(var(--meter-')
  })
})
