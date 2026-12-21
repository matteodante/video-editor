#!/usr/bin/env node
// Usage: node desktop/scripts/e2e-weird-paths.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  readLiveLogEvents,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import {
  SAMPLE_GRID,
  analyzeGridSamples,
  assertWorkspaceTab,
  cleanupScratchDir,
  clickBackToProjects,
  clickButtonByText,
  compareFrameParity,
  compareSampleGrids,
  dispatchOrThrow,
  readVisibleTimecodeFrame,
  sampleDirectPreview,
  saveAndWaitRevision,
  seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const PROJECT_ID = 'e2e-weird-paths'
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-weird-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function buildWeirdProject() {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Weird Paths and Chaos',
    createdAt: now,
    updatedAt: now,
    duration: 90,
    revision: 1,
    metadata: {
      width: 640,
      height: 360,
      fps: 30,
      backgroundColor: '#10141c',
    },
    timeline: {
      tracks: [
        { id: 'v-main', name: 'V1 Main', height: 54, locked: false, visible: true, muted: false, solo: false, order: 3, items: [] },
        { id: 'v-nested', name: 'V2 Nested', height: 54, locked: false, visible: true, muted: false, solo: false, order: 2, items: [] },
        { id: 'v-overlay', name: 'V3 Overlay', height: 54, locked: false, visible: true, muted: false, solo: false, order: 1, items: [] },
        { id: 'a-main', name: 'A1 Audio', height: 42, locked: false, visible: true, muted: false, solo: false, order: 4, items: [] },
      ],
      items: [
        {
          id: 'v-head',
          type: 'video',
          trackId: 'v-main',
          from: 0,
          durationInFrames: 60,
          label: 'Head Clip',
          mediaId: 'clip0',
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'v-tail',
          type: 'video',
          trackId: 'v-main',
          from: 60,
          durationInFrames: 30,
          label: 'Tail Clip',
          mediaId: 'clip0',
          sourceStart: 30,
          sourceEnd: 60,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'wrap-a',
          type: 'composition',
          trackId: 'v-nested',
          from: 0,
          durationInFrames: 90,
          label: 'Comp A',
          compositionId: 'comp-a',
          compositionWidth: 640,
          compositionHeight: 360,
          transform: { x: 140, y: -60, width: 220, height: 124, rotation: 0, opacity: 0.92 },
        },
        {
          id: 'overlay-banner',
          type: 'shape',
          trackId: 'v-overlay',
          from: 0,
          durationInFrames: 90,
          label: 'Bright Overlay',
          shapeType: 'rectangle',
          fillColor: '#facc15',
          transform: { x: 0, y: 75, width: 460, height: 110, rotation: 0, opacity: 0.95 },
        },
        {
          id: 'audio-bed',
          type: 'audio',
          trackId: 'a-main',
          from: 0,
          durationInFrames: 90,
          label: 'Bed Audio',
          mediaId: 'clip0',
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          volume: -32,
        },
      ],
      transitions: [],
      keyframes: [],
      markers: [],
      compositions: [
        {
          id: 'comp-a',
          name: 'Comp A',
          editorKind: 'composite-2d',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 90,
          backgroundColor: '#1b2845',
          tracks: [
            { id: 'ca-t1', name: 'CA1', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
          ],
          items: [
            {
              id: 'wrap-b',
              type: 'composition',
              trackId: 'ca-t1',
              from: 0,
              durationInFrames: 90,
              label: 'Comp B',
              compositionId: 'comp-b',
              compositionWidth: 640,
              compositionHeight: 360,
              transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
        {
          id: 'comp-b',
          name: 'Comp B',
          editorKind: 'composite-2d',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 90,
          backgroundColor: '#274060',
          tracks: [
            { id: 'cb-t1', name: 'CB1', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
          ],
          items: [
            {
              id: 'wrap-c',
              type: 'composition',
              trackId: 'cb-t1',
              from: 0,
              durationInFrames: 90,
              label: 'Comp C',
              compositionId: 'comp-c',
              compositionWidth: 640,
              compositionHeight: 360,
              transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
        {
          id: 'comp-c',
          name: 'Comp C',
          editorKind: 'composite-2d',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 90,
          backgroundColor: '#335c67',
          tracks: [
            { id: 'cc-t1', name: 'CC1', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
          ],
          items: [
            {
              id: 'cc-shape',
              type: 'shape',
              trackId: 'cc-t1',
              from: 0,
              durationInFrames: 90,
              label: 'Deep Core Shape',
              shapeType: 'star',
              fillColor: '#e09f3e',
              transform: { x: 0, y: 0, width: 260, height: 260, rotation: 15, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
      ],
    },
  }
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-weird-'))
  try {
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(cacheDir, { recursive: true })
    const fixtureCopy = path.join(scratchDir, 'fixture.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    seedSimpleWorkspace(workspaceDir, buildWeirdProject(), [
      { id: 'clip0', filePath: fixtureCopy, fileName: 'fixture.mp4' },
    ])
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        await cdp.evalValue(`window.__m3Select?.([])`)
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(260)
        const baseDirect20 = await waitFor('baseline frame 20 direct preview sample', async () => {
          const pts = await sampleDirectPreview(cdp, SAMPLE_GRID)
          return pts && analyzeGridSamples(pts).nonBlackPoints >= 15 ? pts : null
        })

        // Torture 1: Preview quality switching (1 -> 0.5 -> 0.33 -> 0.25 -> 1) MID-PLAYBACK
        await cdp.evalValue(`window.__m3Seek?.(4)`)
        await sleep(100)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        for (const q of [0.5, 0.33, 0.25, 1]) {
          await sleep(160)
          await cdp.evalValue(`window.__m3SetQuality?.(${q})`)
        }
        await sleep(160)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(200)
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(300)
        const afterQualityDirect20 = await sampleDirectPreview(cdp, SAMPLE_GRID)
        const qualityRecoveryDiff = compareSampleGrids(afterQualityDirect20, baseDirect20).meanAbsDiff

        // Torture 2: Rapid aspect-ratio Swap (640x360 <-> 360x640) WHILE PLAYING
        await cdp.evalValue(`window.__m3Select?.([])`)
        await cdp.evalValue(`window.__m3Seek?.(5)`)
        await sleep(100)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(180)
        await clickButtonByText(cdp, '^Swap$', 'Mid-play Swap 1 -> 360x640')
        await waitFor('Mid-play swap to 360x640', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            return p?.metadata?.width === 360 && p?.metadata?.height === 640;
          })()`),
        )
        await sleep(220)
        await clickButtonByText(cdp, '^Swap$', 'Mid-play Swap 2 -> 640x360')
        await waitFor('Mid-play swap back to 640x360', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            return p?.metadata?.width === 640 && p?.metadata?.height === 360;
          })()`),
        )
        await sleep(180)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(200)
        const afterMidPlaySwapVp = await waitFor('restored landscape frame', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp?.width > vp?.height && vp.nonBlackPct >= 80 ? vp : null
        }, 5000)

        // Torture 3: Rapid Workspace Switching (Alt+1..4) WHILE PLAYING
        await cdp.evalValue(`window.__m3Seek?.(6)`)
        await sleep(100)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(120)
        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'mid-play Alt+2 Color')
        await sleep(120)
        await cdp.keyChord({ key: '3', code: 'Digit3', keyCode: 51, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'motion', 'mid-play Alt+3 Motion')
        await sleep(120)
        await cdp.keyChord({ key: '4', code: 'Digit4', keyCode: 52, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'audio', 'mid-play Alt+4 Audio')
        await sleep(120)
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'mid-play Alt+1 Edit')
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(200)

        // Torture 4: 3-level deeply nested composition resize (CompC -> CompB wrapper sync) + Delete/Undo
        await dispatchOrThrow(cdp, {
          op: 'updateComposition',
          id: 'comp-c',
          width: 360,
          height: 640,
        })
        const nestedSync360 = await waitFor('CompB wrapper wrap-c synced to 360x640', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const cb = (p?.timeline?.compositions ?? []).find((c) => c.id === 'comp-b');
            const wc = (cb?.items ?? []).find((i) => i.id === 'wrap-c');
            return wc && wc.compositionWidth === 360 && wc.compositionHeight === 640 && wc.transform?.width === 360
              ? { cw: wc.compositionWidth, ch: wc.compositionHeight, tw: wc.transform?.width, th: wc.transform?.height }
              : null;
          })()`),
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        const nestedUndo640 = await waitFor('Undo restored wrap-c to 640x360', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const cb = (p?.timeline?.compositions ?? []).find((c) => c.id === 'comp-b');
            const wc = (cb?.items ?? []).find((i) => i.id === 'wrap-c');
            return wc && wc.compositionWidth === 640 && wc.compositionHeight === 360 && wc.transform?.width === 640
              ? { cw: wc.compositionWidth, ch: wc.compositionHeight }
              : null;
          })()`),
        )

        // Torture 5: Live destructive mutations WHILE PLAYING near end of timeline
        await cdp.evalValue(`window.__m3Seek?.(72)`)
        await sleep(120)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(120)
        await dispatchOrThrow(cdp, {
          op: 'rateStretch',
          targets: [{ item_id: 'v-tail', new_from: 60, new_duration: 8, new_speed: 3.75, linked_companion_ids: [] }],
          ripple_mode: 'none',
        })
        await sleep(150)
        await dispatchOrThrow(cdp, {
          op: 'splitItems',
          cuts: [{ itemId: 'v-head', frame: 30, newItemId: 'v-head-right' }],
        })
        await sleep(150)
        await dispatchOrThrow(cdp, {
          op: 'rippleDeleteItems',
          item_ids: ['v-head-right'],
        })
        await sleep(180)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(150)
        // Undo all 3 destructive mutations
        for (let u = 0; u < 3; u++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
          await sleep(120)
        }
        const restoredAfterDestructive = await waitFor('Destructive mutations undone cleanly', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const head = (p?.timeline?.items ?? []).find((i) => i.id === 'v-head');
            const tail = (p?.timeline?.items ?? []).find((i) => i.id === 'v-tail');
            return head?.durationInFrames === 60 && tail?.durationInFrames === 30
              ? { headDur: head.durationInFrames, tailDur: tail.durationInFrames }
              : null;
          })()`),
        )

        // Torture 6: J / K / L Shuttle Storm (forward -> 2x -> reverse -> 2x reverse -> stop)
        await cdp.evalValue(`window.__m3Seek?.(30)`)
        await sleep(150)
        await cdp.keyChord({ key: 'l', code: 'KeyL', keyCode: 76 })
        await sleep(250)
        await cdp.keyChord({ key: 'l', code: 'KeyL', keyCode: 76 })
        await sleep(250)
        const afterForwardL = await readVisibleTimecodeFrame(cdp, 30)
        await cdp.keyChord({ key: 'j', code: 'KeyJ', keyCode: 74 })
        await sleep(280)
        await cdp.keyChord({ key: 'j', code: 'KeyJ', keyCode: 74 })
        await sleep(280)
        await cdp.keyChord({ key: 'k', code: 'KeyK', keyCode: 75 })
        await sleep(180)
        const afterReverseJ = await readVisibleTimecodeFrame(cdp, 30)
        const shuttleVp = await measurePreviewViewport(cdp)

        // Torture 7: Live Track Visibility Toggle -> pixels MUST visibly change -> Undo restores exact pixels
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(260)
        const beforeHideOverlay = await sampleDirectPreview(cdp, SAMPLE_GRID)
        await dispatchOrThrow(cdp, { op: 'updateTrack', id: 'v-overlay', visible: false })
        await sleep(260)
        const afterHideOverlay = await sampleDirectPreview(cdp, SAMPLE_GRID)
        const hideOverlayDiff = compareSampleGrids(afterHideOverlay, beforeHideOverlay).meanAbsDiff
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(260)
        const afterUndoHide = await sampleDirectPreview(cdp, SAMPLE_GRID)
        const undoHideDiff = compareSampleGrids(afterUndoHide, beforeHideOverlay).meanAbsDiff

        // Torture 8: Reversed video + Crop + Opacity Keyframe + Save -> Reload -> Direct Parity
        await dispatchOrThrow(cdp, {
          op: 'setCrop',
          item_id: 'v-head',
          crop: { left: 0.08, right: 0.08, top: 0.06, bottom: 0.06, softness: 0.0 },
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'overlay-banner',
          property: 'opacity',
          frame: 0,
          value: 0.15,
          easing: 'linear',
        })
        const lastCmd = await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'overlay-banner',
          property: 'opacity',
          frame: 40,
          value: 0.95,
          easing: 'linear',
        })
        const revToSave = lastCmd.revision ?? 1
        await saveAndWaitRevision(cdp, projectSavePath, revToSave, CMD_MOD)
        await verifyProjectCoherence(cdp, projectSavePath, { metaWidth: 640, metaHeight: 360 })
        const mediaArgs = [`clip0=${fixtureCopy}`]
        const preReloadParity = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'weird-20-pre',
        })
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, revToSave)
        await verifyProjectCoherence(cdp, projectSavePath, { metaWidth: 640, metaHeight: 360 })
        const postReloadParity = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'weird-20-post',
        })

        return {
          qualityRecoveryDiff,
          afterMidPlaySwapVp,
          nestedSync360,
          nestedUndo640,
          restoredAfterDestructive,
          shuttle: { afterForwardL, afterReverseJ, nonBlackPct: shuttleVp.nonBlackPct },
          hideOverlayDiff,
          undoHideDiff,
          preReloadParity: {
            meanAbsDiff: preReloadParity.meanAbsDiff,
            directMeanAbsDiff: preReloadParity.directMeanAbsDiff,
            fullFrame: preReloadParity.fullFrame.directVsOffline,
            nonBlackPoints: preReloadParity.nonBlackPoints,
          },
          postReloadParity: {
            meanAbsDiff: postReloadParity.meanAbsDiff,
            directMeanAbsDiff: postReloadParity.directMeanAbsDiff,
            fullFrame: postReloadParity.fullFrame.directVsOffline,
            nonBlackPoints: postReloadParity.nonBlackPoints,
          },
        }
      },
    })

    const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')
    const events = readLiveLogEvents(liveLogPath)
    const commandErrors = events.filter((e) => e.ev === 'command.error')
    const producerFails = events.filter((e) => e.ev === 'producer_fail')

    const r = session.result
    const tortureOk =
      r.qualityRecoveryDiff <= 0.025 &&
      r.afterMidPlaySwapVp.width > r.afterMidPlaySwapVp.height &&
      r.afterMidPlaySwapVp.nonBlackPct >= 80 &&
      r.shuttle.nonBlackPct >= 80 &&
      r.shuttle.afterForwardL !== null &&
      r.shuttle.afterForwardL > 30 &&
      r.shuttle.afterReverseJ !== null &&
      r.shuttle.afterReverseJ < r.shuttle.afterForwardL &&
      r.hideOverlayDiff >= 0.05 &&
      r.undoHideDiff <= 0.01
    const parityOk =
      r.preReloadParity.fullFrame.meanAbsDiff <= 0.008 &&
      r.preReloadParity.fullFrame.p99Diff <= 0.06 &&
      r.preReloadParity.fullFrame.maxTileMeanDiff <= 0.05 &&
      r.postReloadParity.fullFrame.meanAbsDiff <= 0.008 &&
      r.postReloadParity.fullFrame.p99Diff <= 0.06 &&
      r.postReloadParity.fullFrame.maxTileMeanDiff <= 0.05 &&
      r.preReloadParity.nonBlackPoints >= 15 &&
      r.postReloadParity.nonBlackPoints >= 15
    const cleanHost =
      session.exitCode === 0 &&
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.exceptions.length === 0 &&
      commandErrors.length === 0 &&
      producerFails.length === 0

    const summary = {
      passed: Boolean(tortureOk && parityOk && cleanHost),
      cleanHost,
      tortureOk,
      parityOk,
      commandErrorCount: commandErrors.length,
      producerFailCount: producerFails.length,
      leaked: session.leaked,
      closedReports: session.closedReports,
      exitCode: session.exitCode,
      ...r,
    }
    fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2))
    console.log(JSON.stringify(summary, null, 2))
    if (!summary.passed) {
      if (fs.existsSync(liveLogPath)) {
        fs.copyFileSync(liveLogPath, path.join(outDir, 'live.jsonl'))
      }
      if (commandErrors.length > 0) console.error('commandErrors:', commandErrors)
      if (producerFails.length > 0) console.error('producerFails:', producerFails)
      process.exitCode = 1
    }
  } finally {
    cleanupScratchDir(scratchDir)
  }
}

await main()
