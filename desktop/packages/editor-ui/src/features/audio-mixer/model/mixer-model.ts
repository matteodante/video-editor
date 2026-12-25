import type { AudioStripTelemetry, AudioTelemetry } from '@editor/host-bridge'
import type { AudioBus, AudioRouting } from '@/types/audio'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { clamp } from '@/shared/utils/math'
import { hasActiveDsp, resolveStripDsp, type ChannelStripDsp } from './dsp-model'

export { clamp }

/** A press this soon (ms) and this close (px) after the previous one is the second press of a double-click. */
const SLIDER_DOUBLE_PRESS_MS = 400
const SLIDER_DOUBLE_PRESS_PX = 4

export interface SliderLastPress {
  at: number
  x: number
  y: number
}

/**
 * Returns true when a mixer slider should ignore `pointerdown`: non-primary buttons (such as
 * right-click) or the second press of a double-click, leaving the value to `onDoubleClick` reset.
 */
export function shouldIgnoreSliderPointerDown(
  event: { button: number; timeStamp: number; clientX: number; clientY: number },
  lastPressRef: { current: SliderLastPress },
): boolean {
  if (event.button !== 0) return true
  const last = lastPressRef.current
  lastPressRef.current = { at: event.timeStamp, x: event.clientX, y: event.clientY }
  return (
    event.timeStamp - last.at < SLIDER_DOUBLE_PRESS_MS &&
    Math.hypot(event.clientX - last.x, event.clientY - last.y) <= SLIDER_DOUBLE_PRESS_PX
  )
}

/** Computes the next value for slider keyboard navigation (arrows, Home, End, 0/Backspace reset). */
export function resolveSliderKeyValue(
  event: { key: string; shiftKey: boolean },
  current: number,
  options: {
    min: number
    max: number
    step: number
    shiftMultiplier?: number
    resetValue: number
  },
): number | null {
  const mult = event.shiftKey ? (options.shiftMultiplier ?? 1) : 1
  if (event.key === 'ArrowUp' || event.key === 'ArrowRight') {
    return clamp(current + options.step * mult, options.min, options.max)
  }
  if (event.key === 'ArrowDown' || event.key === 'ArrowLeft') {
    return clamp(current - options.step * mult, options.min, options.max)
  }
  if (event.key === 'Home') return options.min
  if (event.key === 'End') return options.max
  if (event.key === '0' || event.key === 'Backspace') return options.resetValue
  return null
}

/** Fader and send travel, the same as `editor-core` `audio/mixer.rs`. */
export const FADER_MIN_DB = -60
export const FADER_MAX_DB = 12
export const SEND_MIN_DB = -60
export const SEND_MAX_DB = 6
/** The meters' floor in dBFS. */
const METER_FLOOR_DB = -60

type StripKind = 'track' | 'bus'
export type AutomationLane = 'volume' | 'pan'
export type AutomationMode = 'read' | 'touch'

export interface MixerSendView {
  busId: string
  levelDb: number
  preFader: boolean
}

export interface MixerStripView {
  id: string
  kind: StripKind
  name: string
  color?: string
  volumeDb: number
  pan: number
  muted: boolean
  solo: boolean
  /** `null` is the master. */
  outputBusId: string | null
  sends: MixerSendView[]
  hasVolumeLane: boolean
  hasPanLane: boolean
  dsp: ChannelStripDsp
}

export function hasLane(routing: AudioRouting, lane: AutomationLane): boolean {
  return (routing.automation?.[lane]?.length ?? 0) > 0
}

function hasMixState(routing: AudioRouting): boolean {
  return (
    (routing.pan ?? 0) !== 0 ||
    routing.outputBusId !== undefined ||
    (routing.sends?.length ?? 0) > 0 ||
    hasLane(routing, 'volume') ||
    hasLane(routing, 'pan') ||
    hasActiveDsp(resolveStripDsp(routing))
  )
}

/**
 * Whether a root track gets a mixer strip: an audio track, a track holding sound (an audio clip, a
 * composition that actually contains sound, a video clip whose embedded audio plays), or one whose
 * mixer state was already set.
 */
export function isAudioCapableTrack(
  track: TimelineTrack,
  items: readonly TimelineItem[],
  mediaHasAudio: (mediaId: string) => boolean,
  compositionHasAudio?: (compositionId: string) => boolean,
): boolean {
  if (track.isGroup) return false
  if (track.kind === 'audio' || hasMixState(track)) return true
  return items.some(
    (item) =>
      item.type === 'audio' ||
      (item.type === 'composition' &&
        !!item.compositionId &&
        (compositionHasAudio ? compositionHasAudio(item.compositionId) : true)) ||
      (item.type === 'video' &&
        !item.embeddedAudioMuted &&
        !!item.mediaId &&
        mediaHasAudio(item.mediaId)),
  )
}

function edges(routing: AudioRouting): string[] {
  const out = routing.outputBusId !== undefined ? [routing.outputBusId] : []
  for (const send of routing.sends ?? []) out.push(send.busId)
  return out
}

/**
 * Whether routing the bus `from` into the bus `to` (as its output or a send) would close a loop: `to`
 * is `from` or already reaches it through outputs and sends (`would_loop` in the engine).
 */
export function wouldLoop(buses: readonly AudioBus[], from: string, to: string): boolean {
  if (from === to) return true
  const byId = new Map(buses.map((bus) => [bus.id, bus]))
  const stack = [to]
  const seen = new Set<string>()
  while (stack.length > 0) {
    const at = stack.pop() as string
    if (at === from) return true
    if (seen.has(at)) continue
    seen.add(at)
    const bus = byId.get(at)
    if (bus) stack.push(...edges(bus))
  }
  return false
}

interface RouteSource {
  id: string
  kind: StripKind
}

/** The buses a strip may output to: any other bus for a track, and none that would loop for a bus. */
export function outputChoices(strip: RouteSource, buses: readonly AudioBus[]): AudioBus[] {
  return buses.filter(
    (bus) => bus.id !== strip.id && (strip.kind === 'track' || !wouldLoop(buses, strip.id, bus.id)),
  )
}

/** The buses a strip may add a send to: the output choices it does not already send to. */
export function sendChoices(
  strip: RouteSource & { sends: readonly { busId: string }[] },
  buses: readonly AudioBus[],
): AudioBus[] {
  const sent = new Set(strip.sends.map((send) => send.busId))
  return outputChoices(strip, buses).filter((bus) => !sent.has(bus.id))
}

/** Buses in signal order, every output and send pointing later: the engine's `route` ordering. */
export function orderBusesBySignal(buses: readonly AudioBus[]): AudioBus[] {
  const byId = new Map(buses.map((bus) => [bus.id, bus]))
  const incoming = new Map(buses.map((bus) => [bus.id, 0]))
  const targetsOf = (bus: AudioBus) => edges(bus).filter((id) => id !== bus.id && byId.has(id))
  for (const bus of buses) {
    for (const target of targetsOf(bus)) incoming.set(target, (incoming.get(target) ?? 0) + 1)
  }
  const order: AudioBus[] = []
  const ready = buses.filter((bus) => incoming.get(bus.id) === 0).reverse()
  for (let bus = ready.pop(); bus; bus = ready.pop()) {
    order.push(bus)
    for (const target of targetsOf(bus)) {
      const left = (incoming.get(target) ?? 0) - 1
      incoming.set(target, left)
      const next = byId.get(target)
      if (left === 0 && next) ready.push(next)
    }
  }
  const placed = new Set(order)
  return [...order, ...buses.filter((bus) => !placed.has(bus))]
}

/** A bus id no root track, composition track or bus uses, with the number it carries. */
export function generateBusId(taken: Iterable<string>): { id: string; number: number } {
  const used = new Set(taken)
  for (let number = 1; ; number += 1) {
    const id = `bus-${number}`
    if (!used.has(id)) return { id, number }
  }
}

function sendViews(routing: AudioRouting): MixerSendView[] {
  return (routing.sends ?? []).map((send) => ({
    busId: send.busId,
    levelDb: send.levelDb ?? 0,
    preFader: send.preFader ?? false,
  }))
}

function sortBySignal<T extends { id: string }>(list: T[], order: readonly string[]): T[] {
  const rank = new Map(order.map((id, i) => [id, i]))
  const known = list.filter((s) => rank.has(s.id)).sort((a, b) => rank.get(a.id)! - rank.get(b.id)!)
  return [...known, ...list.filter((s) => !rank.has(s.id))]
}

/**
 * All root track ids that feed `busId` directly or transitively through bus-to-bus outputs/sends.
 */
export function tracksFeedingBus(
  busId: string,
  tracks: readonly TimelineTrack[],
  buses: readonly AudioBus[],
): string[] {
  const upstreamBuses = new Map<string, string[]>()
  for (const bus of buses) {
    for (const target of edges(bus)) {
      const list = upstreamBuses.get(target)
      if (list) list.push(bus.id)
      else upstreamBuses.set(target, [bus.id])
    }
  }
  const feedingBuses = new Set<string>([busId])
  const stack = [busId]
  while (stack.length > 0) {
    const current = stack.pop()!
    for (const parentBusId of upstreamBuses.get(current) ?? []) {
      if (!feedingBuses.has(parentBusId)) {
        feedingBuses.add(parentBusId)
        stack.push(parentBusId)
      }
    }
  }
  return tracks
    .filter((track) => !track.isGroup && edges(track).some((target) => feedingBuses.has(target)))
    .map((track) => track.id)
}

/** True when at least one track feeds `busId` and the soloed tracks are exactly those feeders. */
export function isBusSoloActive(
  busId: string,
  tracks: readonly TimelineTrack[],
  buses: readonly AudioBus[],
): boolean {
  const feeders = tracksFeedingBus(busId, tracks, buses)
  if (feeders.length === 0) return false
  const feederSet = new Set(feeders)
  const soloed = tracks.filter((track) => !track.isGroup && track.solo)
  return soloed.length === feederSet.size && soloed.every((track) => feederSet.has(track.id))
}

/** The `solo` toggle updates needed to solo/unsolo every track feeding `busId` in one batch. */
export function buildBusSoloUpdates(
  busId: string,
  tracks: readonly TimelineTrack[],
  buses: readonly AudioBus[],
): Array<{ stripId: string; solo: boolean }> {
  const feeders = tracksFeedingBus(busId, tracks, buses)
  if (feeders.length === 0) return []
  const feederSet = new Set(feeders)
  const active = isBusSoloActive(busId, tracks, buses)
  const updates: Array<{ stripId: string; solo: boolean }> = []
  for (const track of tracks) {
    if (track.isGroup) continue
    const desired = active ? false : feederSet.has(track.id)
    if (Boolean(track.solo) !== desired) {
      updates.push({ stripId: track.id, solo: desired })
    }
  }
  return updates
}

/**
 * The mixer's strips: audio-capable root tracks (audio tracks first, then video/other tracks),
 * then buses in signal order. `signalOrder` (the ids of the last telemetry's strips) orders each
 * group when known; audio-first ordering is applied after `sortBySignal` so audio tracks stay first.
 */
export function buildMixerStrips(params: {
  tracks: readonly TimelineTrack[]
  buses: readonly AudioBus[]
  isAudioCapable: (track: TimelineTrack) => boolean
  signalOrder?: readonly string[]
}): MixerStripView[] {
  const audioTrackIds = new Set(
    params.tracks.filter((track) => track.kind === 'audio').map((track) => track.id),
  )
  const tracks: MixerStripView[] = params.tracks.filter(params.isAudioCapable).map((track) => ({
    id: track.id,
    kind: 'track',
    name: track.name,
    color: track.color,
    volumeDb: track.volume ?? 0,
    pan: track.pan ?? 0,
    muted: track.muted,
    solo: track.solo,
    outputBusId: track.outputBusId ?? null,
    sends: sendViews(track),
    hasVolumeLane: hasLane(track, 'volume'),
    hasPanLane: hasLane(track, 'pan'),
    dsp: resolveStripDsp(track),
  }))
  const buses: MixerStripView[] = orderBusesBySignal(params.buses).map((bus) => ({
    id: bus.id,
    kind: 'bus',
    name: bus.name ?? bus.id,
    volumeDb: bus.volume ?? 0,
    pan: bus.pan ?? 0,
    muted: bus.muted ?? false,
    solo: false,
    outputBusId: bus.outputBusId ?? null,
    sends: sendViews(bus),
    hasVolumeLane: hasLane(bus, 'volume'),
    hasPanLane: hasLane(bus, 'pan'),
    dsp: resolveStripDsp(bus),
  }))
  const signalOrderedTracks = params.signalOrder?.length
    ? sortBySignal(tracks, params.signalOrder)
    : tracks
  const audioFirstTracks = [
    ...signalOrderedTracks.filter((strip) => audioTrackIds.has(strip.id)),
    ...signalOrderedTracks.filter((strip) => !audioTrackIds.has(strip.id)),
  ]
  const orderedBuses = params.signalOrder?.length ? sortBySignal(buses, params.signalOrder) : buses
  return [...audioFirstTracks, ...orderedBuses]
}

/** A linear sample level (0..1) as a meter fraction over `METER_FLOOR_DB`..0 dBFS. */
export function levelToMeterFraction(level: number): number {
  if (!(level > 0)) return 0
  return clamp((20 * Math.log10(level) - METER_FLOOR_DB) / -METER_FLOOR_DB, 0, 1)
}

export function dbToFaderFraction(db: number): number {
  return (clamp(db, FADER_MIN_DB, FADER_MAX_DB) - FADER_MIN_DB) / (FADER_MAX_DB - FADER_MIN_DB)
}

/** The fader value at a fraction of its travel, to 0.1 dB. */
export function faderFractionToDb(fraction: number): number {
  const db = FADER_MIN_DB + clamp(fraction, 0, 1) * (FADER_MAX_DB - FADER_MIN_DB)
  return Math.round(db * 10) / 10
}

export function formatDb(db: number): string {
  return `${db > 0 ? '+' : ''}${db.toFixed(1)}`
}

/** The quietest loudness the readouts show: BS.1770's absolute gate (-70 LKFS). */
const LOUDNESS_FLOOR = -70

/**
 * LUFS or dB TP to one decimal; an en dash when not yet measurable or below [LOUDNESS_FLOOR] (a window of
 * digital silence measures hundreds of LUFS down, which says nothing).
 */
export function formatLoudness(value: number | undefined): string {
  return value === undefined || !Number.isFinite(value) || value < LOUDNESS_FLOOR
    ? '–'
    : value.toFixed(1)
}

/** Which strip telemetry belongs to which strip, by id. */
export function stripTelemetryById(
  telemetry: AudioTelemetry | null,
): ReadonlyMap<string, AudioStripTelemetry> {
  return new Map((telemetry?.strips ?? []).map((strip) => [strip.id, strip]))
}

/** The value a lane control shows: what the strip played, or `null` to keep the committed one. */
export function playedValue(strip: AudioStripTelemetry | undefined, lane: AutomationLane): number | null {
  if (!strip) return null
  const value = lane === 'volume' ? strip.volumeDb : strip.pan
  return Number.isFinite(value) ? value : null
}

/**
 * How a fader or pan control behaves. `touch`: a grab writes the lane while playing. `lane`: the lane
 * drives it and it does not take input. `free`: it moves the strip's static value.
 */
export type ControlMode = 'touch' | 'lane' | 'free'

export function controlMode(params: {
  hasLane: boolean
  automationMode: AutomationMode
  playing: boolean
}): ControlMode {
  if (params.automationMode === 'touch' && params.playing) return 'touch'
  return params.hasLane ? 'lane' : 'free'
}
