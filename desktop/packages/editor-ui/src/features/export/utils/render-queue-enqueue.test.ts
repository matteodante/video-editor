import { afterEach, describe, expect, it, vi } from 'vitest'
import type { HostBridge } from '@editor/host-bridge'
import type { RenderJob } from '../stores/render-queue-store'
import { dedupeRenderJobsFileNames, prepareNativeQueueSpecs } from './render-queue-enqueue'
import { getExportableSequence } from '../deps/timeline-compositions'
import { useCompositionsStore } from '../deps/timeline'
import { buildRenderJob } from './build-render-job'
import { getExportRange } from './export-range'
import { mapRequestedClientSettings } from './native-render-pipeline'
import type { ExtendedExportSettings } from '@/types/export'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'

const BASE_SETTINGS: ExtendedExportSettings = {
  codec: 'h264',
  quality: 'high',
  resolution: { width: 1920, height: 1080 },
  mode: 'video',
  videoContainer: 'mp4',
}

function makeJob(overrides: Partial<RenderJob> = {}): RenderJob {
  const track: TimelineTrack = {
    id: 'v1',
    name: 'V1',
    kind: 'video',
    height: 72,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    order: 0,
    items: [],
  }
  const item = {
    id: 'clip-1',
    type: 'shape',
    trackId: 'v1',
    from: 0,
    durationInFrames: 30,
    label: 'Shape',
    shapeType: 'rectangle',
    fillColor: '#ffffff',
  } as unknown as TimelineItem
  return {
    id: 'job-1',
    name: 'Project',
    projectId: 'proj-1',
    fileName: 'project.mp4',
    exportMode: 'video',
    nativeCodec: 'h264',
    audioCodec: 'aac',
    alphaMode: 'none',
    clientSettings: mapRequestedClientSettings(BASE_SETTINGS, 30).clientSettings,
    snapshot: {
      tracks: [track],
      items: [item],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      colorManaged: false,
    },
    inPoint: null,
    outPoint: null,
    durationFrames: 30,
    status: 'queued',
    progress: 0,
    phase: 'preparing',
    createdAt: 1,
    ...overrides,
  }
}

describe('render-queue-enqueue', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.each([100, 180])('respects a fixed %i-frame composition even with a 150-frame clip', async (duration) => {
    const { snapshot } = makeJob()
    const previous = useCompositionsStore.getState().compositions
    const comp = {
      ...snapshot, id: 'fixed', name: 'Fixed', editorKind: 'composite-2d' as const,
      durationInFrames: duration, items: [{ ...snapshot.items[0]!, durationInFrames: 150 }],
    }
    try {
      useCompositionsStore.getState().setCompositions([comp, { ...comp, id: 'dynamic', editorKind: 'sequence' }])
      const sequence = getExportableSequence(comp.id)
      const range = getExportRange(sequence, false)
      expect(range).toEqual({
        start: 0, end: duration, duration, selection: { inPoint: 0, outPoint: duration },
      })
      const marked = { ...sequence, inPoint: 20, outPoint: 190 }
      expect(getExportRange(marked, false).selection).toEqual({ inPoint: 20, outPoint: duration })
      expect(getExportRange(marked, true)).toEqual(range)
      expect(getExportRange(getExportableSequence('dynamic'), false)).toEqual({
        start: 0, end: 150, duration: 150, selection: { inPoint: null, outPoint: null },
      })
      const job = await buildRenderJob({ settings: BASE_SETTINGS, sequence, deliveryCodec: 'h264' })
      expect(job.durationFrames).toBe(duration)
      const specs = await prepareNativeQueueSpecs([job], [], { resolvePath: async (rel) => '/ws/' + rel })
      expect(specs[0]).toMatchObject({ fromFrame: 0, toFrame: duration })
    } finally {
      useCompositionsStore.getState().setCompositions(previous)
    }
  })

  it('dedupes queued job filenames across existing queue entries and new batch', () => {
    const existing = [makeJob({ id: 'q0', fileName: 'project.mp4' })]
    const added = dedupeRenderJobsFileNames(
      [
        makeJob({ id: 'q1', fileName: 'project.mp4' }),
        makeJob({ id: 'q2', fileName: 'project.mp4' }),
      ],
      existing,
    )
    expect(added.map((j) => j.fileName)).toEqual(['project-2.mp4', 'project-3.mp4'])
  })

  it('reserves disk-unique and queue-unique outPaths and keeps sidecarSrtPath aligned', async () => {
    const existingDisk = new Set(['/ws/exports/project.mp4', '/ws/exports/project-2.mp4'])
    const workspace = {
      resolvePath: async (rel: string) => `/ws/${rel}`,
    }
    const statPaths = vi.fn(async (paths: string[]) => {
      const out: Record<string, { size: number } | null> = {}
      for (const p of paths) {
        out[p] = existingDisk.has(p) ? { size: 128 } : null
      }
      return out
    })

    const captionTrack: TimelineTrack = {
      id: 'c1',
      name: 'Captions',
      kind: 'video',
      height: 48,
      locked: false,
      visible: true,
      muted: false,
      solo: false,
      order: 1,
      items: [],
    }
    const captionItem = {
      id: 'sub-1',
      type: 'subtitle',
      trackId: 'c1',
      from: 0,
      durationInFrames: 30,
      label: 'Sub',
      cues: [{ start: 0, end: 1, text: 'Hello' }],
    } as unknown as TimelineItem

    const baseJob = makeJob({
      clientSettings: {
        ...mapRequestedClientSettings(BASE_SETTINGS, 30).clientSettings,
        subtitleMode: 'sidecar',
      },
      snapshot: {
        ...makeJob().snapshot,
        tracks: [...makeJob().snapshot.tracks, captionTrack],
        items: [...makeJob().snapshot.items, captionItem],
      },
    })

    const specs = await prepareNativeQueueSpecs(
      [baseJob, makeJob({ id: 'job-2', fileName: 'project.mp4' })],
      [makeJob({ id: 'prev', fileName: 'project-3.mp4' })],
      workspace,
      statPaths,
    )

    expect(specs.map((s) => s.outPath)).toEqual([
      '/ws/exports/project-4.mp4',
      '/ws/exports/project-5.mp4',
    ])
    expect(specs[0]?.sidecarSrtPath).toBe('/ws/exports/project-4.srt')
    expect(specs[0]?.sidecarSrtContent).toContain('Hello')

    existingDisk.clear()
    existingDisk.add('/ws/exports/project.srt')
    const paired = await prepareNativeQueueSpecs(
      [baseJob, { ...baseJob, id: 'other', fileName: 'project.mov' }], [], workspace, statPaths,
    )
    expect(paired.map(({ outPath, sidecarSrtPath, overwrite }) => [outPath, sidecarSrtPath, overwrite])).toEqual([
      ['/ws/exports/project-2.mp4', '/ws/exports/project-2.srt', false],
      ['/ws/exports/project-3.mov', '/ws/exports/project-3.srt', false],
    ])
  })

  it('enforces shadow-piece verification on the render queue path', async () => {
    vi.stubGlobal('window', {
      editorHost: {
        files: {
          statPaths: vi.fn(async () => ({})),
        },
      } as unknown as HostBridge,
    })

    const shadowClip = {
      id: 'clip-shadow',
      type: 'video',
      trackId: 'v1',
      from: 0,
      durationInFrames: 30,
      label: 'Clip',
      mediaId: 'm1',
      sourceStart: 0,
      sourceEnd: 30,
      sourceFps: 30,
      shadowRemoval: {
        pieces: [
          {
            jobId: 'job-missing',
            startFrame: 0,
            frames: 30,
            path: 'shadow/missing.mp4',
          },
        ],
        ranges: [{ jobId: 'job-missing', startFrame: 0, endFrame: 30 }],
      },
    } as unknown as TimelineItem

    const job = makeJob({
      snapshot: {
        ...makeJob().snapshot,
        items: [shadowClip],
      },
    })

    await expect(
      prepareNativeQueueSpecs(
        [job],
        [],
        { resolvePath: async (rel) => `/ws/${rel}` },
      ),
    ).rejects.toThrow(/shadow-removed piece is missing from disk/i)
  })

  it('rejects audio-only jobs on the render queue path', async () => {
    const audioJob = makeJob({
      exportMode: 'audio',
      clientSettings: {
        ...mapRequestedClientSettings(BASE_SETTINGS, 30).clientSettings,
        mode: 'audio',
      },
    })
    await expect(
      prepareNativeQueueSpecs([audioJob], [], { resolvePath: async (rel) => `/ws/${rel}` }),
    ).rejects.toThrow(/Audio-only export is not supported/)
  })

  it('forwards noEditList=true onto NativeRenderQueueJobSpec for H.264/HEVC Instagram Reel jobs only', async () => {
    const reelJob = makeJob({
      fileName: 'reel.mp4',
      nativeCodec: 'h264',
      clientSettings: mapRequestedClientSettings(
        { ...BASE_SETTINGS, codec: 'h264', noEditList: true },
        60,
      ).clientSettings,
    })
    const plainJob = makeJob({
      id: 'job-2',
      fileName: 'plain.mp4',
      nativeCodec: 'h264',
      clientSettings: mapRequestedClientSettings(BASE_SETTINGS, 60).clientSettings,
    })
    const exrJob = makeJob({
      id: 'job-3',
      fileName: 'seq',
      nativeCodec: 'exr_16f',
      clientSettings: mapRequestedClientSettings(
        { ...BASE_SETTINGS, codec: 'h264', noEditList: true },
        60,
      ).clientSettings,
    })
    const specs = await prepareNativeQueueSpecs(
      [reelJob, plainJob, exrJob],
      [],
      { resolvePath: async (rel) => `/ws/${rel}` },
    )
    expect(specs[0]?.noEditList).toBe(true)
    expect(specs[1]?.noEditList).toBeUndefined()
    expect(specs[2]?.noEditList).toBeUndefined()
  })
})
