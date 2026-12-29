import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  AeImportSummaryDialog,
  WasmPluginInstallDialog,
  type AeImportReport,
  type WasmPluginDescriptor,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = localeTranslator('en')
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

const SAMPLE_WASM_PLUGIN: WasmPluginDescriptor = {
  id: 'org.editor.wasm.tint_gain',
  name: 'WASM Tint & Gain',
  version: '1.0.0',
  author: 'Community Author',
  description: 'Sandboxed linear RGBA float32 gain and tint effect',
  kind: 'effect',
  abiVersion: 1,
  sha256: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
  byteLen: 4096,
  builtin: false,
  sandbox: {
    zeroFilesystem: true,
    zeroNetwork: true,
    zeroImports: true,
    maxMemoryBytes: 64 * 1024 * 1024,
    maxFuelPerFrame: 50_000_000,
  },
  parameters: [
    { name: 'gain', label: 'Gain', paramType: 'float', min: 0, max: 8, step: 0.05, animatable: true },
    { name: 'tint', label: 'Tint', paramType: 'color', animatable: true },
    { name: 'mix', label: 'Mix', paramType: 'float', min: 0, max: 1, step: 0.01, animatable: true },
  ],
}

const SAMPLE_AE_REPORT: AeImportReport = {
  projectName: 'Hero_Title_3D.aep',
  aeBridgeVersion: '1.0',
  afterEffectsVersion: '25.2.0',
  compositionsImported: 2,
  layersImported: 8,
  layers3d: 5,
  nullLayers: 1,
  textLayers: 1,
  shapeLayers: 1,
  adjustmentLayers: 1,
  masksImported: 1,
  camerasImported: 1,
  lightsImported: 1,
  keyframesImported: 14,
  expressionsImported: 1,
  expressionControlsImported: 1,
  unsupportedEffects: [
    {
      compName: 'Main 3D Comp',
      layerId: 'title-text',
      layerName: 'Hero Title',
      effectName: 'Trapcode Particular',
      matchName: 'tc Particular',
    },
    {
      compName: 'Main 3D Comp',
      layerId: 'grade-adj',
      layerName: 'Master Grade',
      effectName: 'Magic Bullet Looks',
      matchName: 'MBLooks3',
    },
  ],
  warnings: [
    {
      code: 'unsupported_ae_effect',
      severity: 'warning',
      clipId: 'title-text',
      message: 'Unsupported AE effect Trapcode Particular',
    },
  ],
}

describe('WasmPluginInstallDialog', () => {
  it('hides when closed and renders sandbox guarantees, SHA-256 fingerprint, and parameters when open', () => {
    const noop = vi.fn()
    expect(
      renderToStaticMarkup(
        <WasmPluginInstallDialog
          open={false}
          plugin={SAMPLE_WASM_PLUGIN}
          onInstall={noop}
          onCancel={noop}
        />,
      ),
    ).toBe('')

    const html = renderToStaticMarkup(
      <WasmPluginInstallDialog
        open
        plugin={SAMPLE_WASM_PLUGIN}
        onInstall={noop}
        onCancel={noop}
      />,
    )
    expect(html).toContain('role="dialog"')
    expect(html).toContain('data-wasm-install-dialog="true"')
    expect(html).toContain('WASM Tint &amp; Gain')
    expect(html).toContain('0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef')
    expect(html).toContain('Zero host filesystem access')
    expect(html).toContain('Zero network or socket access')
    expect(html).toContain('64 MiB')
    expect(html).toContain('50.0M')
    expect(html).toContain('Gain (float)')
    expect(html).toContain('Install plugin')
  })
})

describe('AeImportSummaryDialog', () => {
  it('renders imported counts, 3D cameras/lights, and unsupported third-party AE plugin warnings', () => {
    const noop = vi.fn()
    expect(
      renderToStaticMarkup(
        <AeImportSummaryDialog open={false} report={SAMPLE_AE_REPORT} onClose={noop} />,
      ),
    ).toBe('')

    const html = renderToStaticMarkup(
      <AeImportSummaryDialog
        open
        report={SAMPLE_AE_REPORT}
        onConfirm={noop}
        onClose={noop}
      />,
    )
    expect(html).toContain('role="dialog"')
    expect(html).toContain('data-ae-import-dialog="true"')
    expect(html).toContain('Hero_Title_3D.aep')
    expect(html).toContain('Trapcode Particular')
    expect(html).toContain('tc Particular')
    expect(html).toContain('Magic Bullet Looks')
    expect(html).toContain('Open project')

    const cleanHtml = renderToStaticMarkup(
      <AeImportSummaryDialog
        open
        report={{ ...SAMPLE_AE_REPORT, unsupportedEffects: [], warnings: [] }}
        onClose={noop}
      />,
    )
    expect(cleanHtml).toContain('data-ae-import-clean="true"')
  })
})
