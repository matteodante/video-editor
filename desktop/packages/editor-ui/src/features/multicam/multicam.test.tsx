import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  MulticamGridMonitor,
  MulticamSyncDialog,
  angleAtNormalizedPoint,
  angleIndexFromKeyEvent,
  buildCreateMulticamCommand,
  buildFlattenMulticamCommand,
  buildSwitchMulticamAngleCommand,
  clampRollCutFrame,
  computeMulticamGridCells,
  createMulticamKeyDownHandler,
  getMulticamGridDimensions,
  layoutForAngleCount,
  resolveActiveAngleAtFrame,
  upsertMulticamCut,
  useMulticamStore,
  type MulticamAngle,
  type MulticamSequence,
} from './index'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

function sampleAngles(count: number): MulticamAngle[] {
  return Array.from({ length: count }, (_, idx) => ({
    angleIndex: idx,
    label: `Cam ${idx + 1}`,
    mediaId: `media-${idx + 1}`,
    syncOffsetFrames: idx * 15,
    sourceStartFrames: 0,
    audioEnabled: true,
    confidence: 0.98,
  }))
}

function sampleSequence(count = 4): MulticamSequence {
  return {
    id: 'mc-seq-1',
    name: 'Studio Multicam',
    angles: sampleAngles(count),
    cuts: [
      { timelineFrame: 60, angleIndex: 1 },
      { timelineFrame: 150, angleIndex: 2 },
    ],
    audioMode: { mode: 'followVideo' },
    syncMethod: 'audio',
    activeAngle: 0,
  }
}

describe('multicam grid layout math and hit-testing', () => {
  it('computes exact 2x2 and 3x3 cell layouts and aspect-aligned bounds', () => {
    expect(layoutForAngleCount(2)).toBe('2x2')
    expect(layoutForAngleCount(4)).toBe('2x2')
    expect(layoutForAngleCount(5)).toBe('3x3')
    expect(layoutForAngleCount(9)).toBe('3x3')

    expect(getMulticamGridDimensions('2x2')).toEqual({ cols: 2, rows: 2, capacity: 4 })
    expect(getMulticamGridDimensions('3x3')).toEqual({ cols: 3, rows: 3, capacity: 9 })

    const cells2 = computeMulticamGridCells('2x2', 2)
    expect(cells2).toHaveLength(4)
    expect(cells2[0]).toMatchObject({
      angleIndex: 0,
      leftPercent: 0,
      topPercent: 0,
      widthPercent: 50,
      heightPercent: 50,
      isActive: false,
    })
    expect(cells2[2]).toMatchObject({
      angleIndex: 2,
      leftPercent: 0,
      topPercent: 50,
      isActive: true,
    })

    const cells3 = computeMulticamGridCells('3x3', 8)
    expect(cells3).toHaveLength(9)
    expect(cells3[8]?.isActive).toBe(true)
    expect(cells3[8]?.row).toBe(2)
    expect(cells3[8]?.col).toBe(2)
  })

  it('maps normalized pointer coordinates to exact angle indices for 2x2 and 3x3', () => {
    expect(angleAtNormalizedPoint('2x2', 0.1, 0.1)).toBe(0)
    expect(angleAtNormalizedPoint('2x2', 0.9, 0.1)).toBe(1)
    expect(angleAtNormalizedPoint('2x2', 0.1, 0.9)).toBe(2)
    expect(angleAtNormalizedPoint('2x2', 0.9, 0.9)).toBe(3)
    expect(angleAtNormalizedPoint('2x2', -0.05, 0.5)).toBeNull()
    expect(angleAtNormalizedPoint('2x2', 1.0, 0.5)).toBeNull()

    for (let r = 0; r < 3; r++) {
      for (let c = 0; c < 3; c++) {
        expect(angleAtNormalizedPoint('3x3', (c + 0.5) / 3, (r + 0.5) / 3)).toBe(r * 3 + c)
      }
    }
  })

  it('resolves active angle and coalesces duplicate-frame cuts in ascending order', () => {
    let cuts = upsertMulticamCut([], 120, 2)
    cuts = upsertMulticamCut(cuts, 45, 1)
    cuts = upsertMulticamCut(cuts, 45, 3)
    expect(cuts).toEqual([
      { timelineFrame: 45, angleIndex: 3 },
      { timelineFrame: 120, angleIndex: 2 },
    ])
    expect(resolveActiveAngleAtFrame(cuts, 0, 0)).toBe(0)
    expect(resolveActiveAngleAtFrame(cuts, 0, 44)).toBe(0)
    expect(resolveActiveAngleAtFrame(cuts, 0, 45)).toBe(3)
    expect(resolveActiveAngleAtFrame(cuts, 0, 119)).toBe(3)
    expect(resolveActiveAngleAtFrame(cuts, 0, 120)).toBe(2)
  })
})

describe('multicam live keyboard 1..9 switching and command builders', () => {
  beforeEach(() => {
    useMulticamStore.getState().reset()
  })

  it('dispatches live switchMulticamAngle commands on number keys 1..9 during playback', () => {
    const dispatched = vi.fn()
    let playheadFrame = 180
    const handler = createMulticamKeyDownHandler({
      itemId: 'mc-clip-1',
      angleCount: 9,
      getCurrentFrame: () => playheadFrame,
      onSwitchAngle: dispatched,
    })

    for (let digit = 1; digit <= 9; digit++) {
      playheadFrame = 100 + digit * 10
      const preventDefault = vi.fn()
      const handled = handler({
        key: String(digit),
        code: `Digit${digit}`,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        target: null,
        preventDefault,
      })
      expect(handled).toBe(true)
      expect(preventDefault).toHaveBeenCalledOnce()
      expect(dispatched).toHaveBeenLastCalledWith(
        buildSwitchMulticamAngleCommand({
          itemId: 'mc-clip-1',
          timelineFrame: playheadFrame,
          angleIndex: digit - 1,
        }),
      )
    }

    // Ignores modified keys and angles beyond angleCount.
    expect(
      angleIndexFromKeyEvent(
        { key: '1', code: 'Digit1', ctrlKey: true, metaKey: false, altKey: false },
        4,
      ),
    ).toBeNull()
    expect(
      angleIndexFromKeyEvent(
        { key: '5', code: 'Digit5', ctrlKey: false, metaKey: false, altKey: false },
        4,
      ),
    ).toBeNull()
    expect(
      angleIndexFromKeyEvent(
        { key: '3', code: 'Numpad3', ctrlKey: false, metaKey: false, altKey: false },
        4,
      ),
    ).toBe(2)
  })

  it('builds canonical create, switch, and flatten session commands', () => {
    const createCmd = buildCreateMulticamCommand({
      sequenceId: 'mc-1',
      itemId: 'clip-1',
      trackId: 'v1',
      name: 'Interview',
      from: 0,
      durationInFrames: 600,
      angles: sampleAngles(4),
      audioMode: { mode: 'lockedAngle', angleIndex: 0 },
      syncMethod: 'audio',
      activeAngle: 0,
    })
    expect(createCmd.op).toBe('createMulticamSequence')
    expect(createCmd.angles).toHaveLength(4)

    const flattenCmd = buildFlattenMulticamCommand({
      itemId: 'clip-1',
      videoTrackId: 'v1',
      audioTrackId: 'a1',
    })
    expect(flattenCmd).toEqual({
      op: 'flattenMulticam',
      itemId: 'clip-1',
      videoTrackId: 'v1',
      audioTrackId: 'a1',
    })
  })

  it('tracks multicam monitor and sync state cleanly in Zustand store', () => {
    const store = useMulticamStore.getState()
    store.openSyncDialog('timecode')
    expect(useMulticamStore.getState().isSyncDialogOpen).toBe(true)
    expect(useMulticamStore.getState().syncMethod).toBe('timecode')

    store.openMonitor('mc-item-1', sampleSequence(6))
    expect(useMulticamStore.getState().layout).toBe('3x3')
    expect(useMulticamStore.getState().isMonitorOpen).toBe(true)

    store.recordCutLocal(90, 4)
    expect(useMulticamStore.getState().sequence?.cuts).toEqual([
      { timelineFrame: 60, angleIndex: 1 },
      { timelineFrame: 90, angleIndex: 4 },
      { timelineFrame: 150, angleIndex: 2 },
    ])
  })
})

describe('MulticamGridMonitor and MulticamSyncDialog rendering', () => {
  it('renders 2x2 monitor with red live-cut tally during playback and amber in standby', () => {
    const seq = sampleSequence(4)
    const playingHtml = renderToStaticMarkup(
      <MulticamGridMonitor
        itemId="mc-clip-1"
        sequence={seq}
        layout="2x2"
        currentFrame={100}
        isPlaying={true}
        onLayoutChange={vi.fn()}
        onSwitchAngle={vi.fn()}
        onFlatten={vi.fn()}
      />,
    )
    expect(playingHtml).toContain('data-testid="multicam-grid-monitor"')
    expect(playingHtml).toContain('data-stream-key="multicam"')
    expect(playingHtml).toContain('data-active-angle="1"')
    expect(playingHtml).toContain('border-red-500')
    expect(playingHtml).toContain('data-testid="multicam-flatten-button"')
    expect(playingHtml).toContain('data-testid="multicam-audio-follow-toggle"')

    const standbyHtml = renderToStaticMarkup(
      <MulticamGridMonitor
        itemId="mc-clip-1"
        sequence={seq}
        layout="3x3"
        currentFrame={100}
        isPlaying={false}
        onLayoutChange={vi.fn()}
        onSwitchAngle={vi.fn()}
        onFlatten={vi.fn()}
      />,
    )
    expect(standbyHtml).toContain('border-amber-400')
    expect(standbyHtml).toContain('data-testid="multicam-cell-8"')
    expect(standbyHtml).toContain('data-testid="multicam-cut-strip"')
    expect(standbyHtml).toContain('data-testid="multicam-cut-handle-1"')
  })

  it('clamps rolling multicam cut frames to neighbor cuts and updates store without adding a cut', () => {
    const cuts = [
      { timelineFrame: 0, angleIndex: 0 },
      { timelineFrame: 40, angleIndex: 1 },
      { timelineFrame: 90, angleIndex: 2 },
    ]
    expect(clampRollCutFrame(cuts, 1, -5, 0, 120)).toBe(1)
    expect(clampRollCutFrame(cuts, 1, 95, 0, 120)).toBe(89)
    expect(clampRollCutFrame(cuts, 1, 55, 0, 120)).toBe(55)
    expect(clampRollCutFrame(cuts, 2, 200, 0, 120)).toBe(119)

    useMulticamStore.getState().openMonitor('mc-1', {
      id: 'seq-1',
      name: 'Roll Test',
      angles: sampleAngles(3),
      cuts,
      audioMode: { mode: 'followVideo' },
      syncMethod: 'audio',
      activeAngle: 0,
    })
    useMulticamStore.getState().rollCutLocal(1, 55)
    const after = useMulticamStore.getState().sequence!.cuts
    expect(after).toHaveLength(3)
    expect(after[1]).toEqual({ timelineFrame: 55, angleIndex: 1 })
    useMulticamStore.getState().reset()
  })

  it('renders MulticamSyncDialog with audio/timecode method toggle and confidence readouts', () => {
    const html = renderToStaticMarkup(
      <MulticamSyncDialog
        open={true}
        sequenceId="mc-seq-1"
        itemId="mc-clip-1"
        trackId="v1"
        from={0}
        durationInFrames={300}
        angles={sampleAngles(4)}
        syncMethod="audio"
        syncResult={{
          method: 'audio',
          referenceIndex: 0,
          offsets: [
            { angleIndex: 0, offsetFrames: 0, offsetSeconds: 0, confidence: 1.0 },
            { angleIndex: 1, offsetFrames: 47, offsetSeconds: 0.784, confidence: 0.96 },
            { angleIndex: 2, offsetFrames: -83, offsetSeconds: -1.385, confidence: 0.91 },
            { angleIndex: 3, offsetFrames: 211, offsetSeconds: 3.52, confidence: 0.89 },
          ],
          elapsedMs: 412,
        }}
        onSyncMethodChange={vi.fn()}
        onRunSync={vi.fn()}
        onCreate={vi.fn()}
        onClose={vi.fn()}
      />,
    )
    expect(html).toContain('data-testid="multicam-sync-dialog"')
    expect(html).toContain('data-testid="multicam-sync-method-audio"')
    expect(html).toContain('data-testid="multicam-sync-method-timecode"')
    expect(html).toContain('+47f')
    expect(html).toContain('-83f')
    expect(html).toContain('+211f')
    expect(html).toContain('data-testid="multicam-angle-confidence-1"')
    expect(html).toContain('data-testid="multicam-create-sequence"')
  })
})

describe('multicam 10-locale completeness', () => {
  const REQUIRED_KEYS = [
    'multicam.syncDialog.title',
    'multicam.syncDialog.subtitle',
    'multicam.syncDialog.defaultName',
    'multicam.syncDialog.sequenceName',
    'multicam.syncDialog.methodLabel',
    'multicam.syncDialog.anglesHeading',
    'multicam.syncDialog.syncedInMs',
    'multicam.syncDialog.confidence',
    'multicam.syncMethod.audio',
    'multicam.syncMethod.audioDescription',
    'multicam.syncMethod.timecode',
    'multicam.syncMethod.timecodeDescription',
    'multicam.audioMode.label',
    'multicam.audioMode.followVideo',
    'multicam.audioMode.lockedMaster',
    'multicam.audioMode.lockedAngle',
    'multicam.layout.label',
    'multicam.layout.grid2x2',
    'multicam.layout.grid3x3',
    'multicam.monitor.title',
    'multicam.monitor.liveCutting',
    'multicam.monitor.standby',
    'multicam.monitor.cutCount',
    'multicam.monitor.switchToAngle',
    'multicam.monitor.emptyAngle',
    'multicam.monitor.programBadge',
    'multicam.monitor.shortcutHint',
    'multicam.monitor.activeAngleStatus',
    'multicam.actions.cancel',
    'multicam.actions.analyzeSync',
    'multicam.actions.syncing',
    'multicam.actions.createMulticam',
    'multicam.actions.flattenToTracks',
  ] as const

  it('covers all 10 supported locales', () => {
    expect(SUPPORTED_LANGUAGE_CODES).toHaveLength(10)
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s provides non-empty translations for all multicam keys', (lang) => {
    const t = localeTranslator(lang)
    const missing: string[] = []
    for (const key of REQUIRED_KEYS) {
      const value = t(key, { defaultValue: '' })
      if (typeof value !== 'string' || value.trim() === '') {
        missing.push(key)
      }
    }
    expect(missing).toEqual([])
  })
})
