import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { KeyerMatteControls, LumaKeyPanel } from './keyer-matte-controls'
import {
  DEFAULT_CHROMA_KEY_SETTINGS,
  DEFAULT_LUMA_KEY_SETTINGS,
  EMPTY_ROTO_PROMPTS,
  addRotoPoint,
  computePromptFingerprint,
  formatDownloadSizeMb,
  normalizeChromaKeySettings,
  normalizeLumaKeySettings,
} from './types'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, options?: Record<string, unknown>) =>
    options ? `${key} ${JSON.stringify(options)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

describe('KeyerMatteControls & LumaKeyPanel', () => {
  it('renders Final, Screen Matte, and Status views alongside core matte sliders', () => {
    const html = renderToStaticMarkup(
      <KeyerMatteControls
        settings={{ ...DEFAULT_CHROMA_KEY_SETTINGS, viewMode: 'status', clipBlack: 0.1, edgeChoke: 0.25 }}
        onChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="chroma-key-matte-controls"')
    expect(html).toContain('data-testid="keyer-view-final"')
    expect(html).toContain('data-testid="keyer-view-screenMatte"')
    expect(html).toContain('data-testid="keyer-view-status"')
    expect(html).toContain('data-testid="chroma-clip-black-slider"')
    expect(html).toContain('data-testid="chroma-clip-white-slider"')
    expect(html).toContain('data-testid="chroma-edge-choke-slider"')
    expect(html).toMatch(/<input [^>]*data-testid="chroma-clip-black-value"[^>]*value="10"/)
    expect(html).toMatch(/<input [^>]*data-testid="chroma-edge-choke-value"[^>]*value="25"/)
    expect(html).toContain('roto.keyer.views.status')
  })

  it('renders LumaKeyPanel with thresholds, softness, invert toggle, and view selector', () => {
    const html = renderToStaticMarkup(
      <LumaKeyPanel
        settings={{ ...DEFAULT_LUMA_KEY_SETTINGS, thresholdLow: 0.2, thresholdHigh: 0.7, invert: true, viewMode: 'screenMatte' }}
        onChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="luma-key-panel"')
    expect(html).toContain('data-testid="luma-threshold-low-slider"')
    expect(html).toContain('data-testid="luma-threshold-high-slider"')
    expect(html).toContain('data-testid="luma-softness-slider"')
    expect(html).toMatch(/<input [^>]*data-testid="luma-threshold-low-value"[^>]*value="20"/)
    expect(html).toMatch(/<input [^>]*data-testid="luma-threshold-high-value"[^>]*value="70"/)
    expect(html).toContain('data-testid="luma-invert-switch"')
    expect(html).toContain('data-testid="keyer-view-screenMatte"')
  })

  it('normalizes chroma and luma settings safely without inverting clip bounds', () => {
    const ck = normalizeChromaKeySettings({ clipBlack: 0.8, clipWhite: 0.5, edgeChoke: 2.5 })
    expect(ck.clipWhite).toBeGreaterThan(ck.clipBlack)
    expect(ck.edgeChoke).toBe(1)

    const lk = normalizeLumaKeySettings({ thresholdLow: 0.6, thresholdHigh: 0.2, softness: -0.5 })
    expect(lk.thresholdHigh).toBeGreaterThanOrEqual(lk.thresholdLow)
    expect(lk.softness).toBe(0)
  })

  it('produces distinct deterministic prompt fingerprints on every edit', () => {
    const p1 = addRotoPoint(EMPTY_ROTO_PROMPTS, { x: 0.5, y: 0.5, kind: 'foreground' })
    const p2 = addRotoPoint(p1, { x: 0.2, y: 0.2, kind: 'background' })
    const p3 = { ...p2, featherPx: 4 }
    expect(computePromptFingerprint(p1)).toBe(computePromptFingerprint(p1))
    expect(computePromptFingerprint(p1)).not.toBe(computePromptFingerprint(p2))
    expect(computePromptFingerprint(p2)).not.toBe(computePromptFingerprint(p3))
    expect(formatDownloadSizeMb(155_610_424)).toBe('148 MB')
  })
})
