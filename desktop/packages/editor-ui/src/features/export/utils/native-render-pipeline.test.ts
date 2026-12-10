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
