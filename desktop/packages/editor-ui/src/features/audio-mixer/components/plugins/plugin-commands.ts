import type { AudioPluginDescriptor, AudioPluginScanReport, EditorCommand } from '@editor/host-bridge'
import { runMixerCommand } from '../../mixer-commands'
import type {
  AddAudioPluginCommand,
  AudioPluginFormat,
  AudioPluginSessionCommand,
  AudioPluginSlotRuntimeState,
  AudioPluginSlotView,
  BypassAudioPluginCommand,
  PluginScanSummary,
  RemoveAudioPluginCommand,
  ReorderAudioPluginsCommand,
  ScannedAudioPlugin,
  SetAudioPluginParamCommand,
} from './types'

const MIX_SAMPLE_RATE = 48_000

function generatePluginSlotId(existing: readonly AudioPluginSlotView[]): string {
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
  return runMixerCommand(command as EditorCommand, label)
}

export interface SlotUiMetadata {
  readonly guiOpen?: boolean
  readonly runtimeState?: AudioPluginSlotRuntimeState
}

export function slotUiKey(stripId: string, slotId: string): string {
  return `${stripId}\0${slotId}`
}

function normalizeAudioPluginFormat(raw: string): AudioPluginFormat {
  const lower = raw.toLowerCase()
  if (lower === 'vst3') return 'vst3'
  if (lower === 'audiounit' || lower === 'au') return 'audioUnit'
  if (lower === 'builtintest' || lower === 'builtin') return 'builtinTest'
  return 'clap'
}

export function mapHostScanReport(report: AudioPluginScanReport): PluginScanSummary {
  const mapHostDescriptor = (desc: AudioPluginDescriptor): ScannedAudioPlugin => ({
    id: desc.id,
    name: desc.name,
    vendor: desc.vendor,
    version: desc.version,
    format: normalizeAudioPluginFormat(desc.format),
    path: desc.path,
    category: desc.category,
    hasGui: desc.hasGui,
    initialLatencySamples: desc.initialLatencySamples,
    parameters: desc.parameters.map((p) => ({
      id: p.id,
      name: p.name,
      min: p.min,
      max: p.max,
      defaultValue: p.defaultValue,
      unit: p.unit,
      automatable: p.automatable,
    })),
  })
  return {
    plugins: report.plugins.map(mapHostDescriptor),
    scannedPaths: report.scannedPaths,
    failedPaths: report.failedPaths,
    elapsedMs: report.elapsedMs,
  }
}

interface RawProjectedPluginSlot {
  readonly id?: unknown
  readonly pluginId?: unknown
  readonly name?: unknown
  readonly format?: unknown
  readonly path?: unknown
  readonly bypassed?: unknown
  readonly reportedLatencySamples?: unknown
  readonly parameters?: unknown
}

function parseProjectedSlotParameters(raw: unknown): Record<number, number> {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  const out: Record<number, number> = {}
  for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
    const id = Number(key)
    if (Number.isInteger(id) && id >= 0 && typeof value === 'number' && Number.isFinite(value)) {
      out[id] = value
    }
  }
  return out
}

export function extractProjectedPluginSlots(
  stripId: string,
  source: unknown,
  uiMetaByKey: Readonly<Record<string, SlotUiMetadata>>,
  catalogByPluginId: ReadonlyMap<string, ScannedAudioPlugin>,
): AudioPluginSlotView[] {
  if (!source || typeof source !== 'object') return []
  const record = source as {
    readonly plugins?: unknown
    readonly routing?: { readonly plugins?: unknown }
  }
  const rawList = Array.isArray(record.plugins)
    ? record.plugins
    : Array.isArray(record.routing?.plugins)
      ? record.routing.plugins
      : null
  if (!rawList || rawList.length === 0) return []

  const slots: AudioPluginSlotView[] = []
  for (const entry of rawList) {
    if (!entry || typeof entry !== 'object') continue
    const raw = entry as RawProjectedPluginSlot
    const id = typeof raw.id === 'string' && raw.id.length > 0 ? raw.id : null
    const pluginId = typeof raw.pluginId === 'string' && raw.pluginId.length > 0 ? raw.pluginId : null
    if (!id || !pluginId) continue
    const name = typeof raw.name === 'string' && raw.name.length > 0 ? raw.name : pluginId
    const format = normalizeAudioPluginFormat(typeof raw.format === 'string' ? raw.format : 'clap')
    const path = typeof raw.path === 'string' ? raw.path : ''
    const bypassed = Boolean(raw.bypassed)
    const reportedLatencySamples =
      typeof raw.reportedLatencySamples === 'number' && Number.isFinite(raw.reportedLatencySamples)
        ? Math.max(0, Math.round(raw.reportedLatencySamples))
        : 0
    const parameters = parseProjectedSlotParameters(raw.parameters)
    const uiMeta = uiMetaByKey[slotUiKey(stripId, id)]
    const catalogMatch = catalogByPluginId.get(pluginId)
    slots.push({
      id,
      pluginId,
      name,
      format,
      path,
      bypassed,
      reportedLatencySamples,
      parameters,
      ...(catalogMatch ? { paramDescriptors: catalogMatch.parameters } : {}),
      ...(uiMeta?.runtimeState ? { runtimeState: uiMeta.runtimeState } : {}),
      guiOpen: uiMeta?.guiOpen ?? false,
    })
  }
  return slots
}
