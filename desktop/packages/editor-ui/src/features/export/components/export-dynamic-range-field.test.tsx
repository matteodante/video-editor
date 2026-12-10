import type { ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import type { ExportDynamicRange } from '../utils/export-dynamic-range'
import { ExportDynamicRangeField } from './export-dynamic-range-field'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

// The select records its props and draws every item, so the markup shows what it would offer.
const selects: Array<{ value: string; onValueChange: (value: string) => void }> = []
vi.mock('@/components/ui/select', () => ({
  Select: (props: { value: string; onValueChange: (value: string) => void; children?: ReactNode }) => {
    selects.push(props)
    return <div>{props.children}</div>
  },
  SelectTrigger: ({ children, ...rest }: { children?: ReactNode }) => <div {...rest}>{children}</div>,
  SelectValue: () => null,
  SelectContent: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  SelectItem: ({ children, value: _value, ...rest }: { children?: ReactNode; value: string }) => (
    <div {...rest}>{children}</div>
  ),
}))

function render(options: readonly ExportDynamicRange[], value: ExportDynamicRange = 'sdr') {
  selects.length = 0
  const onChange = vi.fn()
  const html = renderToStaticMarkup(
    <ExportDynamicRangeField options={options} value={value} onChange={onChange} />,
  )
  return { html, onChange }
}

describe('ExportDynamicRangeField', () => {
  it('is absent when SDR is the only range', () => {
    expect(render(['sdr']).html).toBe('')
    expect(selects).toHaveLength(0)
  })

  it('lists SDR and only the HDR transfers it is given', () => {
    const { html } = render(['sdr', 'pq'])
    expect(html).toContain('data-testid="export-dynamic-range-select"')
    expect(html).toContain('colorManagement.export.dynamicRange')
    expect(html).toContain('data-value="sdr"')
    expect(html).toContain('data-value="pq"')
    expect(html).not.toContain('data-value="hlg"')
    expect(html).toContain('colorManagement.export.pq')
  })

  it('reports the chosen range, and ignores a value it does not list', () => {
    const { onChange } = render(['sdr', 'pq', 'hlg'], 'pq')
    expect(selects[0]!.value).toBe('pq')

    selects[0]!.onValueChange('hlg')
    expect(onChange).toHaveBeenCalledWith('hlg')
    selects[0]!.onValueChange('dolby-vision')
    expect(onChange).toHaveBeenCalledTimes(1)
  })
})
