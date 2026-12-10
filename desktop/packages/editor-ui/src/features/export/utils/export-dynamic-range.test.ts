import { describe, expect, it } from 'vitest'
import { WEB_PRESET_CAPABILITIES, type PresetCapabilities } from '@/studio/export/presets'
import { resolveFallbackCodec, resolveSupportedContainer } from './export-capabilities'
import {
  HDR_CODEC,
  HDR_CONTAINER,
  carriesHdr,
  dynamicRangeOptions,
  onlyAvailable,
} from './export-dynamic-range'
import { getVideoCodecOptions, getVideoContainerOptions } from './export-options'

const NATIVE_MAIN10: PresetCapabilities = {
  nativeEncoder: true,
  nativeFormats: ['hevc-main10', 'prores-422-hq'],
}

describe('dynamicRangeOptions', () => {
  it('offers only SDR, which hides the choice, when the config has neither HDR display', () => {
    expect(dynamicRangeOptions({ pq: false, hlg: false }, NATIVE_MAIN10)).toEqual(['sdr'])
  })

  it('offers only SDR when the export is not native or the host cannot encode HEVC Main 10', () => {
    const both = { pq: true, hlg: true }
    expect(dynamicRangeOptions(both, WEB_PRESET_CAPABILITIES)).toEqual(['sdr'])
    expect(
      dynamicRangeOptions(both, { nativeEncoder: true, nativeFormats: ['prores-422-hq'] }),
    ).toEqual(['sdr'])
  })

  it("lists SDR and the HDR transfers the project's config allows", () => {
    expect(dynamicRangeOptions({ pq: true, hlg: false }, NATIVE_MAIN10)).toEqual(['sdr', 'pq'])
    expect(dynamicRangeOptions({ pq: false, hlg: true }, NATIVE_MAIN10)).toEqual(['sdr', 'hlg'])
    expect(dynamicRangeOptions({ pq: true, hlg: true }, NATIVE_MAIN10)).toEqual([
      'sdr',
      'pq',
      'hlg',
    ])
  })
})

describe('HDR codec and format', () => {
  const t = (key: string) => key

  it('leaves only H.265 to choose, and moves another codec to it', () => {
    const options = onlyAvailable(getVideoCodecOptions(['avc', 'hevc'], 'mp4'), HDR_CODEC)
    expect(options.filter((option) => option.supported).map((option) => option.value)).toEqual([
      'h265',
    ])
    expect(resolveFallbackCodec(options, 'h264')).toBe('h265')
    expect(resolveFallbackCodec(options, 'h265')).toBeNull()
  })

  it('makes H.265 available even where the browser cannot encode it, since the host encodes it', () => {
    const options = onlyAvailable(getVideoCodecOptions(['avc'], 'mp4'), HDR_CODEC)
    expect(options.find((option) => option.value === 'h265')?.supported).toBe(true)
  })

  it('leaves only MP4 to choose, and moves another format to it', () => {
    const options = onlyAvailable(getVideoContainerOptions(['avc', 'hevc', 'vp9'], t), HDR_CONTAINER)
    expect(options.filter((option) => option.supported).map((option) => option.value)).toEqual([
      'mp4',
    ])
    expect(resolveSupportedContainer(options, 'mov')).toBe('mp4')
  })

  it('carries HDR only in H.265 inside MP4', () => {
    expect(carriesHdr('h265', 'mp4')).toBe(true)
    expect(carriesHdr('h265', 'mov')).toBe(false)
    expect(carriesHdr('h264', 'mp4')).toBe(false)
    expect(carriesHdr('prores', 'mov')).toBe(false)
  })
})
