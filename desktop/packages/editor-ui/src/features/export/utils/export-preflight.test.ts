import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ExportBridge, ExportCapabilities, HostBridge } from '@editor/host-bridge'
import type { ExtendedExportSettings } from '@/types/export'
import { assessExportPreflight } from './export-preflight'
import { getSupportedCodecs } from '@/infrastructure/export/client-export-settings'

function stubNativeExport(capabilities: ExportCapabilities) {
  const capabilitiesMock = vi.fn(async () => capabilities)
  const exportBridge: ExportBridge = {
    capabilities: capabilitiesMock,
    start: vi.fn(async () => 'job-1'),
    progress: vi.fn(async () => ({
      jobId: 'job-1',
      status: 'done' as const,
      doneFrames: 30,
      totalFrames: 30,
      progress: 1,
      fps: 0,
      elapsedMs: 1,
    })),
    cancel: vi.fn(async () => true),
  }
  vi.stubGlobal('window', { editorHost: { export: exportBridge } as unknown as HostBridge })
  return capabilitiesMock
}

describe('assessExportPreflight native capabilities (ARCH2-03)', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('validates video and audio codecs against window.editorHost.export.capabilities()', async () => {
    const capsSpy = stubNativeExport({
      codecs: ['hevc_main10', 'h264', 'webm_vp9_alpha', 'av1'],
      audioCodecs: ['aac', 'pcm_s24le', 'opus', 'none'],
      hardwareProres: false,
    })

    const supported = await getSupportedCodecs({ width: 3840, height: 2160 })
    expect(supported).toEqual(['avc', 'hevc', 'vp9', 'av1'])

    const settings: ExtendedExportSettings = {
      codec: 'h265',
      quality: 'high',
      resolution: { width: 3840, height: 2160 },
      mode: 'video',
      videoContainer: 'mp4',
    }
    const result = await assessExportPreflight({
      settings,
      fps: 30,
      durationFrames: 90,
      composition: {
        fps: 30,
        durationInFrames: 90,
        tracks: [
          {
            id: 'v1',
            name: 'V1',
            kind: 'video',
            height: 72,
            locked: false,
            visible: true,
            muted: false,
            solo: false,
            order: 0,
            items: [
              {
                id: 'c1',
                type: 'video',
                trackId: 'v1',
                from: 0,
                durationInFrames: 90,
                label: 'clip.mp4',
                mediaId: 'm1',
                src: 'media://clip',
              } as never,
            ],
          },
        ],
      },
      workerAvailable: false,
      offlineAudioContextAvailable: false,
    })

    expect(capsSpy).toHaveBeenCalled()
    expect(result.canExport).toBe(true)
    expect(result.predictedRenderPath).toBe('worker')
    expect(result.checks.some((c) => c.id === 'video-codec-supported')).toBe(true)
    expect(result.checks.some((c) => c.id === 'audio-codec-supported')).toBe(true)
    expect(result.checks.some((c) => c.id === 'worker-export-ready')).toBe(true)
  })

  it('flags audio-codec-unavailable when native capabilities omit the required audio codec', async () => {
    stubNativeExport({
      codecs: ['h264'],
      audioCodecs: ['pcm_s16le'],
      hardwareProres: false,
    })

    const result = await assessExportPreflight({
      settings: {
        codec: 'h264',
        quality: 'medium',
        resolution: { width: 1920, height: 1080 },
        mode: 'video',
        videoContainer: 'mp4',
      },
      fps: 30,
      durationFrames: 60,
      composition: {
        fps: 30,
        durationInFrames: 60,
        tracks: [
          {
            id: 'a1',
            name: 'A1',
            kind: 'audio',
            height: 48,
            locked: false,
            visible: true,
            muted: false,
            solo: false,
            order: 0,
            items: [
              {
                id: 'a1-item',
                type: 'audio',
                trackId: 'a1',
                from: 0,
                durationInFrames: 60,
                label: 'voice.wav',
                mediaId: 'm2',
                src: 'media://voice',
              } as never,
            ],
          },
        ],
      },
    })

    expect(result.canExport).toBe(false)
    expect(result.checks.some((c) => c.id === 'audio-codec-unavailable')).toBe(true)
  })

  it('rejects audio-only export instead of advertising a broken audio path', async () => {
    stubNativeExport({
      codecs: ['h264', 'hevc_main10'],
      audioCodecs: ['aac', 'pcm_s24le', 'opus', 'none'],
      hardwareProres: false,
    })

    const result = await assessExportPreflight({
      settings: {
        codec: 'h264',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        mode: 'audio',
        audioContainer: 'wav',
      },
      fps: 30,
      durationFrames: 60,
      composition: { fps: 30, durationInFrames: 60, tracks: [] },
    })

    expect(result.canExport).toBe(false)
    expect(
      result.checks.some(
        (c) =>
          c.severity === 'error' &&
          typeof c.detailParams?.error === 'string' &&
          /Audio-only export is not supported/.test(c.detailParams.error),
      ),
    ).toBe(true)
    expect(result.checks.some((c) => c.id === 'audio-export-ready')).toBe(false)
  })

  it('validates EXR and PNG image sequence deliveryCodecs against native capabilities', async () => {
    stubNativeExport({
      codecs: ['h264', 'exr_16f', 'png_16'],
      audioCodecs: ['aac', 'pcm_s24le', 'none'],
      hardwareProres: false,
    })

    const okExr = await assessExportPreflight({
      settings: {
        codec: 'h264',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        mode: 'video',
        videoContainer: 'mp4',
      },
      deliveryCodec: 'exr_16f',
      fps: 30,
      durationFrames: 30,
      composition: { fps: 30, durationInFrames: 30, tracks: [] },
    })
    expect(okExr.canExport).toBe(true)
    expect(okExr.checks.some((c) => c.id === 'video-codec-supported')).toBe(true)

    const okPng = await assessExportPreflight({
      settings: {
        codec: 'h264',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        mode: 'video',
        videoContainer: 'mp4',
      },
      deliveryCodec: 'png_16',
      fps: 30,
      durationFrames: 30,
      composition: { fps: 30, durationInFrames: 30, tracks: [] },
    })
    expect(okPng.canExport).toBe(true)

    const missingExr32 = await assessExportPreflight({
      settings: {
        codec: 'h264',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        mode: 'video',
        videoContainer: 'mp4',
      },
      deliveryCodec: 'exr_32f',
      fps: 30,
      durationFrames: 30,
      composition: { fps: 30, durationInFrames: 30, tracks: [] },
    })
    expect(missingExr32.canExport).toBe(false)
    expect(missingExr32.checks.some((c) => c.id === 'video-codec-unavailable')).toBe(true)
  })

  it('ignores disabled clips for audible checks and disabled sub-compositions for broken media', async () => {
    stubNativeExport({
      codecs: ['h264'],
      audioCodecs: [],
      hardwareProres: false,
    })

    const disabledAudio = {
      id: 'aud-off',
      type: 'audio',
      trackId: 'a1',
      mediaId: 'missing-media',
      from: 0,
      durationInFrames: 60,
      enabled: false,
    }
    const disabledComp = {
      id: 'comp-off',
      type: 'composition',
      trackId: 'v1',
      compositionId: 'sub-1',
      from: 0,
      durationInFrames: 60,
      enabled: false,
    }
    const result = await assessExportPreflight({
      settings: {
        codec: 'h264',
        quality: 'high',
        resolution: { width: 1920, height: 1080 },
        mode: 'video',
        videoContainer: 'mp4',
      },
      fps: 30,
      durationFrames: 60,
      audioEncoderSupported: false,
      brokenMediaIds: ['missing-media', 'nested-missing'],
      composition: {
        fps: 30,
        durationInFrames: 60,
        tracks: [
          { id: 'a1', muted: false, visible: true, items: [disabledAudio] },
          { id: 'v1', muted: false, visible: true, items: [disabledComp] },
        ] as never,
      },
      compositions: [
        {
          id: 'sub-1',
          fps: 30,
          items: [
            {
              id: 'nested-vid',
              type: 'video',
              trackId: 'sub-v1',
              mediaId: 'nested-missing',
              from: 0,
              durationInFrames: 60,
            } as never,
          ],
          tracks: [],
        },
      ],
    })

    expect(result.canExport).toBe(true)
    expect(result.checks.some((c) => c.id === 'audio-codec-unavailable')).toBe(false)
    expect(result.checks.some((c) => c.id === 'missing-media-blocks-export')).toBe(false)
  })
})
