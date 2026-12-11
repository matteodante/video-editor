import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator, localeTree } from '@/i18n/test-locale-trees'
import {
  buildAddAudioPluginCommand,
  buildBypassAudioPluginCommand,
  buildRemoveAudioPluginCommand,
  buildReorderAudioPluginsCommand,
  buildSetAudioPluginParamCommand,
  formatPdcLatencyMs,
  moveSlotInOrder,
  PluginCrashBanner,
  PluginInsertRack,
  PluginScannerDialog,
  totalActiveStripLatency,
  type AudioPluginCrashEvent,
  type AudioPluginSlotView,
  type ScannedAudioPlugin,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = localeTranslator('en')
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

function collectLeafStrings(obj: unknown, prefix = ''): Record<string, string> {
  if (typeof obj !== 'object' || obj === null || Array.isArray(obj)) return {}
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(obj)) {
    const key = prefix ? `${prefix}.${k}` : k
    if (typeof v === 'string') {
      out[key] = v
    } else if (typeof v === 'object' && v !== null) {
      Object.assign(out, collectLeafStrings(v, key))
    }
  }
  return out
}

function extractPlaceholders(text: string): string[] {
  return Array.from(text.matchAll(/\{\{(\w+)\}\}/g), (m) => m[1] ?? '').sort()
}

const SAMPLE_PLUGIN: ScannedAudioPlugin = {
  id: 'org.example.eq',
  name: 'Pro EQ',
  vendor: 'Audio Lab',
  version: '1.2.0',
  format: 'clap',
  path: '/plugins/pro-eq.clap',
  category: 'audio-effect',
  hasGui: true,
  initialLatencySamples: 1024,
  parameters: [
    {
      id: 0,
      name: 'Output Gain',
      min: 0,
      max: 2,
      defaultValue: 1,
      unit: 'x',
      automatable: true,
    },
  ],
}

const SAMPLE_SLOT: AudioPluginSlotView = {
  id: 'plugin-1',
  pluginId: SAMPLE_PLUGIN.id,
  name: SAMPLE_PLUGIN.name,
  format: 'clap',
  path: SAMPLE_PLUGIN.path,
  bypassed: false,
  reportedLatencySamples: 1024,
  parameters: { 0: 1.0 },
  paramDescriptors: SAMPLE_PLUGIN.parameters,
  runtimeState: { state: 'ready' },
  guiOpen: false,
}

describe('audio plugin locales (all 10 languages)', () => {
  it('defines every audioPlugins key with matching interpolation placeholders across all 10 locales', () => {
    const enTree = localeTree('en')
    const enLeaves = collectLeafStrings(enTree.audioPlugins, 'audioPlugins')
    const enKeys = Object.keys(enLeaves).sort()
    expect(enKeys.length).toBeGreaterThanOrEqual(35)

    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const tree = localeTree(lang)
      const leaves = collectLeafStrings(tree.audioPlugins, 'audioPlugins')
      expect(Object.keys(leaves).sort(), `locale ${lang} key parity`).toEqual(enKeys)
      for (const key of enKeys) {
        const val = leaves[key]
        expect(val && val.trim().length > 0, `${lang}:${key} non-empty`).toBe(true)
        expect(
          extractPlaceholders(val ?? ''),
          `${lang}:${key} interpolation placeholders`,
        ).toEqual(extractPlaceholders(enLeaves[key] ?? ''))
      }
    }
  })
})

describe('audio plugin command builders and PDC math', () => {
  it('builds Session commands and computes active latency excluding bypassed/crashed slots', () => {
    const addCmd = buildAddAudioPluginCommand('track-1', SAMPLE_PLUGIN, [SAMPLE_SLOT])
    expect(addCmd.op).toBe('addAudioPlugin')
    expect(addCmd.slot.id).toBe('plugin-2')
    expect(addCmd.slot.parameters).toEqual({ 0: 1 })

    expect(buildRemoveAudioPluginCommand('track-1', 'plugin-1')).toEqual({
      op: 'removeAudioPlugin',
      strip_id: 'track-1',
      slot_id: 'plugin-1',
    })
    expect(buildBypassAudioPluginCommand('track-1', 'plugin-1', true).bypassed).toBe(true)
    expect(buildSetAudioPluginParamCommand('track-1', 'plugin-1', 0, 0.5).value).toBe(0.5)

    const second: AudioPluginSlotView = { ...SAMPLE_SLOT, id: 'plugin-2', reportedLatencySamples: 512 }
    const reordered = moveSlotInOrder([SAMPLE_SLOT, second], 'plugin-2', 'up')
    expect(reordered).toEqual(['plugin-2', 'plugin-1'])
    expect(buildReorderAudioPluginsCommand('track-1', reordered).order).toEqual([
      'plugin-2',
      'plugin-1',
    ])

    expect(formatPdcLatencyMs(1024, 48_000)).toBe('21.3')
    expect(
      totalActiveStripLatency([
        SAMPLE_SLOT,
        { ...second, bypassed: true },
        {
          ...second,
          id: 'plugin-3',
          runtimeState: { state: 'crashed', reason: 'SIGSEGV', crashCount: 1 },
        },
      ]),
    ).toBe(1024)
  })
})

describe('PluginCrashBanner', () => {
  it('renders crashed plugin details, reload action, and hides when empty', () => {
    const noop = vi.fn()
    expect(renderToStaticMarkup(<PluginCrashBanner events={[]} onReload={noop} onDismiss={noop} />)).toBe('')

    const events: AudioPluginCrashEvent[] = [
      {
        stripId: 'track-2',
        stripName: 'Dialogue',
        slotId: 'plugin-1',
        pluginId: 'org.example.faulty',
        pluginName: 'Faulty Comp',
        format: 'vst3',
        reason: 'SIGSEGV',
        crashCount: 2,
        timestampMs: 123456,
      },
    ]

    const html = renderToStaticMarkup(
      <PluginCrashBanner events={events} onReload={noop} onDismiss={noop} />,
    )
    expect(html).toContain('role="alert"')
    expect(html).toContain('Faulty Comp')
    expect(html).toContain('Dialogue')
    expect(html).toContain('SIGSEGV')
    expect(html).toContain('2 crashes')
    expect(html).toContain('Reload plugin')
  })
})

describe('PluginScannerDialog', () => {
  it('renders format toggles, custom directories, and discovered plugins when open', () => {
    const noop = vi.fn()
    const closedHtml = renderToStaticMarkup(
      <PluginScannerDialog
        open={false}
        scanning={false}
        customDirectories={[]}
        enabledFormats={['clap', 'vst3']}
        summary={null}
        onToggleFormat={noop}
        onAddDirectory={noop}
        onRemoveDirectory={noop}
        onScanNow={noop}
        onClose={noop}
      />,
    )
    expect(closedHtml).toBe('')

    const openHtml = renderToStaticMarkup(
      <PluginScannerDialog
        open
        scanning={false}
        customDirectories={['/custom/clap']}
        enabledFormats={['clap', 'vst3']}
        summary={{
          plugins: [SAMPLE_PLUGIN],
          scannedPaths: ['/custom/clap'],
          failedPaths: [],
          elapsedMs: 42,
        }}
        onToggleFormat={noop}
        onAddDirectory={noop}
        onRemoveDirectory={noop}
        onScanNow={noop}
        onClose={noop}
      />,
    )
    expect(openHtml).toContain('role="dialog"')
    expect(openHtml).toContain('Pro EQ')
    expect(openHtml).toContain('/custom/clap')
    expect(openHtml).toContain('CLAP')
    expect(openHtml).toContain('VST3')
    expect(openHtml).toContain('1 plugins found in 42 ms')
  })
})

describe('PluginInsertRack', () => {
  it('renders channel-strip trigger, count, crash highlight, and PDC latency badge', () => {
    const noop = vi.fn()
    const crashedSlot: AudioPluginSlotView = {
      ...SAMPLE_SLOT,
      id: 'plugin-crashed',
      name: 'Crashed Reverb',
      runtimeState: { state: 'crashed', reason: 'exit -1073741819', crashCount: 1 },
    }

    const html = renderToStaticMarkup(
      <PluginInsertRack
        stripId="track-1"
        stripName="Vocals"
        slots={[SAMPLE_SLOT, crashedSlot]}
        catalog={[SAMPLE_PLUGIN]}
        compensatedBusLatencySamples={1024}
        onAddPlugin={noop}
        onRemovePlugin={noop}
        onToggleBypass={noop}
        onReorderPlugins={noop}
        onChangeParam={noop}
        onToggleGui={noop}
        onReloadSlot={noop}
        onOpenScanner={noop}
      />,
    )

    expect(html).toContain('data-strip-plugin-rack="track-1"')
    expect(html).toContain('Audio plugins for Vocals')
    expect(html).toContain('PDC 1024 smp (21.3 ms)')
    expect(html).toContain('bg-amber-600/80')
  })
})
