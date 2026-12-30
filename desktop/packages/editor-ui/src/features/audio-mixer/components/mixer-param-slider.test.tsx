import type { ComponentProps, PropsWithChildren } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SliderInput } from '@/shared/ui/property-controls/slider-input'
import { runMixerCommand } from '../mixer-commands'
import { createDefaultChannelStripDsp } from '../model/dsp-model'
import { DspRackControl } from './dsp'
import { ParametricEqControls } from './dsp/dsp-processor-sections'
import { PluginInsertRack } from './plugins/plugin-insert-rack'

type Field = ComponentProps<typeof SliderInput>
const { fields, previewCommand, clearPreviewPatch } = vi.hoisted(() => ({
  fields: [] as Field[],
  previewCommand: vi.fn(),
  clearPreviewPatch: vi.fn(),
}))

vi.mock('../mixer-commands', () => ({ runMixerCommand: vi.fn(async () => true) }))
vi.mock('@/studio/desktop/bridge', () => ({
  getHostBridge: () => ({ document: { previewCommand, clearPreviewPatch } }),
}))
vi.mock('@/shared/ui/property-controls/slider-input', () => ({
  SliderInput: (props: Field) => {
    fields.push(props)
    return null
  },
}))
vi.mock('@/components/ui/popover', () => {
  const inline = ({ children }: PropsWithChildren) => children
  return { Popover: inline, PopoverContent: inline, PopoverTrigger: inline }
})
vi.mock('react-i18next', async (importOriginal) => ({
  ...await importOriginal<typeof import('react-i18next')>(),
  useTranslation: () => ({ t: (key: string) => key }),
}))

function pluginField() {
  const noop = vi.fn()
  renderToStaticMarkup(
    <PluginInsertRack
      stripId="bus" stripName="Music" catalog={[]}
      slots={[{
        id: 'fx', name: 'Gain', pluginId: 'gain', format: 'clap', path: '', bypassed: false,
        reportedLatencySamples: 0, parameters: { 3: 1 },
        paramDescriptors: [{ id: 3, name: 'Amount', min: 0, max: 2, defaultValue: 1, unit: 'x', automatable: true }],
      }]}
      onAddPlugin={noop} onRemovePlugin={noop} onToggleBypass={noop} onReorderPlugins={noop}
      onToggleGui={noop} onReloadSlot={noop} onOpenScanner={noop}
    />,
  )
  return fields.at(-1)!
}

describe('mixer parameter edits', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    fields.length = 0
  })

  it('previews both voice controls as fractions and drops cancelled or unchanged edits', () => {
    renderToStaticMarkup(
      <DspRackControl stripId="a1" stripName="Speech" dsp={createDefaultChannelStripDsp()} sidechainOptions={[]} />,
    )
    expect(fields).toHaveLength(2)
    for (const field of fields) {
      field.onLiveChange!(25)
      field.onLiveChange!(70)
      expect(previewCommand).toHaveBeenLastCalledWith({
        op: 'updateStripDsp', strip_id: 'a1', patch: { voiceIsolation: { enabled: true, amount: 0.7 } },
      })
      expect(field.formatValue!(70)).toBe('70%')
      field.onCancel!()
      field.onChange(0)
    }
    expect(clearPreviewPatch).toHaveBeenCalledTimes(2)
    expect(runMixerCommand).not.toHaveBeenCalled()
  })

  it('edits one EQ band without changing its neighbours and stores just the release', () => {
    const { parametricEq } = createDefaultChannelStripDsp()
    renderToStaticMarkup(
      <ParametricEqControls config={parametricEq} edit={(next) => ({
        command: { op: 'updateStripDsp', strip_id: 'a1', patch: { parametricEq: next } },
        label: 'UPDATE_PARAMETRIC_EQ',
      })} />,
    )
    const gain = fields[5]!
    gain.onLiveChange!(1)
    gain.onLiveChange!(2.5)
    expect(runMixerCommand).not.toHaveBeenCalled()
    const bands = parametricEq.bands.map((band, i) => i === 1 ? { ...band, gainDb: 2.5 } : band)
    const expected = { op: 'updateStripDsp', strip_id: 'a1', patch: { parametricEq: { ...parametricEq, bands } } }
    expect(previewCommand).toHaveBeenLastCalledWith(expected)
    gain.onChange(2.5)
    expect(runMixerCommand).toHaveBeenCalledExactlyOnceWith(expected, 'UPDATE_PARAMETRIC_EQ')
  })

  it('previews plugin parameters on the right slot and commits the final value only', () => {
    const field = pluginField()
    field.onLiveChange!(1.2)
    field.onLiveChange!(1.4)
    expect(field.formatValue!(1.4)).toBe('1.40 x')
    const command = { op: 'setAudioPluginParam', strip_id: 'bus', slot_id: 'fx', param_id: 3 }
    expect(previewCommand).toHaveBeenLastCalledWith({ ...command, value: 1.4 })
    expect(runMixerCommand).not.toHaveBeenCalled()
    field.onChange(1.42)
    expect(runMixerCommand).toHaveBeenCalledExactlyOnceWith({ ...command, value: 1.42 }, 'SET_AUDIO_PLUGIN_PARAM')
  })

  it('clears a refused preview but never takes down the following gesture', async () => {
    const field = pluginField()
    vi.mocked(runMixerCommand).mockResolvedValueOnce(false)
    field.onLiveChange!(1.2)
    field.onChange(1.2)
    await Promise.resolve()
    expect(clearPreviewPatch).toHaveBeenCalledTimes(1)
    vi.mocked(runMixerCommand).mockResolvedValueOnce(false)
    field.onLiveChange!(1.3)
    field.onChange(1.3)
    field.onLiveChange!(1.4)
    await Promise.resolve()
    expect(clearPreviewPatch).toHaveBeenCalledTimes(1)
    field.onCancel!()
    expect(clearPreviewPatch).toHaveBeenCalledTimes(2)
  })
})
