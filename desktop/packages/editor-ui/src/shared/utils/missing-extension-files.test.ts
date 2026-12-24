import { afterEach, describe, expect, it, vi } from 'vitest'
import { i18n } from '@/i18n'
import { setEditorExtensions } from '@/extensions'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { assessExportPreflight } from '@/features/export/utils/export-preflight'
import { assertShadowPiecesPresent } from '@/features/export/utils/native-render-pipeline'
import type { CompositionItem, TimelineItem } from '@/types/timeline'
import { collectMissingExtensionFiles, collectProjectMissingExtensionFiles } from './missing-extension-files'

const LOCALES = ['de', 'en', 'es', 'fr', 'it', 'ja', 'ko', 'pt-BR', 'tr', 'zh'] as const

const BASE_EXPORT_SETTINGS = {
  mode: 'video' as const,
  codec: 'h264' as const,
  videoContainer: 'mp4' as const,
  quality: 'high' as const,
  resolution: { width: 1280, height: 720 },
  fps: 30,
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
        tracks: [
          {
            id: 't1',
            name: 'V1',
            height: 60,
            locked: false,
            visible: true,
            muted: false,
            solo: false,
            order: 0,
            items: [compRef],
          },
        ],
      },
      compositions: [{ id: 'comp-1', items: [nestedClip] }],
    })

    expect(result.canExport).toBe(false)
    const check = result.checks.find((c) => c.id === 'missing-extension-files-blocks-export')
    expect(check).toBeDefined()
    expect(check?.severity).toBe('error')
    expect(check?.detailParams).toMatchObject({ count: 1, clips: 'Alpine Shot' })
    expect(check?.fixParams).toMatchObject({ clips: 'Alpine Shot' })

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
        tracks: [
          {
            id: 't1',
            name: 'V1',
            height: 60,
            locked: false,
            visible: true,
            muted: false,
            solo: false,
            order: 0,
            items: [],
          },
        ],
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

    // Verify all 10 export locale partials define the new keys
    const partials = import.meta.glob<{ default: { export: { errors: Record<string, string>; preflight: { checks: Record<string, Record<string, string>> } } } }>(
      '../../i18n/locales/partials/*/export.json',
      { eager: true },
    )
    for (const locale of LOCALES) {
      const mod = partials[`../../i18n/locales/partials/${locale}/export.json`]?.default
      expect(mod?.export.errors.missingShadowPiecePath, `missingShadowPiecePath in ${locale}`).toBeTruthy()
      expect(mod?.export.errors.missingShadowPieceFile, `missingShadowPieceFile in ${locale}`).toBeTruthy()
      const checkKeys = mod?.export.preflight.checks['missing-extension-files-blocks-export']
      expect(checkKeys?.title, `preflight title in ${locale}`).toBeTruthy()
      expect(checkKeys?.detail, `preflight detail in ${locale}`).toBeTruthy()
      expect(checkKeys?.detail_one, `preflight detail_one in ${locale}`).toBeTruthy()
      expect(checkKeys?.detail_other, `preflight detail_other in ${locale}`).toBeTruthy()
      expect(checkKeys?.fix, `preflight fix in ${locale}`).toBeTruthy()
    }
  })
})
