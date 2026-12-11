import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { KeyerMatteControls, LumaKeyPanel } from './keyer-matte-controls'
import { RotoInspector } from './roto-inspector'
import {
  DEFAULT_CHROMA_KEY_SETTINGS,
  DEFAULT_LUMA_KEY_SETTINGS,
  EMPTY_ROTO_PROMPTS,
  addRotoBrushStroke,
  addRotoPoint,
  computePromptFingerprint,
  formatDownloadSizeMb,
  normalizeChromaKeySettings,
  normalizeLumaKeySettings,
  type InpaintProviderContract,
  type RotoModelStatusInfo,
  type RotoProviderContract,
} from './types'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, options?: Record<string, unknown>) =>
    options ? `${key} ${JSON.stringify(options)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

const UNINSTALLED_SAM2: RotoModelStatusInfo = {
  id: 'sam2.1-hiera-tiny',
  label: 'SAM 2.1 Hiera Tiny',
  licence: 'Apache-2.0',
  installed: false,
  missing: ['vision_encoder.onnx'],
  downloadBytes: 155_610_424,
  installedBytes: 0,
}

const INSTALLED_SAM2: RotoModelStatusInfo = {
  ...UNINSTALLED_SAM2,
  installed: true,
  missing: [],
  installedBytes: 155_610_424,
}

const MOCK_ROTO_PROVIDER: RotoProviderContract = {
  id: 'local-sam2-onnx',
  label: 'SAM 2.1 Hiera Tiny',
  downloadModel: async () => INSTALLED_SAM2,
  segmentFrame: async (req) => ({
    mediaId: req.mediaId,
    frame: req.frame,
    width: 1920,
    height: 1080,
    promptHash: 'abc12345',
  }),
  propagate: async () => [],
}

const MOCK_INPAINT_PROVIDER: InpaintProviderContract = {
  id: 'mock-inpaint',
  label: 'Object Remover',
  removeObject: async (req) => ({
    mediaId: req.mediaId,
    startFrame: req.startFrame,
    endFrame: req.endFrame,
    jobId: 'job-1',
  }),
}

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
    expect(html).toContain('roto.keyer.views.status')
  })

  it('renders LumaKeyPanel with thresholds, softness, invert toggle, and view selector', () => {
    const html = renderToStaticMarkup(
      <LumaKeyPanel
        settings={{ ...DEFAULT_LUMA_KEY_SETTINGS, invert: true, viewMode: 'screenMatte' }}
        onChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="luma-key-panel"')
    expect(html).toContain('data-testid="luma-threshold-low-slider"')
    expect(html).toContain('data-testid="luma-threshold-high-slider"')
    expect(html).toContain('data-testid="luma-softness-slider"')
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
})

describe('RotoInspector', () => {
  it('shows opt-in SAM 2 model download prompt when model is not installed and hides inpaint when absent', () => {
    const html = renderToStaticMarkup(
      <RotoInspector
        mediaId="clip-1"
        currentFrame={12}
        startFrame={0}
        endFrame={60}
        prompts={EMPTY_ROTO_PROMPTS}
        activeTool="foreground"
        brushSizePx={24}
        modelStatus={UNINSTALLED_SAM2}
        rotoProvider={MOCK_ROTO_PROVIDER}
        inpaintProvider={null}
        onToolChange={() => {}}
        onBrushSizeChange={() => {}}
        onPromptsChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="roto-model-download-prompt"')
    expect(html).toContain('data-testid="roto-download-model-btn"')
    expect(html).toContain('Apache-2.0')
    expect(html).toContain('148 MB')
    expect(html).not.toContain('data-testid="roto-inpaint-section"')
    expect(html).not.toContain('data-testid="roto-brush-size-row"')
  })

  it('hides download prompt when installed, shows brush size for brush tool, and renders InpaintProvider section', () => {
    let prompts = addRotoPoint(EMPTY_ROTO_PROMPTS, { x: 0.5, y: 0.5, kind: 'foreground' })
    prompts = addRotoBrushStroke(prompts, {
      points: [
        [0.1, 0.2],
        [0.2, 0.3],
      ],
      radiusPx: 18,
      kind: 'background',
    })

    const html = renderToStaticMarkup(
      <RotoInspector
        mediaId="clip-1"
        currentFrame={12}
        startFrame={0}
        endFrame={60}
        prompts={prompts}
        activeTool="brushForeground"
        brushSizePx={32}
        modelStatus={INSTALLED_SAM2}
        rotoProvider={MOCK_ROTO_PROVIDER}
        inpaintProvider={MOCK_INPAINT_PROVIDER}
        onToolChange={() => {}}
        onBrushSizeChange={() => {}}
        onPromptsChange={() => {}}
      />,
    )
    expect(html).not.toContain('data-testid="roto-model-download-prompt"')
    expect(html).toContain('data-testid="roto-brush-size-row"')
    expect(html).toContain('data-testid="roto-inpaint-section"')
    expect(html).toContain('data-testid="roto-inpaint-trigger-btn"')
    expect(html).toContain('Object Remover')
    expect(html).toContain('&quot;fg&quot;:1,&quot;bg&quot;:1')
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
