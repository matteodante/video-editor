import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator, localeTree } from '@/i18n/test-locale-trees'
import {
  activeGpuBackends,
  buildInitialOfxParamMap,
  buildSetOfxParamCommand,
  buildToggleOfxEffectCommand,
  OfxCrashBanner,
  ofxEffectTypeKey,
  OfxParamInspector,
  ofxParamPropertyKey,
  OfxPluginManagerDialog,
  type OfxCrashEvent,
  type OfxEffectInstanceView,
  type OfxPluginDescriptor,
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

const SAMPLE_PLUGIN: OfxPluginDescriptor = {
  id: 'org.editor.ofx.gain',
  name: 'Reference Gain & Tint',
  grouping: 'Reference',
  description: 'Float32 RGBA OpenFX 1.5 reference effect',
  version: '1.5',
  apiVersion: 1,
  bundlePath: '',
  supportedContexts: ['OfxImageEffectContextFilter'],
  gpu: { metal: true, cuda: false, opencl: false, opengl: false },
  builtin: true,
  parameters: [
    {
      name: 'controls',
      label: 'Controls',
      scriptName: 'controls',
      hint: '',
      paramType: 'group',
      choices: [],
      animatable: false,
      secret: false,
      enabled: true,
    },
    {
      name: 'gain',
      label: 'Gain',
      scriptName: 'gain',
      hint: 'Exposure multiplier',
      paramType: 'double',
      parentGroup: 'controls',
      defaultValue: { kind: 'double', value: 1.5 },
      min: 0,
      max: 8,
      displayMin: 0,
      displayMax: 4,
      increment: 0.05,
      choices: [],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'iterations',
      label: 'Iterations',
      scriptName: 'iterations',
      hint: '',
      paramType: 'int',
      defaultValue: { kind: 'int', value: 2 },
      min: 1,
      max: 4,
      choices: [],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'invert',
      label: 'Invert',
      scriptName: 'invert',
      hint: '',
      paramType: 'boolean',
      parentGroup: 'controls',
      defaultValue: { kind: 'boolean', value: false },
      choices: [],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'tint',
      label: 'Tint',
      scriptName: 'tint',
      hint: '',
      paramType: 'rgba',
      parentGroup: 'controls',
      defaultValue: { kind: 'rgba', value: [1, 0.5, 0.25, 1] },
      choices: [],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'lift',
      label: 'Lift',
      scriptName: 'lift',
      hint: '',
      paramType: 'rgb',
      defaultValue: { kind: 'rgb', value: [0.1, 0.2, 0.3] },
      choices: [],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'pivot',
      label: 'Pivot',
      scriptName: 'pivot',
      hint: '',
      paramType: 'double2d',
      defaultValue: { kind: 'double2d', value: [0.5, 0.5] },
      choices: [],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'channelMode',
      label: 'Channel Mode',
      scriptName: 'channelMode',
      hint: '',
      paramType: 'choice',
      defaultValue: { kind: 'choice', value: 0 },
      choices: ['RGBA', 'Luma'],
      animatable: true,
      secret: false,
      enabled: true,
    },
    {
      name: 'note',
      label: 'Note',
      scriptName: 'note',
      hint: '',
      paramType: 'string',
      defaultValue: { kind: 'string', value: 'graded' },
      choices: [],
      animatable: false,
      secret: false,
      enabled: true,
    },
  ],
}

describe('OpenFX plugin locales (all 10 languages)', () => {
  it('defines every plugins key with matching interpolation placeholders across all 10 locales', () => {
    const enTree = localeTree('en')
    const enLeaves = collectLeafStrings(enTree.plugins, 'plugins')
    const enKeys = Object.keys(enLeaves).sort()
    expect(enKeys.length).toBeGreaterThanOrEqual(35)

    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const tree = localeTree(lang)
      const leaves = collectLeafStrings(tree.plugins, 'plugins')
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

describe('OpenFX command and PropertyRegistry helpers', () => {
  it('maps plugin parameters to canonical PropertyId::Effect keys and session commands', () => {
    expect(ofxEffectTypeKey('org.editor.ofx.gain')).toBe('ofx.org.editor.ofx.gain')
    expect(ofxParamPropertyKey('org.editor.ofx.gain', 'fx-1', 'gain')).toBe(
      'effect:ofx.org.editor.ofx.gain:fx-1:gain',
    )

    const initial = buildInitialOfxParamMap(SAMPLE_PLUGIN)
    expect(initial.gain).toEqual({ kind: 'double', value: 1.5 })
    expect(initial.controls).toBeUndefined()

    expect(buildSetOfxParamCommand('clip-1', 'fx-1', 'gain', { kind: 'double', value: 2.0 })).toEqual({
      op: 'updateEffectParam',
      item_id: 'clip-1',
      effect_id: 'fx-1',
      param_key: 'gain',
      value: 2.0,
    })
    expect(buildToggleOfxEffectCommand('clip-1', 'fx-1', false)).toEqual({
      op: 'setEffectEnabled',
      item_id: 'clip-1',
      effect_id: 'fx-1',
      enabled: false,
    })
    expect(activeGpuBackends(SAMPLE_PLUGIN)).toEqual(['metal'])
  })
})

describe('OfxPluginManagerDialog', () => {
  it('renders directories, GPU badges, enable toggles, and scan summary when open', () => {
    const noop = vi.fn()
    const closed = renderToStaticMarkup(
      <OfxPluginManagerDialog
        open={false}
        scanning={false}
        customDirectories={[]}
        disabledPluginIds={new Set()}
        report={null}
        onAddDirectory={noop}
        onRemoveDirectory={noop}
        onTogglePluginEnabled={noop}
        onScanNow={noop}
        onClose={noop}
      />,
    )
    expect(closed).toBe('')

    const html = renderToStaticMarkup(
      <OfxPluginManagerDialog
        open
        scanning={false}
        customDirectories={['/Library/OFX/Plugins']}
        disabledPluginIds={new Set()}
        report={{
          plugins: [SAMPLE_PLUGIN],
          scannedPaths: ['/Library/OFX/Plugins'],
          failedPaths: [],
          elapsedMs: 18,
        }}
        onAddDirectory={noop}
        onRemoveDirectory={noop}
        onTogglePluginEnabled={noop}
        onScanNow={noop}
        onAddEffect={noop}
        onClose={noop}
      />,
    )
    expect(html).toContain('role="dialog"')
    expect(html).toContain('Reference Gain &amp; Tint')
    expect(html).toContain('/Library/OFX/Plugins')
    expect(html).toContain('Metal')
    expect(html).toContain('1 OpenFX plugins found in 18 ms')
  })
})

describe('OfxParamInspector', () => {
  it('auto-generates typed controls for all 9 OpenFX parameter types with keyframe bindings', () => {
    const noop = vi.fn()
    const instance: OfxEffectInstanceView = {
      instanceId: 'fx-1',
      layerId: 'layer-1',
      plugin: SAMPLE_PLUGIN,
      enabled: true,
      values: buildInitialOfxParamMap(SAMPLE_PLUGIN),
      keyframedParams: new Set(['gain']),
      runtimeState: { state: 'ready' },
    }
    const html = renderToStaticMarkup(
      <OfxParamInspector
        instance={instance}
        onChangeParam={noop}
        onToggleKeyframe={noop}
        onToggleEnabled={noop}
      />,
    )
    expect(html).toContain('data-ofx-param-group="controls"')
    for (const type of ['double', 'int', 'boolean', 'rgba', 'rgb', 'double2d', 'choice', 'string']) {
      expect(html).toContain(`data-ofx-param-type="${type}"`)
    }
    expect(html).toContain('data-ofx-property-key="effect:ofx.org.editor.ofx.gain:fx-1:gain"')
    expect(html).toContain('Luma')
  })
})

describe('OfxCrashBanner', () => {
  it('renders crashed OpenFX details, reload button, and hides when empty', () => {
    const noop = vi.fn()
    expect(renderToStaticMarkup(<OfxCrashBanner events={[]} onReload={noop} onDismiss={noop} />)).toBe(
      '',
    )
    const events: OfxCrashEvent[] = [
      {
        instanceId: 'fx-crash-1',
        layerId: 'layer-2',
        layerName: 'Hero Clip',
        pluginId: 'org.editor.ofx.crasher',
        pluginName: 'Reference Crasher',
        reason: 'exit -1073741819',
        crashCount: 2,
        exitCode: -1073741819,
        timestampMs: 9999,
      },
    ]
    const html = renderToStaticMarkup(
      <OfxCrashBanner events={events} onReload={noop} onDismiss={noop} />,
    )
    expect(html).toContain('role="alert"')
    expect(html).toContain('Reference Crasher')
    expect(html).toContain('Hero Clip')
    expect(html).toContain('2 crashes')
    expect(html).toContain('Reload plugin')
  })
})
