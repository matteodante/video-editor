import { describe, expect, it } from 'vitest'
import rawProfiles from './export-profiles.json'
import {
  findActivePilotPresetId,
  getPilotPresets,
  resolvePilotPreset,
  shouldUseNoEditList,
  type PresetContext,
} from './presets'

const NATIVE_CONTEXT: PresetContext = {
  project: { width: 1080, height: 1920, fps: 60 },
  source: { width: 2160, height: 3840, fps: 60, bitrate: 85_000_000 },
  capabilities: { nativeEncoder: true, nativeFormats: ['hevc-main10', 'prores-422-hq'] },
}

describe('shared export profiles', () => {
  it('resolves Instagram Reel with 1080x1920, 20 Mbps at 60 fps, 128k AAC, and noEditList=true', () => {
    const reel60 = resolvePilotPreset('instagram-reel', NATIVE_CONTEXT)
    expect(reel60).not.toBeNull()
    expect(reel60?.container).toBe('mp4')
    expect(reel60?.settings).toMatchObject({
      codec: 'h264',
      resolution: { width: 1080, height: 1920 },
      videoBitrate: 20_000_000,
      audioBitrate: '128k',
      noEditList: true,
    })

    const reel30 = resolvePilotPreset('instagram-reel', {
      ...NATIVE_CONTEXT,
      project: { width: 1080, height: 1920, fps: 30 },
    })
    expect(reel30?.settings.videoBitrate).toBe(12_000_000)
    expect(reel30?.settings.noEditList).toBe(true)
  })

  it('keeps noEditList disabled on every profile except instagram-reel', () => {
    for (const entry of rawProfiles.profiles) {
      const resolved = resolvePilotPreset(entry.id as Parameters<typeof resolvePilotPreset>[0], NATIVE_CONTEXT)
      expect(resolved).not.toBeNull()
      expect(resolved?.settings.noEditList).toBe(entry.id === 'instagram-reel')
    }
  })

  it('matches every profile in export-profiles.json and round-trips findActivePilotPresetId', () => {
    const choices = getPilotPresets(NATIVE_CONTEXT)
    expect(choices.map((c) => c.id)).toEqual(rawProfiles.profiles.map((p) => p.id))

    const tiktok = resolvePilotPreset('tiktok', NATIVE_CONTEXT)!
    expect(tiktok.settings).toMatchObject({
      codec: 'h264',
      videoBitrate: 16_000_000,
      audioBitrate: '128k',
      noEditList: false,
    })
    expect(
      findActivePilotPresetId(
        tiktok.container,
        { ...tiktok.settings, quality: tiktok.settings.quality },
        NATIVE_CONTEXT,
      ),
    ).toBe('tiktok')

    const prores = resolvePilotPreset('master-prores', NATIVE_CONTEXT)!
    expect(prores.container).toBe('mov')
    expect(prores.settings.codec).toBe('prores')
    expect(prores.settings.proResProfile).toBe('hq')
    expect(prores.numbers.bitDepth).toBe(10)
  })

  it('clears noEditList whenever container, codec, mode, delivery preset, or HDR leaves MP4 H.264', () => {
    const base = {
      noEditList: true,
      exportMode: 'video' as const,
      videoContainer: 'mp4',
      codec: 'h264' as const,
      deliveryPresetId: null,
      hdr: undefined,
    }
    expect(shouldUseNoEditList(base)).toBe(true)
    expect(shouldUseNoEditList({ ...base, codec: 'h265' })).toBe(false)
    expect(shouldUseNoEditList({ ...base, videoContainer: 'mkv' })).toBe(false)
    expect(shouldUseNoEditList({ ...base, videoContainer: 'mov' })).toBe(false)
    expect(shouldUseNoEditList({ ...base, deliveryPresetId: 'prores-4444' })).toBe(false)
    expect(shouldUseNoEditList({ ...base, hdr: 'pq' })).toBe(false)
    expect(shouldUseNoEditList({ ...base, exportMode: 'audio' })).toBe(false)
  })
})
