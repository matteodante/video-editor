import type { ComponentProps, PropsWithChildren } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SliderInput } from '@/shared/ui/property-controls/slider-input'
import { runDspCommand, runMixerCommand } from '../mixer-commands'
import { createDefaultChannelStripDsp } from '../model/dsp-model'
import { DspRackControl } from './dsp'
import { useDspEdits } from './dsp/dsp-rack-popover'
import { ParametricEqControls } from './dsp/dsp-processor-sections'
import { PluginInsertRack } from './plugins/plugin-insert-rack'

type Field = ComponentProps<typeof SliderInput>
const { fields, previewCommand, clearPreviewPatch } = vi.hoisted(() => ({
  fields: [] as Field[],
  previewCommand: vi.fn(),
  clearPreviewPatch: vi.fn(),
}))

vi.mock('../mixer-commands', () => ({ runMixerCommand: vi.fn(async () => true), runDspCommand: vi.fn(async () => true) }))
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

function eqFields(parametricEq = createDefaultChannelStripDsp().parametricEq, stripId = 'a1') {
  const offset = fields.length
  let rack!: ReturnType<typeof useDspEdits>
  function EqRack() {
    rack = useDspEdits(stripId, { ...createDefaultChannelStripDsp(), parametricEq })
    return <ParametricEqControls config={parametricEq} edit={rack.edit('parametricEq', 'UPDATE_PARAMETRIC_EQ')} />
  }
  renderToStaticMarkup(<EqRack />)
  return { ...rack, fields: fields.slice(offset) }
}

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
    eqFields(parametricEq)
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

  it('preserves a typed EQ gain when the band drag starts before the first IPC reply', async () => {
    const { parametricEq } = createDefaultChannelStripDsp()
    let resolve!: (stored: boolean) => void
    const first = new Promise<boolean>((done) => { resolve = done })
    vi.mocked(runMixerCommand).mockReturnValueOnce(first)
    eqFields(parametricEq)
    fields[0]!.onChange(-6)
    const freq = fields[1]!
    freq.onLiveChange!(150)
    const expected = (freqHz: number) => ({
      patch: { parametricEq: { outputGainDb: -6, bands: [{ freqHz }, ...parametricEq.bands.slice(1)] } },
    })
    expect(previewCommand.mock.calls[0]![0]).toMatchObject(expected(150))
    resolve(true)
    await first
    freq.onChange(180)
    expect(runMixerCommand).toHaveBeenCalledTimes(2)
    expect(vi.mocked(runMixerCommand).mock.calls[1]![0]).toMatchObject(expected(180))
  })

  it('keeps unsynced bands on their own strip and drops a refused setting', async () => {
    const { parametricEq } = createDefaultChannelStripDsp()
    const first = eqFields(parametricEq).fields
    const second = eqFields(parametricEq, 'a2').fields
    vi.mocked(runMixerCommand).mockResolvedValueOnce(false)
    first[1]!.onChange(180)
    first[5]!.onLiveChange!(3)
    second[5]!.onLiveChange!(1)
    await Promise.resolve()
    first[5]!.onLiveChange!(4)
    const expected = (strip_id: string, freqHz: number, gainDb: number) => ({
      strip_id,
      patch: { parametricEq: { bands: [{ freqHz }, { gainDb }, ...parametricEq.bands.slice(2)] } },
    })
    expect(previewCommand.mock.calls[0]![0]).toMatchObject(expected('a1', 180, 3))
    expect(previewCommand.mock.calls[1]![0]).toMatchObject(expected('a2', 80, 1))
    expect(previewCommand.mock.calls[2]![0]).toMatchObject(expected('a1', 80, 4))
    first[5]!.onCancel!()
    second[5]!.onCancel!()
  })

  it.each([true, false])('keeps EQ enabled=%s if a gain drag overlaps the toggle reply', async (enabled) => {
    let resolve!: (stored: boolean) => void
    const reply = new Promise<boolean>((done) => { resolve = done })
    vi.mocked(runDspCommand).mockReturnValueOnce(reply)
    const eq = { ...createDefaultChannelStripDsp().parametricEq, enabled: !enabled }
    const rack = eqFields(eq)
    rack.fields[1]!.onChange(180)
    rack.toggleProcessor('parametricEq', enabled)
    expect(runDspCommand).toHaveBeenCalledWith(
      { op: 'bypassStripDsp', strip_id: 'a1', bypass: !enabled, processor: 'parametricEq' },
      'TOGGLE_DSP_PROCESSOR',
    )
    const expected = (outputGainDb: number) => ({
      patch: { parametricEq: { enabled, outputGainDb, bands: [{ freqHz: 180 }, ...eq.bands.slice(1)] } },
    })
    rack.fields[0]!.onLiveChange!(-3)
    expect(previewCommand.mock.calls[0]![0]).toMatchObject(expected(-3))
    resolve(true)
    await reply
    rack.fields[0]!.onChange(-6)
    expect(vi.mocked(runMixerCommand).mock.calls[1]![0]).toMatchObject(expected(-6))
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
