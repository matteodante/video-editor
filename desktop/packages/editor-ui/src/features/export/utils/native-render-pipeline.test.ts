import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ExportBridge, ExportJobRequest, HostBridge } from '@editor/host-bridge'
import type { ExtendedExportSettings } from '@/types/export'
import { mapRequestedClientSettings, runRender, type RunRenderArgs } from './native-render-pipeline'

function exportHost(): ExportJobRequest[] {
  const requests: ExportJobRequest[] = []
  const exportBridge: ExportBridge = {
    capabilities: async () => ({ codecs: ['hevc_main10'], audioCodecs: ['aac'], hardwareProres: false }),
    start: async (request) => {
      requests.push(request)
      return 'job-1'
    },
    progress: async (jobId) => ({
      jobId,
      status: 'done',
      doneFrames: 30,
      totalFrames: 30,
      progress: 1,
      fps: 0,
      elapsedMs: 1,
    }),
    cancel: async () => true,
  }
  vi.stubGlobal('window', { editorHost: { export: exportBridge } as unknown as HostBridge })
  return requests
}

const HEVC_MP4: ExtendedExportSettings = {
  codec: 'h265',
  quality: 'high',
  resolution: { width: 1920, height: 1080 },
  mode: 'video',
  videoContainer: 'mp4',
}

async function exportWith(hdr: RunRenderArgs['hdr']): Promise<ExportJobRequest> {
  const requests = exportHost()
  await runRender({
    clientSettings: mapRequestedClientSettings(HEVC_MP4, 30).clientSettings,
    exportMode: 'video',
    composition: { fps: 30, durationInFrames: 30, tracks: [] },
    signal: new AbortController().signal,
    onProgress: () => {},
    outPath: '/exports/out.mp4',
    nativePayload: { projectJson: '{}', mediaFiles: {} },
    ...(hdr ? { hdr } : {}),
  })
  expect(requests).toHaveLength(1)
  return requests[0]!
}

describe('runRender dynamic range', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('asks the exporter for 10-bit HEVC tagged PQ or HLG for an HDR export', async () => {
    await expect(exportWith('pq')).resolves.toMatchObject({ codec: 'hevc_main10', hdr: 'pq' })
    await expect(exportWith('hlg')).resolves.toMatchObject({ codec: 'hevc_main10', hdr: 'hlg' })
  })

  it('sends no dynamic range at all for an SDR export', async () => {
    const request = await exportWith(undefined)
    expect(request.codec).toBe('hevc_main10')
    expect('hdr' in request).toBe(false)
  })
})

describe('runRender alpha delivery and professional codecs', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  async function exportDelivery(overrides: {
    deliveryCodec: string
    alphaMode?: RunRenderArgs['alphaMode']
    audioCodec?: string
    outPath: string
  }): Promise<ExportJobRequest & { alphaMode?: string }> {
    const requests = exportHost()
    await runRender({
      clientSettings: mapRequestedClientSettings(HEVC_MP4, 30).clientSettings,
      exportMode: 'video',
      composition: { fps: 30, durationInFrames: 30, tracks: [] },
      signal: new AbortController().signal,
      onProgress: () => {},
      outPath: overrides.outPath,
      nativePayload: { projectJson: '{}', mediaFiles: {} },
      deliveryCodec: overrides.deliveryCodec,
      ...(overrides.alphaMode ? { alphaMode: overrides.alphaMode } : {}),
      ...(overrides.audioCodec ? { audioCodec: overrides.audioCodec } : {}),
    })
    expect(requests).toHaveLength(1)
    return requests[0] as ExportJobRequest & { alphaMode?: string }
  }

  it('forwards ProRes 4444 straight alpha with 24-bit PCM audio', async () => {
    const req = await exportDelivery({
      deliveryCodec: 'prores_4444',
      alphaMode: 'straight',
      outPath: '/exports/master_alpha.mov',
    })
    expect(req.codec).toBe('prores_4444')
    expect(req.audioCodec).toBe('pcm_s24le')
    expect(req.alphaMode).toBe('straight')
  })

  it('forwards WebM VP9 Alpha with Opus audio and premultiplied alpha', async () => {
    const req = await exportDelivery({
      deliveryCodec: 'webm_vp9_alpha',
      alphaMode: 'premultiplied',
      outPath: '/exports/overlay.webm',
    })
    expect(req.codec).toBe('webm_vp9_alpha')
    expect(req.audioCodec).toBe('opus')
    expect(req.alphaMode).toBe('premultiplied')
  })

  it('forwards OpenEXR, PNG sequence, DNxHR, and AV1 delivery codecs', async () => {
    const exr16 = await exportDelivery({
      deliveryCodec: 'exr_16f',
      alphaMode: 'straight',
      outPath: '/exports/exr/frame.exr',
    })
    expect(exr16.codec).toBe('exr_16f')
    expect(exr16.alphaMode).toBe('straight')

    const exr32 = await exportDelivery({
      deliveryCodec: 'exr_32f',
      alphaMode: 'premultiplied',
      outPath: '/exports/exr32/frame.exr',
    })
    expect(exr32.codec).toBe('exr_32f')
    expect(exr32.alphaMode).toBe('premultiplied')

    const png16 = await exportDelivery({
      deliveryCodec: 'png_16',
      alphaMode: 'straight',
      outPath: '/exports/png/frame.png',
    })
    expect(png16.codec).toBe('png_16')
    expect(png16.alphaMode).toBe('straight')

    for (const dnx of ['dnxhr_hq', 'dnxhr_hqx', 'dnxhr_444']) {
      const req = await exportDelivery({
        deliveryCodec: dnx,
        outPath: `/exports/${dnx}.mov`,
      })
      expect(req.codec).toBe(dnx)
      expect(req.audioCodec).toBe('pcm_s24le')
    }

    const av1 = await exportDelivery({
      deliveryCodec: 'av1',
      outPath: '/exports/delivery_av1.mp4',
    })
    expect(av1.codec).toBe('av1')
    expect(av1.audioCodec).toBe('aac')
  })
})
