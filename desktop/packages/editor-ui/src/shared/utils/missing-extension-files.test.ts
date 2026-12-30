import { afterEach, describe, expect, it, vi } from 'vitest'
import { i18n } from '@/i18n'
import { setEditorExtensions } from '@/extensions'
import { makeTimelineTrack, makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { assessExportPreflight } from '@/features/export/utils/export-preflight'
import { assertShadowPiecesPresent } from '@/features/export/utils/native-render-pipeline'
import type { CompositionItem, TimelineItem } from '@/types/timeline'
import { collectMissingExtensionFiles, collectProjectMissingExtensionFiles } from './missing-extension-files'

const BASE_EXPORT_SETTINGS = {
  mode: 'video' as const,
  codec: 'h264' as const,
  videoContainer: 'mp4' as const,
  quality: 'high' as const,
  resolution: { width: 1280, height: 720 },
  audioBitrate: '192k',
  videoBitrate: 8_000_000,
  subtitleMode: 'off' as const,
  renderWholeProject: true,
}

describe('Missing extension files across toolbar, preflight, and range-checked native export', () => {
  const prevWindow = (globalThis as { window?: unknown }).window

  afterEach(async () => {
    setEditorExtensions({})
    ;(globalThis as { window?: unknown }).window = prevWindow
    await i18n.changeLanguage('en')
  })

  it('deduplicates missing extension files by id across split root clips and nested compositions', () => {
    const splitA = makeTimelineVideoItem({ id: 'v1', from: 0, label: 'Flight A' })
    const splitB = makeTimelineVideoItem({ id: 'v2', from: 60, label: 'Flight A (2)' })
    const nestedClip = makeTimelineVideoItem({ id: 'v3', from: 0, label: 'Nested Drone' })

    const missingFilesOf = (raw: unknown) => {
      const item = raw as TimelineItem
      if (item.id === 'v1' || item.id === 'v2') {
        return [{ id: 'media/m1/shadow/0_60.mp4', label: '0_60.mp4', clipName: item.label }]
      }
      if (item.id === 'v3') {
        return [
          { id: 'media/m1/shadow/0_60.mp4', label: '0_60.mp4', clipName: item.label },
          { id: 'media/m2/shadow/10_40.mp4', label: '10_40.mp4', clipName: item.label },
        ]
      }
      return []
    }

    const summary = collectMissingExtensionFiles(
      [splitA, splitB],
      [{ items: [nestedClip] }],
      missingFilesOf,
    )
    expect(summary.files.map((f) => f.id)).toEqual([
      'media/m1/shadow/0_60.mp4',
      'media/m2/shadow/10_40.mp4',
    ])
    expect(summary.clipNames).toEqual(['Flight A', 'Flight A (2)', 'Nested Drone'])

    // When a nested comp is open, active items + root snapshot + other comps are all scanned once
    const openCompSummary = collectProjectMissingExtensionFiles({
      activeItems: [nestedClip],
      activeCompositionId: 'comp-1',
      rootSnapshotItems: [splitA],
      compositions: [
        { id: 'comp-1', items: [] },
        { id: 'comp-2', items: [splitB] },
      ],
      missingFilesOf,
    })
    expect(openCompSummary.files).toHaveLength(2)
  })

  it('blocks export preflight with clip names for missing extension files in root and nested compositions', async () => {
    const nestedClip = makeTimelineVideoItem({ id: 'v-nested', from: 0, label: 'Alpine Shot' })
    const compRef: CompositionItem = {
      id: 'comp-item-1',
      type: 'composition',
      compositionId: 'comp-1',
      compositionWidth: 1280,
      compositionHeight: 720,
      trackId: 't1',
      from: 0,
      durationInFrames: 90,
      label: 'Precomp',
    }
    setEditorExtensions({
      missingFilesOf: (raw) => {
        const item = raw as TimelineItem
        if (item.id === 'v-nested') {
          return [{ id: 'media/m9/shadow/0_30.mp4', label: '0_30.mp4', clipName: item.label }]
        }
        return []
      },
    })

    const result = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 90,
      supportedVideoCodecs: ['avc'],
      composition: {
        fps: 30,
        durationInFrames: 90,
        width: 1280,
        height: 720,
        tracks: [makeTimelineTrack({ id: 't1', items: [compRef] })],
      },
      compositions: [{ id: 'comp-1', items: [nestedClip] }],
    })

    expect(result.canExport).toBe(false)
    const check = result.checks.find((c) => c.id === 'missing-extension-files-blocks-export')
    expect(check).toBeDefined()
    expect(check?.severity).toBe('error')
    expect(check?.detailParams).toMatchObject({ count: 1, clips: 'Alpine Shot' })
    expect(check?.fixParams).toMatchObject({ count: 1, clips: 'Alpine Shot' })

    // Also catches missing extension files passed via flat `items` when `track.items` is empty (schema 2.1)
    const flatResult = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 90,
      supportedVideoCodecs: ['avc'],
      composition: {
        fps: 30,
        durationInFrames: 90,
        width: 1280,
        height: 720,
        tracks: [makeTimelineTrack({ id: 't1' })],
      },
      items: [compRef],
      compositions: [{ id: 'comp-1', items: [nestedClip] }],
    })
    expect(flatResult.canExport).toBe(false)
    expect(
      flatResult.checks.find((c) => c.id === 'missing-extension-files-blocks-export')?.detailParams,
    ).toMatchObject({ count: 1, clips: 'Alpine Shot' })
  })

  it('assertShadowPiecesPresent only refuses missing pieces overlapping the exported range and localizes errors', async () => {
    const statPaths = vi.fn(async () => ({}))
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { files: { statPaths } },
    }

    const projectJson = JSON.stringify({
      metadata: { fps: 30, width: 1280, height: 720 },
      timeline: {
        tracks: [{ id: 't1', visible: true }],
        items: [
          {
            id: 'c1',
            type: 'video',
            trackId: 't1',
            from: 0,
            durationInFrames: 90,
            sourceStart: 0,
            sourceEnd: 90,
            sourceFps: 30,
            shadowRemoval: {
              pieces: [{ jobId: 'j1', path: 'media/m1/shadow/0_30.mp4', startFrame: 0, frames: 30 }],
              ranges: [{ jobId: 'j1', startFrame: 0, endFrame: 30 }],
            },
          },
        ],
      },
    })

    // Exporting frames [40, 90) does NOT overlap missing piece [0, 30) -> must pass
    await expect(
      assertShadowPiecesPresent(projectJson, { 'media/m1/shadow/0_30.mp4': '/ws/missing.mp4' }, {
        fromFrame: 40,
        toFrame: 90,
      }),
    ).resolves.toBeUndefined()

    // Exporting frames [10, 50) DOES overlap missing piece [0, 30) -> must refuse
    await expect(
      assertShadowPiecesPresent(projectJson, { 'media/m1/shadow/0_30.mp4': '/ws/missing.mp4' }, {
        fromFrame: 10,
        toFrame: 50,
      }),
    ).rejects.toThrow(/missing or empty/i)

    // Missing from mediaFiles map inside range -> refuses with path-missing message
    await expect(
      assertShadowPiecesPresent(projectJson, {}, { fromFrame: 0, toFrame: 30 }),
    ).rejects.toThrow(/missing from disk/i)

    // Trimmed clip whose sourceStart is past the missing piece -> must pass
    const trimmedProjectJson = JSON.stringify({
      metadata: { fps: 30, width: 1280, height: 720 },
      timeline: {
        tracks: [{ id: 't1', visible: true }],
        items: [
          {
            id: 'c1',
            type: 'video',
            trackId: 't1',
            from: 0,
            durationInFrames: 60,
            sourceStart: 30,
            sourceEnd: 90,
            sourceFps: 30,
            shadowRemoval: {
              pieces: [{ jobId: 'j1', path: 'media/m1/shadow/0_30.mp4', startFrame: 0, frames: 30 }],
              ranges: [{ jobId: 'j1', startFrame: 0, endFrame: 30 }],
            },
          },
        ],
      },
    })
    await expect(
      assertShadowPiecesPresent(trimmedProjectJson, {}, { fromFrame: 0, toFrame: 60 }),
    ).resolves.toBeUndefined()

    const { changeAppLanguage, i18n } = await import('@/i18n')
    const prevLang = i18n.language
    try {
      await changeAppLanguage('en')
      expect(
        i18n.t('export.preflight.checks.missing-extension-files-blocks-export.fix', {
          count: 1,
          clips: 'Alpine Shot',
        }),
      ).toContain('the missing file before')
      expect(
        i18n.t('export.preflight.checks.missing-extension-files-blocks-export.fix', {
          count: 2,
          clips: 'Alpine Shot, Ridge Shot',
        }),
      ).toContain('the missing files before')
      await changeAppLanguage('it')
      expect(
        i18n.t('export.preflight.checks.missing-extension-files-blocks-export.fix', {
          count: 1,
          clips: 'Alpine Shot',
        }),
      ).toContain('il file mancante')
      expect(
        i18n.t('export.preflight.checks.missing-extension-files-blocks-export.fix', {
          count: 2,
          clips: 'Alpine Shot, Ridge Shot',
        }),
      ).toContain('i file mancanti')
    } finally {
      await changeAppLanguage(prevLang)
    }
  })

  it('preflight excludes missing files outside In/Out range, trimmed out, or on hidden tracks/items', async () => {
    const visibleClip = makeTimelineVideoItem({
      id: 'v-main',
      trackId: 't-visible',
      from: 0,
      durationInFrames: 90,
      sourceStart: 0,
      sourceEnd: 90,
      sourceFps: 30,
      label: 'Main Shot',
    })
    const hiddenTrackClip = makeTimelineVideoItem({
      id: 'v-hidden-track',
      trackId: 't-hidden',
      from: 0,
      durationInFrames: 90,
      label: 'Hidden Track Clip',
    })
    const guideClip = makeTimelineVideoItem({
      id: 'v-guide',
      trackId: 't-visible',
      from: 0,
      durationInFrames: 90,
      isGuide: true,
      label: 'Guide Clip',
    })
    const trimmedClip = makeTimelineVideoItem({
      id: 'v-trimmed',
      trackId: 't-visible',
      from: 90,
      durationInFrames: 60,
      sourceStart: 40,
      sourceEnd: 100,
      sourceFps: 30,
      label: 'Trimmed Shot',
    })
    const reversedClip = makeTimelineVideoItem({
      id: 'v-reversed',
      trackId: 't-visible',
      from: 150,
      durationInFrames: 60,
      sourceStart: 0,
      sourceEnd: 90,
      sourceFps: 30,
      isReversed: true,
      label: 'Reversed Shot',
    })
    const fastClip = makeTimelineVideoItem({
      id: 'v-fast',
      trackId: 't-visible',
      from: 210,
      durationInFrames: 30,
      sourceStart: 0,
      sourceEnd: 60,
      sourceFps: 30,
      speed: 2,
      label: 'Fast Shot',
    })

    const missingFilesOf = (raw: unknown) => {
      const item = raw as TimelineItem
      if (item.id === 'v-main') {
        return [{ id: 'f-main', label: '0_30.mp4', clipName: item.label, startFrame: 0, endFrame: 30 }]
      }
      if (item.id === 'v-hidden-track') {
        return [{ id: 'f-hidden', label: 'hidden.mp4', clipName: item.label, startFrame: 0, endFrame: 90 }]
      }
      if (item.id === 'v-guide') {
        return [{ id: 'f-guide', label: 'guide.mp4', clipName: item.label, startFrame: 0, endFrame: 90 }]
      }
      if (item.id === 'v-trimmed') {
        return [{ id: 'f-trimmed', label: '0_30.mp4', clipName: item.label, startFrame: 0, endFrame: 30 }]
      }
      if (item.id === 'v-reversed') {
        // Reversed clip plays source frames [30, 89], so [0, 30) is trimmed out
        return [{ id: 'f-rev', label: '0_30.mp4', clipName: item.label, startFrame: 0, endFrame: 30 }]
      }
      if (item.id === 'v-fast') {
        // 2x speed over 30 timeline frames plays source [0, 58]; [40, 50) falls in second half [15, 30)
        return [{ id: 'f-fast', label: '40_50.mp4', clipName: item.label, startFrame: 40, endFrame: 50 }]
      }
      return []
    }

    const tracks = [
      {
        id: 't-visible',
        name: 'V1',
        height: 60,
        locked: false,
        visible: true,
        muted: false,
        solo: false,
        order: 0,
        items: [visibleClip, guideClip, trimmedClip, reversedClip, fastClip],
      },
      {
        id: 't-hidden',
        name: 'V2',
        height: 60,
        locked: false,
        visible: false,
        muted: false,
        solo: false,
        order: 1,
        items: [hiddenTrackClip],
      },
    ]

    // Toolbar project summary still reports all 6 missing files across the project
    expect(
      collectProjectMissingExtensionFiles({
        activeItems: [visibleClip, hiddenTrackClip, guideClip, trimmedClip, reversedClip, fastClip],
        activeCompositionId: null,
        compositions: [],
        missingFilesOf,
      }).files,
    ).toHaveLength(6)

    // In/Out [30, 225) skips:
    // - v-main [0, 30) (outside In/Out)
    // - v-hidden-track (hidden track)
    // - v-guide (guide layer)
    // - v-trimmed [0, 30) (trimmed out by sourceStart: 40)
    // - v-reversed [0, 30) (reversed clip only reads [30, 89])
    // - v-fast [40, 50) (In/Out ends at 225 => clip frames [0, 14] => source [0, 28])
    const cleanRange = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 195,
      exportRange: { fromFrame: 30, toFrame: 225 },
      supportedVideoCodecs: ['avc'],
      composition: { fps: 30, durationInFrames: 195, width: 1280, height: 720, tracks },
      missingFilesOf,
    })
    expect(cleanRange.canExport).toBe(true)
    expect(cleanRange.checks.find((c) => c.id === 'missing-extension-files-blocks-export')).toBeUndefined()

    // In/Out [225, 240) overlaps v-fast source frames [30, 58] -> blocks on Fast Shot
    const fastBlocked = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 15,
      exportRange: { fromFrame: 225, toFrame: 240 },
      supportedVideoCodecs: ['avc'],
      composition: { fps: 30, durationInFrames: 15, width: 1280, height: 720, tracks },
      missingFilesOf,
    })
    expect(fastBlocked.canExport).toBe(false)
    expect(
      fastBlocked.checks.find((c) => c.id === 'missing-extension-files-blocks-export')?.detailParams,
    ).toMatchObject({ count: 1, clips: 'Fast Shot' })
  })

  it.each([
    { speed: 4, missing: 1, blocked: true },
    { speed: 4, missing: 8, blocked: false },
    { speed: 0.5, smoothSlowMotion: 'optical-flow', missing: 2, blocked: false },
    { speed: 0.5, smoothSlowMotion: 'blend', missing: 2, blocked: true },
  ])('checks only decoded shutter samples at frame 1 ($speed×, missing $missing, $smoothSlowMotion)', async ({
    speed, missing, smoothSlowMotion, blocked,
  }) => {
    ;(globalThis as { window?: unknown }).window = { editorHost: { files: { statPaths: async () => ({}) } } }
    const item = {
      ...makeTimelineVideoItem({ speed, from: 0 }),
      motionBlur: { shutterDegrees: 360, smoothSlowMotion },
      shadowRemoval: { pieces: [{ jobId: 'lost', startFrame: missing, frames: 1 }], ranges: [] },
    }
    const json = JSON.stringify({ metadata: { fps: 30 }, timeline: { items: [item] } })
    const check = assertShadowPiecesPresent(json, { lost: '/ws/lost.mp4' }, { fromFrame: 1, toFrame: 2 })
    if (blocked) await expect(check).rejects.toThrow(/missing or empty/i)
    else await expect(check).resolves.toBeUndefined()
  })

  it.each([
    { missing: 4, blocked: false },
    { missing: 5, blocked: true },
    { missing: 9, nested: true, blocked: false },
    { missing: 11, nested: true, blocked: true },
    { missing: 499_999_999, duration: 500_000_000, blocked: false },
  ])('checks sampled frames in both preflights (24→30 fps, missing $missing)', async ({
    missing, nested, blocked, duration = 5,
  }) => {
    ;(globalThis as { window?: unknown }).window = { editorHost: { files: { statPaths: async () => ({}) } } }
    const wrapper: CompositionItem = {
      id: 'outer', type: 'composition', compositionId: 'comp', trackId: 'track-v1', label: 'Compound',
      compositionWidth: 1280, compositionHeight: 720, from: 0, durationInFrames: duration,
    }
    const inner = { ...wrapper, id: 'inner', compositionId: 'child', from: 1, sourceStart: 3, speed: 2 }
    const leaf = makeTimelineVideoItem({
      durationInFrames: 1_000_000_000,
      sourceDuration: 1_000_000_000,
      sourceEnd: 1_000_000_000,
      shadowRemoval: {
        mark: { x: 0, y: 0, radius: 1, sourceFrame: missing },
        pieces: [{ jobId: 'lost', path: 'media/lost.mp4', startFrame: missing, frames: 1 }],
        ranges: [],
      },
    })
    // Root 0..4 samples 0, 1, 2, 3, 5. The second wrapper maps those in its span to 3, 5, 7, 11.
    const compositions = [
      { id: 'comp', fps: 30, items: nested ? [inner] : [leaf] },
      { id: 'child', fps: 30, items: [leaf] },
    ]
    const tracks = [makeTimelineTrack({ items: [wrapper] })]
    const exportRange = { fromFrame: 0, toFrame: duration }
    const result = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 24, durationFrames: duration, exportRange, supportedVideoCodecs: ['avc'],
      composition: { fps: 24, durationInFrames: duration, width: 1280, height: 720, tracks },
      compositions,
      missingFilesOf: () => [{ id: 'lost', label: 'lost', clipName: leaf.label, startFrame: missing, endFrame: missing + 1 }],
    })
    expect.soft(result.canExport).toBe(!blocked)
    const json = JSON.stringify({ metadata: { fps: 24 }, timeline: { items: [wrapper], compositions } })
    const check = assertShadowPiecesPresent(json, { lost: '/ws/lost.mp4' }, exportRange)
    if (blocked) await expect(check).rejects.toThrow(/missing or empty/i)
    else await expect(check).resolves.toBeUndefined()
  })

  it('respects differing nested composition fps in both export preflight and assertShadowPiecesPresent', async () => {
    const nestedClip = makeTimelineVideoItem({
      id: 'v-nested-60',
      trackId: 'nt1',
      from: 0,
      durationInFrames: 120,
      sourceStart: 0,
      sourceEnd: 120,
      sourceFps: 60,
      label: 'High FPS Shot',
    })
    const compRef: CompositionItem = {
      id: 'comp-ref',
      type: 'composition',
      compositionId: 'comp-60',
      compositionWidth: 1280,
      compositionHeight: 720,
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Precomp 60fps',
    }
    const missingFilesOf = (raw: unknown) => {
      const item = raw as TimelineItem
      if (item.id === 'v-nested-60') {
        return [{ id: 'f-nested-80', label: '80_100.mp4', clipName: item.label, startFrame: 80, endFrame: 100 }]
      }
      return []
    }
    const compositions = [
      { id: 'comp-60', fps: 60, tracks: [makeTimelineTrack({ id: 'nt1' })], items: [nestedClip] },
    ]
    const rootTracks = [makeTimelineTrack({ id: 't1', items: [compRef] })]

    // Root [0, 30) at 30fps maps to nested [0, 58] at 60fps -> [80, 100) does NOT overlap
    const firstSecond = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 30,
      exportRange: { fromFrame: 0, toFrame: 30 },
      supportedVideoCodecs: ['avc'],
      composition: { fps: 30, durationInFrames: 30, width: 1280, height: 720, tracks: rootTracks },
      compositions,
      missingFilesOf,
    })
    expect(firstSecond.canExport).toBe(true)

    // Root [30, 60) at 30fps maps to nested [60, 118] at 60fps -> [80, 100) DOES overlap
    const secondSecond = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 30,
      exportRange: { fromFrame: 30, toFrame: 60 },
      supportedVideoCodecs: ['avc'],
      composition: { fps: 30, durationInFrames: 30, width: 1280, height: 720, tracks: rootTracks },
      compositions,
      missingFilesOf,
    })
    expect(secondSecond.canExport).toBe(false)
    expect(
      secondSecond.checks.find((c) => c.id === 'missing-extension-files-blocks-export')?.detailParams,
    ).toMatchObject({ count: 1, clips: 'High FPS Shot' })

    // Verify assertShadowPiecesPresent matches the exact same 30fps -> 60fps nested comp mapping
    const statPaths = vi.fn(async () => ({}))
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { files: { statPaths } },
    }
    const nestedProjectJson = JSON.stringify({
      metadata: { fps: 30, width: 1280, height: 720 },
      timeline: {
        tracks: [{ id: 't1', visible: true }],
        items: [compRef],
        compositions: [
          {
            id: 'comp-60',
            fps: 60,
            tracks: [{ id: 'nt1', visible: true }],
            items: [
              {
                ...nestedClip,
                shadowRemoval: {
                  pieces: [{ jobId: 'j1', path: 'media/m1/shadow/80_20.mp4', startFrame: 80, frames: 20 }],
                  ranges: [{ jobId: 'j1', startFrame: 80, endFrame: 100 }],
                },
              },
            ],
          },
        ],
      },
    })

    await expect(
      assertShadowPiecesPresent(nestedProjectJson, {}, { fromFrame: 0, toFrame: 30 }),
    ).resolves.toBeUndefined()
    await expect(
      assertShadowPiecesPresent(nestedProjectJson, {}, { fromFrame: 30, toFrame: 60 }),
    ).rejects.toThrow(/missing from disk/i)
  })

  it('assertShadowPiecesPresent ignores older missing pieces completely superseded by newer present pieces', async () => {
    const statPaths = vi.fn(async (paths: string[]) =>
      Object.fromEntries(
        paths.map((p) => [p, p.includes('new.mp4') ? { exists: true, size: 1024 } : { exists: false, size: 0 }]),
      ),
    )
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { files: { statPaths } },
    }

    const supersededJson = JSON.stringify({
      metadata: { fps: 30, width: 1280, height: 720 },
      timeline: {
        tracks: [{ id: 't1', visible: true }],
        items: [
          {
            id: 'c1',
            type: 'video',
            trackId: 't1',
            from: 0,
            durationInFrames: 60,
            sourceStart: 0,
            sourceEnd: 60,
            sourceFps: 30,
            shadowRemoval: {
              pieces: [
                { jobId: 'j-old', path: 'media/m1/shadow/old.mp4', startFrame: 0, frames: 60 },
                { jobId: 'j-new', path: 'media/m1/shadow/new.mp4', startFrame: 0, frames: 30 },
              ],
              ranges: [
                { jobId: 'j-old', startFrame: 0, endFrame: 60 },
                { jobId: 'j-new', startFrame: 0, endFrame: 30 },
              ],
            },
          },
        ],
      },
    })

    const mediaFiles = {
      'media/m1/shadow/old.mp4': '/ws/old.mp4',
      'media/m1/shadow/new.mp4': '/ws/new.mp4',
    }

    // [0, 30) is completely superseded by j-new (present) -> must pass!
    await expect(
      assertShadowPiecesPresent(supersededJson, mediaFiles, { fromFrame: 0, toFrame: 30 }),
    ).resolves.toBeUndefined()

    // [20, 40) uses j-old on [30, 40) (missing) -> must refuse!
    await expect(
      assertShadowPiecesPresent(supersededJson, mediaFiles, { fromFrame: 20, toFrame: 40 }),
    ).rejects.toThrow(/missing or empty/i)

    // Rust resolve_shadow_piece_index rule: if older missing piece owns a range while newer present piece does not,
    // older piece still wins on those frames and must refuse export.
    const rangePriorityJson = JSON.stringify({
      metadata: { fps: 30, width: 1280, height: 720 },
      timeline: {
        tracks: [{ id: 't1', visible: true }],
        items: [
          {
            id: 'c1',
            type: 'video',
            trackId: 't1',
            from: 0,
            durationInFrames: 30,
            sourceStart: 0,
            sourceEnd: 30,
            sourceFps: 30,
            shadowRemoval: {
              pieces: [
                { jobId: 'j-old', path: 'media/m1/shadow/old.mp4', startFrame: 0, frames: 30 },
                { jobId: 'j-new', path: 'media/m1/shadow/new.mp4', startFrame: 0, frames: 30 },
              ],
              ranges: [{ jobId: 'j-old', startFrame: 0, endFrame: 30 }],
            },
          },
        ],
      },
    })
    await expect(
      assertShadowPiecesPresent(rangePriorityJson, mediaFiles, { fromFrame: 0, toFrame: 30 }),
    ).rejects.toThrow(/missing or empty/i)
  })

  it('detects timeRemap keyframe lanes without static item.timeRemap in both preflight and canonical 2.1 export', async () => {
    const { uiKeyframesToCanonical21 } = await import('@/shared/projects/migrations/canonical-keyframes')
    const compRef = {
      id: 'comp-ref-remap',
      type: 'composition' as const,
      trackId: 't1',
      from: 0,
      durationInFrames: 30,
      compositionId: 'comp-remap',
      label: 'Remapped Comp',
      compositionWidth: 1280,
      compositionHeight: 720,
    }
    const lateNestedClip = makeTimelineVideoItem({
      id: 'nested-late',
      trackId: 't-nested',
      from: 90,
      durationInFrames: 30,
      sourceStart: 0,
      sourceEnd: 30,
      sourceFps: 30,
      label: 'Late Nested Shot',
    })
    const uiKeyframes = [
      {
        itemId: 'comp-ref-remap',
        properties: [
          {
            property: 'timeRemap' as const,
            keyframes: [{ id: 'kf1', frame: 0, value: 3.0, easing: 'linear' as const }],
          },
        ],
      },
    ]

    setEditorExtensions({
      missingFilesOf: (item) =>
        (item as { id?: string }).id === 'nested-late'
          ? [{ id: 'media/m1/shadow/late.mp4', label: 'late.mp4', clipName: 'Late Nested Shot', startFrame: 0, endFrame: 30 }]
          : [],
    })

    // Without timeRemap keyframes, exporting [0, 30) only scans [0, 30) of comp-remap and skips nested-late at 90..120
    const withoutRemap = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 30,
      exportRange: { fromFrame: 0, toFrame: 30 },
      supportedVideoCodecs: ['avc'],
      composition: {
        fps: 30,
        durationInFrames: 30,
        width: 1280,
        height: 720,
        tracks: [{ id: 't1', name: 'V1', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0, items: [compRef] }],
      },
      compositions: [{ id: 'comp-remap', fps: 30, items: [lateNestedClip] }],
    })
    expect(withoutRemap.canExport).toBe(true)

    // With timeRemap keyframe lane (no static item.timeRemap), preflight scans the full nested comp and blocks
    const withRemap = await assessExportPreflight({
      settings: BASE_EXPORT_SETTINGS,
      fps: 30,
      durationFrames: 30,
      exportRange: { fromFrame: 0, toFrame: 30 },
      supportedVideoCodecs: ['avc'],
      composition: {
        fps: 30,
        durationInFrames: 30,
        width: 1280,
        height: 720,
        tracks: [{ id: 't1', name: 'V1', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0, items: [compRef] }],
        keyframes: uiKeyframes,
      },
      compositions: [{ id: 'comp-remap', fps: 30, items: [lateNestedClip] }],
    })
    expect(withRemap.canExport).toBe(false)

    // Canonical 2.1 serialized project JSON uses `lanes` instead of `properties`: assertShadowPiecesPresent must also block
    const statPaths = vi.fn(async () => ({}))
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { files: { statPaths } },
    }
    const canonicalProjectJson = JSON.stringify({
      metadata: { fps: 30, width: 1280, height: 720 },
      timeline: {
        tracks: [{ id: 't1', visible: true }],
        items: [compRef],
        keyframes: uiKeyframesToCanonical21(uiKeyframes),
        compositions: [
          {
            id: 'comp-remap',
            fps: 30,
            tracks: [{ id: 't-nested', visible: true }],
            items: [
              {
                id: 'nested-late',
                type: 'video',
                trackId: 't-nested',
                from: 90,
                durationInFrames: 30,
                sourceStart: 0,
                sourceEnd: 30,
                sourceFps: 30,
                shadowRemoval: {
                  pieces: [{ jobId: 'j1', path: 'media/m1/shadow/late.mp4', startFrame: 0, frames: 30 }],
                  ranges: [{ jobId: 'j1', startFrame: 0, endFrame: 30 }],
                },
              },
            ],
          },
        ],
      },
    })
    await expect(
      assertShadowPiecesPresent(canonicalProjectJson, { 'media/m1/shadow/late.mp4': '/ws/late.mp4' }, {
        fromFrame: 0,
        toFrame: 30,
      }),
    ).rejects.toThrow(/missing or empty/i)
  })
})
