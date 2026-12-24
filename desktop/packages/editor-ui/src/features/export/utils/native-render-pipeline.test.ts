import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ExportBridge, ExportJobRequest, HostBridge } from '@editor/host-bridge'
import type { ExtendedExportSettings } from '@/types/export'
import {
  buildNativeProjectPayload,
  mapRequestedClientSettings,
  runRender,
  type NativePayloadSnapshot,
  type RunRenderArgs,
} from './native-render-pipeline'
import { formatSubtitleCuesAsSrt, sidecarSrtPathForVideo } from './export-subtitles'
import { getNativeRenderQueueBridge } from './native-render-queue-bridge'
import { buildRenderJob, buildRenderSnapshot } from './build-render-job'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { useProjectStore } from '@/features/export/deps/projects'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  useCompositionsStore,
  useItemsStore,
} from '@/features/export/deps/timeline'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { getExportableSequence } from '@/features/timeline/stores/actions/export-snapshot'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'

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

  it('refuses audio-only runRender requests before invoking the native exporter', async () => {
    const requests = exportHost()
    await expect(
      runRender({
        clientSettings: {
          ...mapRequestedClientSettings(HEVC_MP4, 30).clientSettings,
          mode: 'audio',
        },
        exportMode: 'audio',
        composition: { fps: 30, durationInFrames: 30, tracks: [] },
        signal: new AbortController().signal,
        onProgress: () => {},
        outPath: '/exports/out.wav',
        nativePayload: { projectJson: '{}', mediaFiles: {} },
      }),
    ).rejects.toThrow(/Audio-only export is not supported/)
    expect(requests).toHaveLength(0)
  })

  it('forwards noEditList=true to ExportJobRequest only when enabled by the preset', async () => {
    const requests = exportHost()
    await runRender({
      clientSettings: mapRequestedClientSettings({ ...HEVC_MP4, codec: 'h264', noEditList: true }, 60).clientSettings,
      exportMode: 'video',
      composition: { fps: 60, durationInFrames: 60, tracks: [] },
      signal: new AbortController().signal,
      onProgress: () => {},
      outPath: '/exports/reel.mp4',
      nativePayload: { projectJson: '{}', mediaFiles: {} },
    })
    expect(requests[0]?.noEditList).toBe(true)

    await runRender({
      clientSettings: mapRequestedClientSettings(HEVC_MP4, 60).clientSettings,
      exportMode: 'video',
      composition: { fps: 60, durationInFrames: 60, tracks: [] },
      signal: new AbortController().signal,
      onProgress: () => {},
      outPath: '/exports/plain.mp4',
      nativePayload: { projectJson: '{}', mediaFiles: {} },
    })
    expect(requests[1]?.noEditList).toBeUndefined()
  })

  it('builds queued payload from job.snapshot, materializes virtual transcript captions, and respects omitSubtitles (DATA-09, DATA-10, AUD-03)', () => {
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
    const videoWithVirtualCaptions = {
      id: 'clip-snap',
      type: 'video',
      trackId: 'v1',
      from: 0,
      durationInFrames: 90,
      label: 'Clip',
      mediaId: 'm1',
      sourceStart: 0,
      sourceEnd: 90,
      sourceFps: 30,
      transcriptCaptions: {
        type: 'transcript',
        mediaId: 'm1',
        enabled: true,
        updatedAt: 1,
        cues: [{ id: 'cue-1', startSeconds: 0.2, endSeconds: 1.4, text: 'Snapshot caption' }],
      },
    } as unknown as TimelineItem
    const snapshot: NativePayloadSnapshot = {
      tracks: [track],
      items: [videoWithVirtualCaptions],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      masterBusDb: -3,
    }

    const withBurn = buildNativeProjectPayload({ snapshot, omitSubtitles: false })
    const parsedBurn = JSON.parse(withBurn.projectJson) as {
      metadata: { width: number; height: number; fps: number }
      timeline: { items: Array<{ id: string; type: string; cues?: Array<{ text: string }> }>; masterBusDb: number }
    }
    expect(parsedBurn.metadata.width).toBe(1920)
    expect(parsedBurn.timeline.masterBusDb).toBe(-3)
    expect(parsedBurn.timeline.items.some((i) => i.id === 'clip-snap')).toBe(true)
    const materializedSub = parsedBurn.timeline.items.find((i) => i.type === 'subtitle')
    expect(materializedSub).toBeDefined()
    expect(materializedSub?.cues?.[0]?.text).toBe('Snapshot caption')

    const withoutSubs = buildNativeProjectPayload({ snapshot, omitSubtitles: true })
    const parsedOff = JSON.parse(withoutSubs.projectJson) as {
      timeline: { items: Array<{ type: string }> }
    }
    expect(parsedOff.timeline.items.some((i) => i.type === 'subtitle')).toBe(false)
  })

  it('formats SRT sidecar content/path and exposes window.editorHost.export.renderQueue (UX-03, AUD-03)', () => {
    const srt = formatSubtitleCuesAsSrt([
      { start: 0.5, end: 2.25, text: 'First line' },
      { start: 3, end: 4.1, text: 'Second line' },
    ])
    expect(srt).toBe(
      '1\n00:00:00,500 --> 00:00:02,250\nFirst line\n\n2\n00:00:03,000 --> 00:00:04,100\nSecond line\n',
    )
    expect(sidecarSrtPathForVideo('/exports/my.movie.mp4')).toBe('/exports/my.movie.srt')
    expect(sidecarSrtPathForVideo('C:\\exports\\clip.mov')).toBe('C:\\exports\\clip.srt')

    const fakeQueue = { snapshot: vi.fn(), enqueue: vi.fn() }
    vi.stubGlobal('window', {
      editorHost: { export: { renderQueue: fakeQueue } } as unknown as HostBridge,
    })
    expect(getNativeRenderQueueBridge()).toBe(fakeQueue)
  })

  it('preserves root busAudioEq (never leaking active sub-comp EQ), carries cameras/lights/buses on sub-comp snapshots, and freezes queued payloads against live store edits', async () => {
    const prevProject = useProjectStore.getState().currentProject
    const prevItems = useItemsStore.getState().items
    const prevTracks = useItemsStore.getState().tracks
    const prevComps = useCompositionsStore.getState().compositions
    const prevEq = usePlaybackStore.getState().busAudioEq
    const prevBuses = useMixerStore.getState().buses
    try {
      const rootTrack: TimelineTrack = {
        id: 't-root',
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
      const rootClip = {
        id: 'root-clip',
        type: 'shape',
        trackId: 't-root',
        from: 0,
        durationInFrames: 60,
        label: 'Root',
        shapeType: 'rectangle',
        fillColor: '#ff0000',
      } as unknown as TimelineItem
      const subClip = {
        id: 'sub-clip',
        type: 'shape',
        trackId: 't-sub',
        from: 0,
        durationInFrames: 45,
        label: 'Sub',
        shapeType: 'ellipse',
        fillColor: '#00ff00',
      } as unknown as TimelineItem

      useProjectStore.setState({
        currentProject: {
          id: 'proj-eq',
          name: 'EQ Project',
          media: { pano: '/fixtures/sky.png' },
          description: '',
          createdAt: 1,
          updatedAt: 1,
          duration: 60,
          metadata: { width: 1920, height: 1080, fps: 30 },
        },
      })
      useItemsStore.getState().setTracks([rootTrack])
      useItemsStore.getState().setItems([rootClip])
      useMixerStore.setState({
        buses: [{ id: 'bus-fx', name: 'FX Bus', volume: -2, pan: 0, muted: false }],
      })
      const rootEq = { enabled: true, lowGainDb: -4 }
      const subEq = { enabled: true, highGainDb: 9 }
      const scene3d = { sky: { kind: 'image', mediaId: 'pano', rotationDeg: 35 }, linearShading: true }
      usePlaybackStore.getState().setBusAudioEq(rootEq)

      useCompositionsStore.getState().setCompositions([
        {
          id: 'seq-sub',
          name: 'Seq Sub',
          editorKind: 'sequence',
          fps: 30,
          width: 1280,
          height: 720,
          durationInFrames: 45,
          tracks: [{ ...rootTrack, id: 't-sub' }],
          items: [subClip],
          transitions: [],
          keyframes: [],
          busAudioEq: subEq,
          cameras: [{ id: 'cam-1', name: 'Main Cam' }],
          lights: [{ id: 'light-1', name: 'Key Light' }],
          scene3d,
        },
      ])

      // Switch active tab to seq-sub and change live playback EQ to subEq.
      useCompositionNavigationStore.getState().resetToRoot()
      useCompositionNavigationStore.getState().enterComposition('seq-sub', 'Seq Sub')
      usePlaybackStore.getState().setBusAudioEq(subEq)

      // 1) Root export while viewing seq-sub must keep rootEq, NEVER subEq.
      const rootPayload = buildNativeProjectPayload({ omitSubtitles: false })
      const parsedRoot = JSON.parse(rootPayload.projectJson) as {
        timeline: { busAudioEq?: { lowGainDb?: number; highGainDb?: number } }
      }
      expect(parsedRoot.timeline.busAudioEq).toEqual(rootEq)

      const sequence = getExportableSequence('seq-sub')
      const direct = buildNativeProjectPayload({ snapshot: buildRenderSnapshot(sequence, false) })
      expect(JSON.parse(direct.projectJson).timeline.scene3d).toEqual(scene3d)
      expect(direct.mediaFiles.pano).toBe('/fixtures/sky.png')

      const job = await buildRenderJob({ settings: HEVC_MP4, deliveryCodec: 'h264', sequence })
      expect(job.snapshot.scene3d).toEqual(scene3d)
      expect(job.snapshot.scene3d?.sky).not.toBe(scene3d.sky)
      expect(JSON.parse(job.snapshot.frozenNativePayload!.payload.projectJson).timeline.scene3d).toEqual(scene3d)

      // Mutate live stores AFTER building the queued job.
      useProjectStore.setState({ currentProject: null })
      useItemsStore.getState().setItems([])
      useCompositionsStore.getState().setCompositions([])

      const frozenOut = buildNativeProjectPayload({
        snapshot: job.snapshot,
        inPoint: 5,
        outPoint: 30,
        omitSubtitles: false,
      })
      expect(frozenOut.fromFrame).toBe(5)
      expect(frozenOut.toFrame).toBe(30)
      expect(frozenOut.mediaFiles.pano).toBe('/fixtures/sky.png')
      const parsedSub = JSON.parse(frozenOut.projectJson) as {
        timeline: {
          items: Array<{ id: string }>
          cameras?: Array<{ id: string }>
          lights?: Array<{ id: string }>
          scene3d?: unknown
          audioBuses?: Array<{ id: string }>
        }
      }
      expect(parsedSub.timeline.items.map((i) => i.id)).toEqual(['sub-clip'])
      expect(parsedSub.timeline.cameras).toEqual([{ id: 'cam-1', name: 'Main Cam' }])
      expect(parsedSub.timeline.lights).toEqual([{ id: 'light-1', name: 'Key Light' }])
      expect(parsedSub.timeline.scene3d).toEqual(scene3d)
      expect(parsedSub.timeline.audioBuses).toEqual([{ id: 'bus-fx', name: 'FX Bus', volume: -2, pan: 0, muted: false }])
    } finally {
      useCompositionNavigationStore.getState().resetToRoot()
      useProjectStore.setState({ currentProject: prevProject })
      useItemsStore.getState().setTracks(prevTracks)
      useItemsStore.getState().setItems(prevItems)
      useCompositionsStore.getState().setCompositions(prevComps)
      usePlaybackStore.getState().setBusAudioEq(prevEq)
      useMixerStore.setState({ buses: prevBuses })
    }
  })

  it('keeps root EQ/range from stashStack[0] and includes live nested comp edits when exporting while inside a nested composition', () => {
    const prevProject = useProjectStore.getState().currentProject
    const prevItems = useItemsStore.getState().items
    const prevTracks = useItemsStore.getState().tracks
    const prevComps = useCompositionsStore.getState().compositions
    const prevEq = usePlaybackStore.getState().busAudioEq
    const prevMarkers = useMarkersStore.getState().markers
    const prevIn = useMarkersStore.getState().inPoint
    const prevOut = useMarkersStore.getState().outPoint
    try {
      const track: TimelineTrack = {
        id: 't1',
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
      const rootEq = { enabled: true, lowGainDb: -5 }
      const nestedEq = { enabled: true, highGainDb: 7 }
      useProjectStore.setState({
        currentProject: {
          id: 'proj-nested',
          name: 'Nested Project',
          description: '',
          createdAt: 1,
          updatedAt: 1,
          duration: 120,
          metadata: { width: 1920, height: 1080, fps: 30 },
        },
      })
      useItemsStore.getState().setTracks([track])
      useItemsStore.getState().setItems([
        {
          id: 'comp-ref',
          type: 'composition',
          trackId: 't1',
          from: 0,
          durationInFrames: 90,
          label: 'Nested B',
          compositionId: 'comp-b',
          compositionWidth: 1920,
          compositionHeight: 1080,
        } as unknown as TimelineItem,
      ])
      usePlaybackStore.getState().setBusAudioEq(rootEq)
      useMarkersStore.getState().setInPoint(10)
      useMarkersStore.getState().setOutPoint(80)
      useCompositionsStore.getState().setCompositions([
        {
          id: 'comp-b',
          name: 'Nested B',
          editorKind: 'composite-2d',
          fps: 30,
          width: 1920,
          height: 1080,
          durationInFrames: 90,
          tracks: [{ ...track, id: 'tb1' }],
          items: [
            {
              id: 'b-old',
              type: 'shape',
              trackId: 'tb1',
              from: 0,
              durationInFrames: 30,
              label: 'Old',
              shapeType: 'rectangle',
              fillColor: '#111111',
            } as unknown as TimelineItem,
          ],
          transitions: [],
          keyframes: [],
        },
      ])

      useCompositionNavigationStore.getState().resetToRoot()
      useCompositionNavigationStore.getState().enterComposition('comp-b', 'Nested B')
      usePlaybackStore.getState().setBusAudioEq(nestedEq)
      useItemsStore.getState().setItems([
        {
          id: 'b-live-edit',
          type: 'shape',
          trackId: 'tb1',
          from: 0,
          durationInFrames: 45,
          label: 'Live Edited',
          shapeType: 'ellipse',
          fillColor: '#22cc88',
        } as unknown as TimelineItem,
      ])

      const rootSeq = getExportableSequence(null)
      expect(rootSeq.busAudioEq).toEqual(rootEq)
      expect(rootSeq.inPoint).toBe(10)
      expect(rootSeq.outPoint).toBe(80)

      const snapPayload = buildNativeProjectPayload({
        snapshot: {
          tracks: rootSeq.tracks,
          items: rootSeq.items,
          transitions: rootSeq.transitions,
          keyframes: rootSeq.keyframes,
          fps: rootSeq.fps,
          width: rootSeq.width,
          height: rootSeq.height,
          busAudioEq: rootSeq.busAudioEq,
          masterBusDb: rootSeq.masterBusDb,
        },
        omitSubtitles: false,
      })
      const parsed = JSON.parse(snapPayload.projectJson) as {
        timeline: { compositions?: Array<{ id: string; items: Array<{ id: string }> }> }
      }
      const exportedB = parsed.timeline.compositions?.find((c) => c.id === 'comp-b')
      expect(exportedB?.items.map((i) => i.id)).toEqual(['b-live-edit'])
    } finally {
      useCompositionNavigationStore.getState().resetToRoot()
      useProjectStore.setState({ currentProject: prevProject })
      useItemsStore.getState().setTracks(prevTracks)
      useItemsStore.getState().setItems(prevItems)
      useCompositionsStore.getState().setCompositions(prevComps)
      usePlaybackStore.getState().setBusAudioEq(prevEq)
      useMarkersStore.getState().setMarkers(prevMarkers)
      useMarkersStore.getState().setInPoint(prevIn)
      useMarkersStore.getState().setOutPoint(prevOut)
    }
  })
})
