import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { CompositionItem, VideoItem } from '@/types/timeline'
import type { Project } from '@/types/project'
import type { MediaMetadata } from '@/types/storage'
import { installTestSessionBridge, makeTimelineTrack } from '@/features/timeline/test-helpers'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  buildWarpEffectParams,
  hydrateWarpStateFromEffects,
  usePuppetWarpStore,
} from '@/features/preview/components/puppet/puppet-store'
import { classifyExportPresetCategory } from '@/features/export/components/export-preset-grid'
import {
  buildOfxEffectParams,
  buildWasmEffectParams,
  persistImportedProjectJson,
  resolveAngleTimecode,
} from '../../toolbar-feature-dialogs'
import { dispatchItemMetadataPatch } from './item-patch'
import {
  computeClipTabActiveDots,
  parseMulticamSequenceFromMetadata,
} from './index'
import { buildGltfFlatFieldPatch, isGltfTimelineItem } from './scene3d-section'
import {
  buildCameraSolveSpawnTarget,
  sourceFrameToTimelineFrame,
  timelineFrameToSourceFrame,
} from './vfx-tracking-warp-section'
import {
  clampNestedTime,
  getNestedDurationSeconds,
  isTimeRemapEnabled,
  toggleTimeRemap,
} from './time-remap-utils'

function compItem(overrides: Partial<CompositionItem> = {}): CompositionItem {
  return {
    id: 'c1',
    type: 'composition',
    trackId: 't1',
    label: 'Nested',
    compositionId: 'comp-1',
    compositionWidth: 1920,
    compositionHeight: 1080,
    from: 100,
    durationInFrames: 120,
    ...overrides,
  }
}

describe('time remap bounds and activation state', () => {
  it('computes the last valid nested time and clamps within the composition', () => {
    const short = { fps: 30, durationInFrames: 31 }
    expect(getNestedDurationSeconds(short)).toBe(1)
    expect(getNestedDurationSeconds({ fps: 0, durationInFrames: 30 })).toBe(0)
    expect(getNestedDurationSeconds({ fps: 30, durationInFrames: 1 })).toBe(0)
    expect(clampNestedTime(-3, short)).toBe(0)
    expect(clampNestedTime(0.4, short)).toBe(0.4)
    expect(clampNestedTime(9, short)).toBe(1)
  })

  it('treats both stored timeRemap and a keyframe-only timeRemap lane as enabled', () => {
    const offItem = compItem()
    const keyframeOnly: ItemKeyframes = {
      itemId: 'c1',
      animationVersion: 2,
      properties: [
        {
          property: 'timeRemap',
          keyframes: [{ id: 'k0', frame: 0, value: 0.75, easing: 'linear' }],
        },
      ],
    }
    const unrelatedLane: ItemKeyframes = {
      itemId: 'c1',
      animationVersion: 2,
      properties: [
        {
          property: 'opacity',
          keyframes: [{ id: 'k1', frame: 0, value: 0.5, easing: 'linear' }],
        },
      ],
    }
    expect(isTimeRemapEnabled(offItem, undefined)).toBe(false)
    expect(isTimeRemapEnabled(offItem, unrelatedLane)).toBe(false)
    expect(isTimeRemapEnabled(compItem({ timeRemap: 0 }), undefined)).toBe(true)
    expect(isTimeRemapEnabled(offItem, keyframeOnly)).toBe(true)
  })
})

describe('toggleTimeRemap session contract', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', kind: 'video', order: 0 })])
    useTimelineSettingsStore.getState().setFps(60)
    useProjectStore.getState().setCurrentProject({
      id: 'proj-time-remap',
      name: 'Time Remap',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 60 },
    })
  })

  it('dispatches setTimeRemap at frame so Rust computes natural time with composition fps when sourceFps differs', async () => {
    // Parent timeline is 60 fps, nested composition is 24 fps (240 frames), item has sourceFps = 48 and sourceStart = 12.
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-1',
        name: 'Sub',
        fps: 24,
        width: 1920,
        height: 1080,
        durationInFrames: 240,
        tracks: [],
        items: [],
        transitions: [],
        keyframes: [],
      },
    ])
    useItemsStore.getState().setItems([compItem({ sourceStart: 12, sourceFps: 48, speed: 1 })])
    useKeyframesStore.getState().setKeyframes([])
    installTestSessionBridge()
    const bridge = window.editorHost!.session!
    const sent: EditorCommand[] = []
    const original = bridge.applyCommand.bind(bridge)
    vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, base, media) => {
      sent.push(typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command)
      return original(command, base, media)
    })

    toggleTimeRemap('c1', true, 160)
    await useSessionStore.getState().flush()

    expect(sent).toEqual([
      { op: 'setTimeRemap', composition_id: null, item_id: 'c1', enabled: true, frame: 160 },
    ])
    // 60 parent frames at 60 fps => 48 frames at sourceFps 48; + sourceStart 12 = nested frame 60.
    // Nested frame 60 at composition.fps = 24 is 2.5s (NOT 60 / 48 = 1.25s).
    const projected = useItemsStore.getState().itemById.c1 as CompositionItem
    expect(projected.timeRemap).toBeCloseTo(2.5, 9)

    toggleTimeRemap('c1', false, 160)
    await useSessionStore.getState().flush()

    expect(sent[1]).toEqual({ op: 'setTimeRemap', composition_id: null, item_id: 'c1', enabled: false })
    expect((useItemsStore.getState().itemById.c1 as CompositionItem).timeRemap).toBeUndefined()
  })
})

describe('Pass 2 P0/P1 inspector wiring & UX regressions', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useCompositionNavigationStore.setState({ activeCompositionId: null })
    useItemsStore.getState().setItems([])
    usePuppetWarpStore.getState().stopSession()
  })

  it('dispatchItemMetadataPatch merges sibling metadata keys and deletes keys on null (P2-DATA-01 / P2-DATA-10)', async () => {
    const prevDoc = useSessionStore.getState().lastCommittedDoc
    const dispatched: EditorCommand[] = []
    const dispatchSpy = vi
      .spyOn(useSessionStore.getState(), 'dispatchCommand')
      .mockImplementation(async (cmd) => {
        dispatched.push(cmd)
        return null
      })

    try {
      useSessionStore.setState({
        lastCommittedDoc: {
          schemaVersion: '2.1',
          metadata: { width: 1920, height: 1080, fps: 30 },
          timeline: {
            tracks: [],
            items: [
              {
                id: 'clip-meta-1',
                type: 'shape',
                trackId: 't1',
                from: 0,
                durationInFrames: 90,
                label: 'Shape',
                metadata: {
                  multicam: { id: 'mc-1', name: 'MC', angles: [] },
                },
              } as unknown as CompositionItem,
            ],
          },
        },
      })

      await dispatchItemMetadataPatch(
        'clip-meta-1',
        'particleSystem',
        { birthRate: 500 },
        { type: 'UPDATE_PARTICLE_SYSTEM' },
      )

      expect(dispatched).toHaveLength(1)
      const firstCmd = dispatched[0] as Extract<EditorCommand, { op: 'patchItems' }>
      expect(firstCmd.op).toBe('patchItems')
      const firstPatches = JSON.parse(firstCmd.patches_json) as Array<{
        id: string
        metadataPatch?: Record<string, unknown>
      }>
      expect(firstPatches).toEqual([
        {
          id: 'clip-meta-1',
          metadataPatch: { particleSystem: { birthRate: 500 } },
        },
      ])

      await dispatchItemMetadataPatch(
        'clip-meta-1',
        'multicam',
        null,
        { type: 'CLEAR_MULTICAM' },
      )
      expect(dispatched).toHaveLength(2)
      const secondCmd = dispatched[1] as Extract<EditorCommand, { op: 'patchItems' }>
      expect(secondCmd.op).toBe('patchItems')
      expect(JSON.parse(secondCmd.patches_json)).toEqual([
        {
          id: 'clip-meta-1',
          metadataPatch: { multicam: null },
        },
      ])
    } finally {
      dispatchSpy.mockRestore()
      useSessionStore.setState({ lastCommittedDoc: prevDoc })
    }
  })

  it('computes Icon-Tab active indicator dots accurately across all 6 domains (UX2-07 / P2-DATA-08)', () => {
    const baseClip: VideoItem = {
      id: 'v-dot-1',
      type: 'video',
      trackId: 't1',
      from: 0,
      durationInFrames: 90,
      label: 'Clip',
      src: '',
    }

    const cleanDots = computeClipTabActiveDots({
      selectedItems: [baseClip],
      audioPanelItems: [baseClip],
      hasKeyframes: false,
    })
    expect(cleanDots).toEqual({
      transform: false,
      content: false,
      effects: false,
      vfx3d: false,
      motion: false,
      audio: false,
    })

    useSessionStore.setState({
      lastCommittedDoc: {
        schemaVersion: '2.1',
        metadata: { width: 1920, height: 1080, fps: 30 },
        timeline: {
          tracks: [],
          items: [
            {
              ...baseClip,
              transform3d: { is3d: true },
              metadata: {
                particleSystem: { birthRate: 120 },
                multicam: {
                  id: 'mc-seq-1',
                  name: 'Cam Sync',
                  activeAngle: 0,
                  syncMethod: 'audio',
                  audioMode: { mode: 'followVideo' },
                  cuts: [],
                  angles: [
                    {
                      angleIndex: 0,
                      label: 'A',
                      mediaId: 'm1',
                      syncOffsetFrames: 0,
                      sourceStartFrames: 0,
                      audioEnabled: true,
                    },
                  ],
                },
              },
            } as unknown as VideoItem,
          ],
        },
      },
    })

    const activeClip: VideoItem = {
      ...baseClip,
      speed: 2,
      volume: -6,
      effects: [
        {
          id: 'fx-1',
          enabled: true,
          effect: { type: 'gpu-effect', gpuEffectType: 'gpu-gaussian-blur', params: { radius: 4 } },
        },
      ],
    }

    const activeDots = computeClipTabActiveDots({
      selectedItems: [activeClip],
      audioPanelItems: [activeClip],
      hasKeyframes: true,
    })
    expect(activeDots.transform).toBe(true)
    expect(activeDots.effects).toBe(true)
    expect(activeDots.vfx3d).toBe(true)
    expect(activeDots.motion).toBe(true)
    expect(activeDots.audio).toBe(true)

    const parsedMc = parseMulticamSequenceFromMetadata({
      id: 'mc-1',
      name: 'Interview',
      activeAngle: 1,
      syncMethod: 'timecode',
      audioMode: { mode: 'lockedAngle', angleIndex: 0 },
      cuts: [{ timelineFrame: 30, angleIndex: 1 }],
      angles: [
        {
          angleIndex: 0,
          label: 'Wide',
          mediaId: 'm1',
          syncOffsetFrames: 0,
          sourceStartFrames: 0,
          audioEnabled: true,
        },
      ],
    })
    expect(parsedMc?.id).toBe('mc-1')
    expect(parsedMc?.audioMode).toEqual({ mode: 'lockedAngle', angleIndex: 0 })
    expect(parsedMc?.cuts).toHaveLength(1)
  })

  it('persists Warp edits via undoable addEffect / updateEffectParam and hydrates from item.effects (P2-DATA-03 / GPU2-02)', () => {
    const clip: VideoItem = {
      id: 'warp-clip-1',
      type: 'video',
      trackId: 't1',
      from: 0,
      durationInFrames: 90,
      label: 'Hero',
      src: '',
      effects: [],
    }
    useItemsStore.getState().setItems([clip])

    const sent: EditorCommand[] = []
    const spy = vi
      .spyOn(useSessionStore.getState(), 'dispatchCommand')
      .mockImplementation(async (cmd) => {
        sent.push(cmd)
        return null
      })

    try {
      const store = usePuppetWarpStore.getState()
      store.startSession('warp-clip-1', 'puppet')
      const pin = store.addPin([320, 180], 'position')
      store.movePin(pin.id, [360, 200])

      expect(sent).toHaveLength(2)
      expect(sent[0]?.op).toBe('addEffect')
      const addCmd = sent[0] as Extract<EditorCommand, { op: 'addEffect' }>
      expect(addCmd.kind).toBe('gpu-puppet')
      expect(typeof addCmd.params.pins).toBe('string')
      expect(sent[1]?.op).toBe('updateEffectParam')
      const updateCmd = sent[1] as Extract<EditorCommand, { op: 'updateEffectParam' }>
      expect(updateCmd.param).toBe('pins')
      expect(JSON.parse(String(updateCmd.value))).toHaveLength(1)

      // Liquify brush camelCase serialization & round-trip hydration.
      store.setToolMode('liquify')
      store.setLiquifyBrush('twirl-cw')
      store.addLiquifyStroke([
        [0.25, 0.25],
        [0.5, 0.5],
      ])
      const liqParams = buildWarpEffectParams('liquify', usePuppetWarpStore.getState())
      const parsedSpec = JSON.parse(String(liqParams.params.spec)) as {
        strokes: Array<{ brush: string }>
      }
      expect(parsedSpec.strokes[0]?.brush).toBe('twirlCw')

      const hydrated = hydrateWarpStateFromEffects([
        {
          id: 'fx-liq-1',
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: 'gpu-liquify',
            params: liqParams.params,
          },
        },
      ])
      expect(hydrated.detectedMode).toBe('liquify')
      expect(hydrated.liquifyStrokes[0]?.brush).toBe('twirl-cw')
    } finally {
      spy.mockRestore()
    }
  })

  it('persists Interchange / AE imported projectJson as a new project in storage (P2-DATA-02)', async () => {
    const savedProjects: Project[] = []
    const importedJson = JSON.stringify({
      name: 'AE Comp Import',
      metadata: { width: 3840, height: 2160, fps: 24 },
      timeline: {
        tracks: [{ id: 't1', name: 'V1', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 }],
        items: [{ id: 'i1', trackId: 't1', from: 0, durationInFrames: 120, label: 'Shot', type: 'video' }],
      },
    })

    const saved = await persistImportedProjectJson(
      importedJson,
      'Fallback',
      { width: 1920, height: 1080, fps: 30 },
      async (proj) => {
        savedProjects.push(proj)
        return proj
      },
    )

    expect(savedProjects).toHaveLength(1)
    expect(saved.name).toBe('AE Comp Import')
    expect(saved.metadata.width).toBe(3840)
    expect(saved.metadata.fps).toBe(24)
    expect(saved.duration).toBe(5)
    expect(useProjectStore.getState().projects.some((p) => p.id === saved.id)).toBe(true)
  })

  it('converts tracker timeline <-> source frames and spawns ApplyCameraSolve layers at [100,100,100] scale (P2-DATA-06)', () => {
    const clip: VideoItem = {
      id: 'trk-1',
      type: 'video',
      trackId: 't1',
      from: 100,
      durationInFrames: 60,
      sourceStart: 200,
      sourceFps: 60,
      speed: 2,
      label: 'Aerial.mp4',
      src: '',
    }

    // At timeline frame 115 (15 timeline frames into 30fps clip at 2x speed, 60fps source):
    // 15 * 2 * (60/30) = 60 source frames after sourceStart 200 -> source frame 260.
    expect(timelineFrameToSourceFrame(115, clip, 30)).toBe(260)
    expect(sourceFrameToTimelineFrame(260, clip, 30)).toBe(115)

    // Speed-ramped clip (linear ramp 1x -> 3x over 60 timeline frames at 30fps):
    // At local frame 30: integral of (1 + 2*(t/60)) from 0..30 = 30 + 30^2/60 = 45 source frames.
    const rampedClip: VideoItem = {
      id: 'trk-ramp',
      type: 'video',
      trackId: 't1',
      from: 50,
      durationInFrames: 60,
      sourceStart: 100,
      sourceFps: 30,
      speed: 1,
      speedCurve: {
        keys: [
          { frame: 0, speed: 1, ease: 'linear' },
          { frame: 60, speed: 3, ease: 'linear' },
        ],
      },
      label: 'Ramp.mp4',
      src: '',
    }
    expect(timelineFrameToSourceFrame(80, rampedClip, 30)).toBe(145)
    expect(sourceFrameToTimelineFrame(145, rampedClip, 30)).toBe(80)

    const textSpawn = buildCameraSolveSpawnTarget('createTextAndCamera', 't1', [10, 20, 30], 'sp-1')
    expect(textSpawn?.scale).toEqual([100, 100, 100])
    expect(textSpawn?.kind).toEqual({ kind: 'text' })

    const catcherSpawn = buildCameraSolveSpawnTarget('createShadowCatcher', 't1', [0, 0, 0], 'sp-2')
    expect(catcherSpawn?.scale).toEqual([100, 100, 100])
    expect(catcherSpawn?.kind).toEqual({ kind: 'shadowCatcher' })

    const nullSpawn = buildCameraSolveSpawnTarget('createNullAndCamera', 't1', [0, 0, 0], 'sp-3')
    expect(nullSpawn?.scale).toEqual([100, 100, 100])
    expect(nullSpawn?.kind).toEqual({ kind: 'null' })
  })

  it('writes OFX pluginId/pluginName/bundlePath, WASM wasmPath, flat glTF keys, and embedded multicam timecode (GPU2-04 / P2-DATA-01 / P2-DATA-08)', () => {
    const ofxParams = buildOfxEffectParams({
      id: 'com.vendor.glow',
      name: 'Vendor Glow',
      grouping: 'Stylize',
      description: '',
      version: '1.0',
      apiVersion: 1,
      bundlePath: '/Library/OFX/Plugins/VendorGlow.ofx.bundle',
      supportedContexts: ['OfxImageEffectContextFilter'],
      gpu: { metal: true, cuda: false, opencl: false, opengl: false },
      parameters: [
        {
          name: 'intensity',
          label: 'Intensity',
          scriptName: 'intensity',
          hint: '',
          paramType: 'double',
          defaultValue: { kind: 'double', value: 0.75 },
          choices: [],
          animatable: true,
          secret: false,
          enabled: true,
        },
      ],
      builtin: false,
    })
    expect(ofxParams.pluginId).toBe('com.vendor.glow')
    expect(ofxParams.pluginName).toBe('Vendor Glow')
    expect(ofxParams.bundlePath).toBe('/Library/OFX/Plugins/VendorGlow.ofx.bundle')
    expect(ofxParams.intensity).toBe(0.75)

    const wasmParams = buildWasmEffectParams(
      {
        id: 'org.example.tint',
        name: 'Tint',
        version: '1.0.0',
        author: 'Dev',
        description: '',
        kind: 'effect',
        abiVersion: 1,
        sha256: 'abc',
        byteLen: 1024,
        sandbox: {
          zeroFilesystem: true,
          zeroNetwork: true,
          zeroImports: true,
          maxMemoryBytes: 64 * 1024 * 1024,
          maxFuelPerFrame: 1_000_000,
        },
        parameters: [
          {
            name: 'gain',
            label: 'Gain',
            paramType: 'float',
            defaultJson: '1.5',
            animatable: true,
          },
        ],
        builtin: false,
      },
      '/plugins/tint.wasm',
    )
    expect(wasmParams.pluginId).toBe('org.example.tint')
    expect(wasmParams.wasmPath).toBe('/plugins/tint.wasm')
    expect(wasmParams.gain).toBe(1.5)

    const gltfFlat = buildGltfFlatFieldPatch({
      mediaId: 'm-glb',
      scale: 2.5,
      iblIntensity: 1.4,
      castsShadows: true,
      receivesShadows: false,
      metallicOverride: 0.8,
      roughnessOverride: 0.2,
      baseColorTint: [1, 0.9, 0.8, 1],
    })
    expect(gltfFlat).toEqual({
      scale: 2.5,
      iblIntensity: 1.4,
      castsShadows: true,
      receivesShadows: false,
      metallicOverride: 0.8,
      roughnessOverride: 0.2,
      baseColorTint: [1, 0.9, 0.8, 1],
    })
    const gltfBase = {
      mediaId: 'm-glb',
      scale: 2.5,
      iblIntensity: 1.4,
      castsShadows: true,
      receivesShadows: false,
      metallicOverride: 0.8,
      roughnessOverride: 0.2,
      baseColorTint: [1, 0.9, 0.8, 1] as const,
    }
    expect(buildGltfFlatFieldPatch(gltfBase, gltfBase)).toEqual({})
    expect(
      buildGltfFlatFieldPatch({ ...gltfBase, scale: 3.0, baseColorTint: [1, 0.5, 0.8, 1] }, gltfBase),
    ).toEqual({
      scale: 3.0,
      baseColorTint: [1, 0.5, 0.8, 1],
    })
    expect(
      isGltfTimelineItem(
        { id: 'g1', type: 'video', trackId: 't1', from: 0, durationInFrames: 30, label: 'Drone', src: '' },
        { id: 'g1', type: 'gltf' },
      ),
    ).toBe(true)

    const mediaWithTc = {
      id: 'm-tc',
      fps: 25,
      timecode: '01:12:34:10',
    } as unknown as MediaMetadata
    expect(
      resolveAngleTimecode(
        { angleIndex: 0, label: 'A', mediaId: 'm-tc', sourceStartFrames: 0, syncOffsetFrames: 0, audioEnabled: true },
        { 'm-tc': mediaWithTc },
        30,
      ),
    ).toEqual({ timecode: '01:12:34:10', fps: 25 })
    expect(
      resolveAngleTimecode(
        { angleIndex: 1, label: 'B', mediaId: 'missing', sourceStartFrames: 0, syncOffsetFrames: 0, audioEnabled: true },
        {},
        30,
      ),
    ).toEqual({ timecode: '00:00:00:00', fps: 30 })

    expect(classifyExportPresetCategory('youtube-4k')).toBe('web')
    expect(classifyExportPresetCategory('master-prores')).toBe('master')
    expect(classifyExportPresetCategory('prores-4444-alpha')).toBe('alpha')
    expect(classifyExportPresetCategory('openexr-16f')).toBe('sequence')
  })
})
