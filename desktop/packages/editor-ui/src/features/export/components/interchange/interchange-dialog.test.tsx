import type { ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TimelineInterchangeDialog } from './interchange-dialog'
import { InterchangeWarningsSummary } from './interchange-warnings-summary'
import {
  detectInterchangeFormatFromPath,
  formatWarningsReport,
  type InterchangeWarning,
} from './types'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, params?: Record<string, unknown>) =>
    params ? `${key}:${JSON.stringify(params)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

vi.mock('@/components/ui/dialog', () => ({
  Dialog: ({ open, children }: { open: boolean; children?: ReactNode }) =>
    open ? <div>{children}</div> : null,
  DialogContent: ({ children, ...rest }: { children?: ReactNode }) => <div {...rest}>{children}</div>,
  DialogDescription: ({ children }: { children?: ReactNode }) => <p>{children}</p>,
  DialogFooter: ({ children }: { children?: ReactNode }) => <footer>{children}</footer>,
  DialogHeader: ({ children }: { children?: ReactNode }) => <header>{children}</header>,
  DialogTitle: ({ children }: { children?: ReactNode }) => <h2>{children}</h2>,
}))

vi.mock('@/components/ui/select', () => ({
  Select: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  SelectTrigger: ({ children, ...rest }: { children?: ReactNode }) => <div {...rest}>{children}</div>,
  SelectValue: () => null,
  SelectContent: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  SelectItem: ({ children, ...rest }: { children?: ReactNode }) => <div {...rest}>{children}</div>,
}))

vi.mock('@/components/ui/tabs', () => ({
  Tabs: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  TabsList: ({ children, ...rest }: { children?: ReactNode }) => <div {...rest}>{children}</div>,
  TabsTrigger: ({ children, ...rest }: { children?: ReactNode }) => <button {...rest}>{children}</button>,
}))

describe('TimelineInterchangeDialog & helpers', () => {
  it('detects all four editorial interchange extensions', () => {
    expect(detectInterchangeFormatFromPath('/cuts/edit.otio')).toBe('otio')
    expect(detectInterchangeFormatFromPath('/cuts/edit.FCPXML')).toBe('fcpxml')
    expect(detectInterchangeFormatFromPath('/cuts/edit.xml')).toBe('fcpxml')
    expect(detectInterchangeFormatFromPath('/cuts/edit.edl')).toBe('edl')
    expect(detectInterchangeFormatFromPath('/cuts/stems.aaf')).toBe('aaf')
    expect(detectInterchangeFormatFromPath('/cuts/movie.mp4')).toBeNull()
  })

  it('formats structured warnings cleanly for clipboard reporting', () => {
    const warnings: InterchangeWarning[] = [
      {
        code: 'unsupported_effect',
        severity: 'warning',
        trackId: 'track-v1',
        clipId: 'v1',
        message: 'GPU effect gpu-glow omitted',
      },
      {
        code: 'aaf_audio_stems_only',
        severity: 'info',
        message: 'Video tracks omitted in audio-stem AAF',
      },
    ]
    const report = formatWarningsReport(warnings)
    expect(report).toContain('[WARNING] unsupported_effect (track=track-v1, clip=v1): GPU effect gpu-glow omitted')
    expect(report).toContain('[INFO] aaf_audio_stems_only: Video tracks omitted in audio-stem AAF')
  })

  it('renders all four format options and warnings summary in export mode', () => {
    const warnings: InterchangeWarning[] = [
      {
        code: 'unsupported_effect',
        severity: 'warning',
        trackId: 'track-v1',
        clipId: 'clip-1',
        message: 'Third-party effect skipped',
      },
    ]
    const html = renderToStaticMarkup(
      <TimelineInterchangeDialog
        open={true}
        initialMode="export"
        initialFormat="aaf"
        initialWarnings={warnings}
        onClose={vi.fn()}
      />,
    )
    expect(html).toContain('data-testid="interchange-dialog"')
    expect(html).toContain('data-testid="interchange-format-option-otio"')
    expect(html).toContain('data-testid="interchange-format-option-fcpxml"')
    expect(html).toContain('data-testid="interchange-format-option-edl"')
    expect(html).toContain('data-testid="interchange-format-option-aaf"')
    expect(html).toContain('data-testid="interchange-sample-rate-select"')
    expect(html).toContain('data-testid="interchange-embedded-audio-switch"')
    expect(html).toContain('data-testid="interchange-warnings-summary"')
    expect(html).toContain('unsupported_effect')
  })

  it('renders drop-frame and default fps controls for EDL import mode', () => {
    const html = renderToStaticMarkup(
      <TimelineInterchangeDialog
        open={true}
        initialMode="import"
        initialFormat="edl"
        onClose={vi.fn()}
      />,
    )
    expect(html).toContain('data-mode="import"')
    expect(html).toContain('data-testid="interchange-drop-frame-switch"')
    expect(html).toContain('data-testid="interchange-import-fps-select"')
  })

  it('renders nothing for empty warnings list', () => {
    expect(renderToStaticMarkup(<InterchangeWarningsSummary warnings={[]} />)).toBe('')
  })
})
