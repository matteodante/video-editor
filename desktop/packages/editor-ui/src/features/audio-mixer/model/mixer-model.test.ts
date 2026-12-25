import { describe, expect, it } from 'vitest'
import type { AudioTelemetry } from '@editor/host-bridge'
import { EMPTY_AUDIO_TELEMETRY } from '@editor/host-bridge'
import type { AudioBus } from '@/types/audio'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  buildBusSoloUpdates,
  buildMixerStrips,
  controlMode,
  dbToFaderFraction,
  faderFractionToDb,
  formatLoudness,
  generateBusId,
  isAudioCapableTrack,
  isBusSoloActive,
  levelToMeterFraction,
  orderBusesBySignal,
  outputChoices,
  playedValue,
  sendChoices,
  stripTelemetryById,
  tracksFeedingBus,
  wouldLoop,
} from './mixer-model'

function track(id: string, extra: Partial<TimelineTrack> = {}): TimelineTrack {
  return {
    id,
    name: id.toUpperCase(),
    height: 60,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    order: 0,
    items: [],
    ...extra,
  }
}

function bus(id: string, outputBusId?: string, sendTo: string[] = []): AudioBus {
  return {
    id,
    name: `Bus ${id}`,
    ...(outputBusId ? { outputBusId } : {}),
    sends: sendTo.map((busId) => ({ busId })),
  }
}

describe('loop-free routing choices', () => {
  // dialogue -> stems -> master; fx sends to stems.
  const buses = [bus('stems'), bus('dialogue', 'stems'), bus('fx', undefined, ['stems'])]

  it('lets a track output to any bus', () => {
    expect(outputChoices({ id: 'a1', kind: 'track' }, buses).map((b) => b.id)).toEqual([
      'stems',
      'dialogue',
      'fx',
    ])
  })

  it('never offers a bus itself or a bus that already feeds it', () => {
    expect(outputChoices({ id: 'stems', kind: 'bus' }, buses).map((b) => b.id)).toEqual([])
    expect(outputChoices({ id: 'dialogue', kind: 'bus' }, buses).map((b) => b.id)).toEqual([
      'stems',
      'fx',
    ])
  })

  it('offers sends only to reachable buses not already sent to', () => {
    const fx = { id: 'fx', kind: 'bus' as const, sends: [{ busId: 'stems' }] }
    expect(sendChoices(fx, buses).map((b) => b.id)).toEqual(['dialogue'])
    expect(wouldLoop(buses, 'stems', 'fx')).toBe(true)
    expect(wouldLoop(buses, 'fx', 'dialogue')).toBe(false)
  })
})

describe('signal order', () => {
  it('puts every bus after the buses that feed it, as the engine does', () => {
    const buses = [bus('master-stem'), bus('music', 'master-stem'), bus('dx', 'music')]
    expect(orderBusesBySignal(buses).map((b) => b.id)).toEqual(['dx', 'music', 'master-stem'])
  })

  it('keeps a loop a hand-edited file carries instead of dropping it', () => {
    const buses = [bus('a', 'b'), bus('b', 'a'), bus('c')]
    expect(orderBusesBySignal(buses).map((b) => b.id)).toEqual(['c', 'a', 'b'])
  })
})

describe('bus ids', () => {
  it('never collides with a track or bus id', () => {
    expect(generateBusId(['track-1', 'bus-1', 'bus-2'])).toEqual({ id: 'bus-3', number: 3 })
    expect(generateBusId([])).toEqual({ id: 'bus-1', number: 1 })
  })
})

describe('mixer strips', () => {
  const items: TimelineItem[] = [
    { id: 'v', type: 'video', trackId: 'v1', from: 0, durationInFrames: 10, mediaId: 'clip', src: '' } as TimelineItem,
  ]

  it('gives strips to audio tracks and tracks that carry sound, excluding silent compositions', () => {
    const hasAudio = (mediaId: string) => mediaId === 'clip'
    const compHasAudio = (compId: string) => compId === 'comp-audio'
    const silentCompItems: TimelineItem[] = [
      { id: 'c1', type: 'composition', trackId: 'v4', from: 0, durationInFrames: 10, compositionId: 'comp-silent' } as TimelineItem,
    ]
    const audioCompItems: TimelineItem[] = [
      { id: 'c2', type: 'composition', trackId: 'v5', from: 0, durationInFrames: 10, compositionId: 'comp-audio' } as TimelineItem,
    ]
    expect(isAudioCapableTrack(track('a1', { kind: 'audio' }), [], hasAudio, compHasAudio)).toBe(true)
    expect(isAudioCapableTrack(track('v1', { kind: 'video' }), items, hasAudio, compHasAudio)).toBe(true)
    expect(isAudioCapableTrack(track('v2', { kind: 'video' }), [], hasAudio, compHasAudio)).toBe(false)
    expect(isAudioCapableTrack(track('v3', { kind: 'video', pan: 0.5 }), [], hasAudio, compHasAudio)).toBe(true)
    expect(isAudioCapableTrack(track('v4', { kind: 'video' }), silentCompItems, hasAudio, compHasAudio)).toBe(false)
    expect(isAudioCapableTrack(track('v5', { kind: 'video' }), audioCompItems, hasAudio, compHasAudio)).toBe(true)
  })

  it('lists audio tracks before picture tracks (even with signalOrder), then buses', () => {
    const strips = buildMixerStrips({
      tracks: [
        track('v1', { kind: 'video' }),
        track('a1', { kind: 'audio', volume: -6, pan: -0.5, outputBusId: 'dx' }),
        track('v2', { kind: 'video' }),
        track('a2', { kind: 'audio', automation: { volume: [{ frame: 1, value: -3, easing: 'linear' }] } }),
      ],
      buses: [bus('mix'), bus('dx', 'mix')],
      isAudioCapable: () => true,
      signalOrder: ['v1', 'a2', 'v2', 'a1', 'dx', 'mix'],
    })
    expect(strips.map((s) => s.id)).toEqual(['a2', 'a1', 'v1', 'v2', 'dx', 'mix'])
    expect(strips[1]).toMatchObject({ volumeDb: -6, pan: -0.5, outputBusId: 'dx', kind: 'track' })
    expect(strips[0]?.hasVolumeLane).toBe(true)
    expect(strips[5]).toMatchObject({ kind: 'bus', outputBusId: null, name: 'Bus mix' })
  })

  it('resolves bus solo across direct and bus-to-bus routing in one batch', () => {
    const buses = [bus('stems'), bus('dx', 'stems'), bus('fx', undefined, ['stems'])]
    const tracks = [
      track('a1', { kind: 'audio', outputBusId: 'dx' }),
      track('a2', { kind: 'audio', sends: [{ busId: 'fx' }] }),
      track('a3', { kind: 'audio' }),
    ]
    expect(tracksFeedingBus('dx', tracks, buses)).toEqual(['a1'])
    expect(tracksFeedingBus('stems', tracks, buses)).toEqual(['a1', 'a2'])
    expect(isBusSoloActive('stems', tracks, buses)).toBe(false)

    // Soloing `stems` solos both `a1` (via dx -> stems) and `a2` (via send to fx -> send to stems).
    expect(buildBusSoloUpdates('stems', tracks, buses)).toEqual([
      { stripId: 'a1', solo: true },
      { stripId: 'a2', solo: true },
    ])

    const soloedTracks = tracks.map((tr) =>
      tr.id === 'a1' || tr.id === 'a2' ? { ...tr, solo: true } : tr,
    )
    expect(isBusSoloActive('stems', soloedTracks, buses)).toBe(true)
    expect(isBusSoloActive('dx', soloedTracks, buses)).toBe(false)
    expect(buildBusSoloUpdates('stems', soloedTracks, buses)).toEqual([
      { stripId: 'a1', solo: false },
      { stripId: 'a2', solo: false },
    ])

    // Tracks with solo: undefined should not emit redundant solo: false updates.
    const withUndefinedSolo = [
      track('a1', { kind: 'audio', outputBusId: 'stems', solo: false }),
      track('a2', { kind: 'audio', solo: undefined as unknown as boolean }),
    ]
    expect(buildBusSoloUpdates('stems', withUndefinedSolo, buses)).toEqual([
      { stripId: 'a1', solo: true },
    ])
  })
})

describe('telemetry to strip view', () => {
  const telemetry: AudioTelemetry = {
    ...EMPTY_AUDIO_TELEMETRY,
    playing: true,
    strips: [
      { id: 'a1', peakL: 1, peakR: 0.1, rmsL: 0, rmsR: 0, volumeDb: -4.5, pan: 0.25, momentary: -20 },
    ],
  }

  it('matches strips by id and reads the value the strip played', () => {
    const byId = stripTelemetryById(telemetry)
    expect(playedValue(byId.get('a1'), 'volume')).toBe(-4.5)
    expect(playedValue(byId.get('a1'), 'pan')).toBe(0.25)
    expect(playedValue(byId.get('missing'), 'volume')).toBeNull()
  })

  it('maps peaks onto a -60..0 dBFS meter', () => {
    expect(levelToMeterFraction(1)).toBe(1)
    expect(levelToMeterFraction(0.1)).toBeCloseTo(40 / 60)
    expect(levelToMeterFraction(0)).toBe(0)
    expect(levelToMeterFraction(1e-6)).toBe(0)
  })

  it('maps the fader over -60..+12 dB in 0.1 dB steps', () => {
    expect(dbToFaderFraction(0)).toBeCloseTo(60 / 72)
    expect(faderFractionToDb(1)).toBe(12)
    expect(faderFractionToDb(0)).toBe(-60)
    expect(faderFractionToDb(dbToFaderFraction(-12.34))).toBe(-12.3)
  })
})

describe('control mode', () => {
  it('writes only in Touch while playing, and a lane locks the control otherwise', () => {
    expect(controlMode({ hasLane: true, automationMode: 'touch', playing: true })).toBe('touch')
    expect(controlMode({ hasLane: false, automationMode: 'touch', playing: true })).toBe('touch')
    expect(controlMode({ hasLane: true, automationMode: 'touch', playing: false })).toBe('lane')
    expect(controlMode({ hasLane: true, automationMode: 'read', playing: true })).toBe('lane')
    expect(controlMode({ hasLane: false, automationMode: 'read', playing: true })).toBe('free')
  })
})

describe('formatLoudness', () => {
  it('shows a tenth of a unit down to the absolute gate and a dash below it or before a reading', () => {
    expect(formatLoudness(-23.04)).toBe('-23.0')
    expect(formatLoudness(-70)).toBe('-70.0')
    expect(formatLoudness(-198.2)).toBe('–')
    expect(formatLoudness(Number.NEGATIVE_INFINITY)).toBe('–')
    expect(formatLoudness(undefined)).toBe('–')
    expect(formatLoudness(-0.4)).toBe('-0.4')
  })
})
