import type { EditorCommand } from '@editor/host-bridge'
import { runMixerCommand } from '../../mixer-commands'
import type {
  AddAudioPluginCommand,
  AudioPluginSessionCommand,
  AudioPluginSlotView,
  BypassAudioPluginCommand,
  RemoveAudioPluginCommand,
  ReorderAudioPluginsCommand,
  ScannedAudioPlugin,
  SetAudioPluginParamCommand,
} from './types'

const MIX_SAMPLE_RATE = 48_000

export function generatePluginSlotId(existing: readonly AudioPluginSlotView[]): string {
  const taken = new Set(existing.map((slot) => slot.id))
  for (let i = 1; ; i += 1) {
    const candidate = `plugin-${i}`
    if (!taken.has(candidate)) return candidate
  }
}

export function buildAddAudioPluginCommand(
  stripId: string,
  plugin: ScannedAudioPlugin,
  existingSlots: readonly AudioPluginSlotView[],
  index?: number,
): AddAudioPluginCommand {
  const parameters: Record<number, number> = {}
  for (const param of plugin.parameters) {
    parameters[param.id] = param.defaultValue
  }
  return {
    op: 'addAudioPlugin',
    strip_id: stripId,
    slot: {
      id: generatePluginSlotId(existingSlots),
      pluginId: plugin.id,
      name: plugin.name,
      format: plugin.format,
      path: plugin.path,
      bypassed: false,
      reportedLatencySamples: plugin.initialLatencySamples,
      parameters,
    },
    ...(index !== undefined ? { index } : {}),
  }
}

export function buildRemoveAudioPluginCommand(
  stripId: string,
  slotId: string,
): RemoveAudioPluginCommand {
  return {
    op: 'removeAudioPlugin',
    strip_id: stripId,
    slot_id: slotId,
  }
}

export function buildBypassAudioPluginCommand(
  stripId: string,
  slotId: string,
  bypassed: boolean,
): BypassAudioPluginCommand {
  return {
    op: 'bypassAudioPlugin',
    strip_id: stripId,
    slot_id: slotId,
    bypassed,
  }
}

export function buildSetAudioPluginParamCommand(
  stripId: string,
  slotId: string,
  paramId: number,
  value: number,
): SetAudioPluginParamCommand {
  return {
    op: 'setAudioPluginParam',
    strip_id: stripId,
    slot_id: slotId,
    param_id: paramId,
    value,
  }
}

export function moveSlotInOrder(
  slots: readonly AudioPluginSlotView[],
  slotId: string,
  direction: 'up' | 'down',
): string[] {
  const ids = slots.map((slot) => slot.id)
  const index = ids.indexOf(slotId)
  if (index < 0) return ids
  const target = direction === 'up' ? index - 1 : index + 1
  if (target < 0 || target >= ids.length) return ids
  const next = [...ids]
  const current = next[index]
  const swapped = next[target]
  if (current === undefined || swapped === undefined) return ids
  next[index] = swapped
  next[target] = current
  return next
}

export function buildReorderAudioPluginsCommand(
  stripId: string,
  order: string[],
): ReorderAudioPluginsCommand {
  return {
    op: 'reorderAudioPlugins',
    strip_id: stripId,
    order,
  }
}

export function formatPdcLatencyMs(samples: number, sampleRate = MIX_SAMPLE_RATE): string {
  const safeRate = sampleRate > 0 ? sampleRate : MIX_SAMPLE_RATE
  const ms = (Math.max(0, samples) / safeRate) * 1000
  return ms.toFixed(1)
}

export function totalActiveStripLatency(slots: readonly AudioPluginSlotView[]): number {
  let total = 0
  for (const slot of slots) {
    if (slot.bypassed) continue
    if (slot.runtimeState?.state === 'crashed' || slot.runtimeState?.state === 'unloaded') continue
    total += Math.max(0, slot.reportedLatencySamples)
  }
  return total
}

export function dispatchAudioPluginCommand(
  command: AudioPluginSessionCommand,
  label: string,
): Promise<boolean> {
  return runMixerCommand(command as unknown as EditorCommand, label)
}
