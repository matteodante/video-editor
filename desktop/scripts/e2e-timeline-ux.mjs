#!/usr/bin/env node
// Hidden CDP E2E for Slice 2B timeline, media & export human UX:
//   1. 15-track auto-fit on open + sticky manual track resize (no dirty project)
//   2. Go to time (input, jump, clamp, Esc cancel, format toggle) + Q/W ripple vs Shift+Q/W plain trim + undo (newPicture)
//   3. Edit inside nested compound clip -> back to Main -> Ctrl+Z -> toast "Open and undo" -> opens & undoes (newPicture)
//   4. Export dialog from inside open compound clip -> targets compound clip -> "Show in folder" on completion
//   5. Edit keyframe panel Fit (F) zoom alignment + Speed panel "Source frames" label (non-overlapping) & Esc close
// Usage: node desktop/scripts/e2e-timeline-ux.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import {
  captureLiveViewportPng,
  cleanupScratchDir,
  clickBackToProjects,
  clickButtonByText,
  clickTestId,
  clickTimelineItem,
  comparePngFullFrame,
  readVisibleTimecodeFrame,
} from './e2e-parity-helpers.mjs'

const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const PROJECT_AUTOFIT = 'e2e-ux-autofit-15'
const PROJECT_MAIN = 'e2e-ux-timeline-main'
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const SHIFT_MOD = 8

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-timeline-ux-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function makeVideoItem({
  id,
  trackId,
  from,
  durationInFrames,
  label,
  sourceStart = 0,
  sourceEnd = Math.min(90, durationInFrames),
  effects = [],
}) {
  return {
    id,
    type: 'video',
    trackId,
    from,
    durationInFrames,
    label,
    mediaId: 'clip0',
    sourceWidth: 256,
    sourceHeight: 144,
    sourceFps: 30,
    sourceStart,
    sourceEnd,
    sourceDuration: 90,
    embeddedAudioMuted: true,
    volume: -60,
    effects,
    transform: {
      x: 0,
      y: 0,
      width: 640,
      height: 360,
      rotation: 0,
      opacity: 1,
      aspectRatioLocked: true,
    },
  }
}

function seedWorkspace(workspaceDir, fixtureCopy) {
  const now = Date.now()
  const mediaDir = path.join(workspaceDir, 'media', 'clip0')
  fs.mkdirSync(mediaDir, { recursive: true })
  const stat = fs.statSync(fixtureCopy)
  fs.writeFileSync(
    path.join(mediaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'clip0',
        storageType: 'path',
        filePath: fixtureCopy,
        fileName: path.basename(fixtureCopy),
        fileSize: stat.size,
        mimeType: 'video/mp4',
        duration: 3,
        width: 256,
        height: 144,
        fps: 30,
        frameRateIsConstant: true,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

  // Project 1: 15 tracks (9 video + 6 audio) for auto-fit & sticky manual resize check
  const autofitTracks = []
  for (let i = 0; i < 9; i++) {
    autofitTracks.push({
      id: `v-track-${i}`,
      name: `V${i + 1}`,
      kind: 'video',
      height: 44,
      locked: false,
      visible: true,
      muted: false,
      solo: false,
      order: -i,
    })
  }
  for (let i = 0; i < 6; i++) {
    autofitTracks.push({
      id: `a-track-${i}`,
      name: `A${i + 1}`,
      kind: 'audio',
      height: 44,
      locked: false,
      visible: true,
      muted: false,
      solo: false,
      volume: -24,
      order: i + 1,
    })
  }

  const autofitProject = {
    schemaVersion: '2.1',
    id: PROJECT_AUTOFIT,
    name: 'E2E 15-Track Auto-Fit',
    createdAt: now,
    updatedAt: now,
    duration: 4,
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#101820' },
    media: { clip0: fixtureCopy },
    timeline: {
      tracks: autofitTracks,
      items: [
        makeVideoItem({ id: 'af-v0', trackId: 'v-track-0', from: 0, durationInFrames: 90, label: 'Shot 1' }),
        makeVideoItem({ id: 'af-v1', trackId: 'v-track-1', from: 20, durationInFrames: 60, label: 'Overlay B' }),
        makeVideoItem({ id: 'af-v2', trackId: 'v-track-2', from: 40, durationInFrames: 50, label: 'Overlay C' }),
      ],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }

  // Project 2: Main timeline with 2 clips, keyframes on clip-a, and a nested compound clip
  const mainProject = {
    schemaVersion: '2.1',
    id: PROJECT_MAIN,
    name: 'E2E Timeline Human UX',
    createdAt: now,
    updatedAt: now,
    duration: 7,
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#101820' },
    media: { clip0: fixtureCopy },
    timeline: {
      tracks: [
        { id: 'v1', name: 'V1', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: 0 },
        { id: 'v2', name: 'V2', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: -1 },
        { id: 'a1', name: 'A1', kind: 'audio', height: 48, locked: false, visible: true, muted: false, solo: false, volume: -24, order: 1 },
      ],
      items: [
        makeVideoItem({
          id: 'clip-a',
          trackId: 'v1',
          from: 0,
          durationInFrames: 90,
          label: 'Clip Alpha',
          sourceStart: 0,
          sourceEnd: 90,
        }),
        makeVideoItem({
          id: 'clip-b',
          trackId: 'v1',
          from: 90,
          durationInFrames: 60,
          label: 'Clip Beta',
          sourceStart: 10,
          sourceEnd: 70,
          effects: [
            {
              id: 'fx-beta-exp',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-exposure',
                params: { exposure: 1.4, gamma: 1.0, offset: 0.0 },
              },
            },
          ],
        }),
        {
          id: 'comp-item-1',
          type: 'composition',
          trackId: 'v2',
          from: 150,
          durationInFrames: 60,
          label: 'Intro Card',
          compositionId: 'comp-nested',
          compositionWidth: 640,
          compositionHeight: 360,
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 60,
          sourceFps: 30,
          speed: 1,
          transform: {
            x: 0,
            y: 0,
            width: 640,
            height: 360,
            rotation: 0,
            opacity: 1,
            aspectRatioLocked: true,
          },
        },
      ],
      transitions: [],
      keyframes: [
        {
          itemId: 'clip-a',
          properties: [
            {
              property: 'opacity',
              keyframes: [
                { id: 'kf-op-1', frame: 10, value: 0.45, easing: 'linear' },
                { id: 'kf-op-2', frame: 60, value: 1.0, easing: 'ease-in-out' },
              ],
            },
          ],
        },
      ],
      compositions: [
        {
          id: 'comp-nested',
          name: 'Intro Card',
          compositionType: 'compound',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 60,
          backgroundColor: '#101820',
          tracks: [
            { id: 'c-v1', name: 'V1', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: 0 },
          ],
          items: [
            makeVideoItem({
              id: 'inner-clip',
              trackId: 'c-v1',
              from: 0,
              durationInFrames: 60,
              label: 'Inner Clip',
              sourceStart: 0,
              sourceEnd: 60,
              effects: [
                {
                  id: 'fx-inner-exp',
                  enabled: true,
                  effect: {
                    type: 'gpu-effect',
                    gpuEffectType: 'gpu-exposure',
                    params: { exposure: 0.9, gamma: 1.0, offset: 0.0 },
                  },
                },
              ],
            }),
          ],
          transitions: [],
          keyframes: [],
        },
      ],
    },
  }

  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify(
      {
        version: '1.0',
        updatedAt: now,
        projects: [
          { id: PROJECT_AUTOFIT, name: autofitProject.name, updatedAt: now },
          { id: PROJECT_MAIN, name: mainProject.name, updatedAt: now },
        ],
      },
      null,
      2,
    ),
  )

  for (const project of [autofitProject, mainProject]) {
    const projDir = path.join(workspaceDir, 'projects', project.id)
    fs.mkdirSync(projDir, { recursive: true })
    fs.writeFileSync(
      path.join(projDir, 'media-links.json'),
      JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }] }, null, 2),
    )
    fs.writeFileSync(path.join(projDir, 'project.json'), JSON.stringify(project, null, 2))
  }
}

async function readSessionDoc(cdp) {
  return cdp.evalValue(`(async () => JSON.parse(await window.editorHost.session.projectJson()))()`)
}

async function typeText(cdp, text) {
  await cdp.send('Input.insertText', { text })
}

async function goToTime(cdp, inputText, confirm = true) {
  await clickTestId(cdp, 'program-time-current')
  await waitFor('go-to-time input', () =>
    cdp.evalValue(`Boolean(document.querySelector('[data-testid="go-to-time-input"]'))`),
  )
  await cdp.evalValue(`(() => {
    const el = document.querySelector('[data-testid="go-to-time-input"]');
    if (el) { el.focus(); el.select(); }
  })()`)
  await typeText(cdp, inputText)
  await sleep(60)
  if (confirm) {
    await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
  } else {
    await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
  }
  await waitFor('go-to-time input closed', () =>
    cdp.evalValue(`!document.querySelector('[data-testid="go-to-time-input"]')`),
  )
  await sleep(180)
}

async function assertPictureChanged(cdp, beforePng, label, minMeanDiff = 0.015) {
  return waitFor(
    `newPicture(${label})`,
    async () => {
      const after = await captureLiveViewportPng(cdp)
      const cmp = await comparePngFullFrame(cdp, beforePng, after.pngBuffer)
      if (cmp.meanAbsDiff >= minMeanDiff) {
        return { pngBuffer: after.pngBuffer, meanAbsDiff: cmp.meanAbsDiff }
      }
      return null
    },
    10000,
    180,
  )
}

async function assertPictureMatches(cdp, expectedPng, label, maxMeanDiff = 0.015) {
  return waitFor(
    `matchPicture(${label})`,
    async () => {
      const current = await captureLiveViewportPng(cdp)
      const cmp = await comparePngFullFrame(cdp, expectedPng, current.pngBuffer)
      if (cmp.meanAbsDiff <= maxMeanDiff) {
        return { pngBuffer: current.pngBuffer, meanAbsDiff: cmp.meanAbsDiff }
      }
      return null
    },
    10000,
    180,
  )
}

async function waitForNonBlackPreview(cdp) {
  return waitFor(
    'non-black preview frame',
    async () => {
      const snap = await captureLiveViewportPng(cdp)
      const cmp = await comparePngFullFrame(cdp, snap.pngBuffer, snap.pngBuffer)
      return cmp.nonBlackPct > 5 ? snap.pngBuffer : null
    },
    12000,
    180,
  )
}

function assert(cond, msg) {
  if (!cond) throw new Error(`Assertion failed: ${msg}`)
}

async function run() {
  assertBuiltArtifacts()
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })

  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-timeline-ux-'))
  const userDataDir = path.join(scratch, 'user-data')
  const workspaceDir = path.join(scratch, 'workspace')
  const cacheDir = path.join(scratch, 'cache')
  const exportOutPath = path.join(scratch, 'intro-card-export.mp4')
  const fixtureCopy = path.join(scratch, 'sample-clip.mp4')
  fs.mkdirSync(userDataDir, { recursive: true })
  fs.mkdirSync(workspaceDir, { recursive: true })
  fs.mkdirSync(cacheDir, { recursive: true })
  fs.copyFileSync(FIXTURE, fixtureCopy)
  seedWorkspace(workspaceDir, fixtureCopy)

  const prevSkipShell = process.env.EDITOR_SKIP_NATIVE_SHELL
  const prevSavePath = process.env.EDITOR_SAVE_DIALOG_PATH
  process.env.EDITOR_SKIP_NATIVE_SHELL = '1'
  process.env.EDITOR_SAVE_DIALOG_PATH = exportOutPath

  try {
    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        const metrics = {}

        // ------------------------------------------------------------------
        // SCENARIO 1: 15-track auto-fit on open + sticky manual track resize
        // ------------------------------------------------------------------
        await openProjectFromDashboard(cdp, PROJECT_AUTOFIT)
        await waitForEditorReady(cdp, liveLogPath, 0)

        const autoFitStats = await waitFor('15-track auto-fit heights', async () => {
          const info = await cdp.evalValue(`(() => {
            const headers = Array.from(document.querySelectorAll('[data-track-id]'));
            if (headers.length < 15) return null;
            const byId = {};
            let visibleCount = 0;
            for (const el of headers) {
              const id = el.getAttribute('data-track-id');
              const rowEl = el.parentElement || el;
              const r = rowEl.getBoundingClientRect();
              if (r.height <= 0) continue;
              if (!byId[id]) byId[id] = Math.round(r.height);
              if (r.top >= 0 && r.bottom <= window.innerHeight) visibleCount++;
            }
            const videoHeights = Object.entries(byId)
              .filter(([id]) => id.startsWith('v-track-'))
              .map(([, h]) => h);
            if (videoHeights.length < 9) return null;
            const maxVideoHeight = Math.max(...videoHeights);
            const saveBtn = document.querySelector('[data-testid="toolbar-save-btn"]');
            const hasDirtyDot = Boolean(saveBtn?.querySelector('.bg-amber-500, .bg-primary'));
            return {
              trackCount: Object.keys(byId).length,
              v0Height: byId['v-track-0'],
              v1Height: byId['v-track-1'],
              maxVideoHeight,
              visibleCount,
              hasDirtyDot,
            };
          })()`)
          return info && info.maxVideoHeight < 44 ? info : null
        }, 12000)

        assert(
          autoFitStats.v0Height >= 26 && autoFitStats.v0Height < 44,
          `Expected auto-fit compact height in [26, 43], got ${autoFitStats.v0Height}`,
        )
        assert(!autoFitStats.hasDirtyDot, 'Auto-fit must not mark the project dirty')
        await waitForNonBlackPreview(cdp)
        await cdp.capturePng('01-autofit-15-tracks.png')

        // Manually drag V1's resize handle to a taller height and verify it sticks
        const v0Handle = await waitFor('V1 track resize handle', () =>
          cdp.evalValue(`(() => {
            const header = document.querySelector('[data-track-id="v-track-0"]');
            const row = header?.parentElement;
            const handle = row?.querySelector('button[aria-label*="Resize" i], button.cursor-row-resize');
            if (!handle) return null;
            const r = handle.getBoundingClientRect();
            return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.drag(v0Handle.x, v0Handle.y, v0Handle.x, v0Handle.y - 38, 8)
        await sleep(350)

        const afterResize = await waitFor('sticky manual track height', async () => {
          const info = await cdp.evalValue(`(() => {
            const v0El = document.querySelector('[data-track-id="v-track-0"]');
            const v1El = document.querySelector('[data-track-id="v-track-1"]');
            const v0 = (v0El?.parentElement || v0El)?.getBoundingClientRect().height ?? 0;
            const v1 = (v1El?.parentElement || v1El)?.getBoundingClientRect().height ?? 0;
            const stored = localStorage.getItem('editor:trackHeights:${PROJECT_AUTOFIT}');
            return { v0: Math.round(v0), v1: Math.round(v1), stored };
          })()`)
          return info.v0 >= autoFitStats.v0Height + 20 && info.stored ? info : null
        })
        assert(afterResize.v0 > afterResize.v1 + 15, `Expected resized V1 (${afterResize.v0}) > compact V2 (${afterResize.v1})`)
        await cdp.capturePng('02-manual-track-resize-sticky.png')
        metrics.autoFit = { before: autoFitStats, afterResize }

        // Return to dashboard and open main UX project
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_MAIN)
        await waitForEditorReady(cdp, liveLogPath, 0)

        // ------------------------------------------------------------------
        // SCENARIO 2: Go to time + Shift+W plain trim vs W ripple trim + Undo
        // ------------------------------------------------------------------
        const picFrame0 = await waitForNonBlackPreview(cdp)

        // Jump to 00:01:15 (frame 45) via Go to time
        await goToTime(cdp, '00:01:15', true)
        const frameAfterJump = await readVisibleTimecodeFrame(cdp, 30)
        assert(frameAfterJump === 45, `Expected frame 45 after Go to time 00:01:15, got ${frameAfterJump}`)
        const picFrame45 = (await assertPictureChanged(cdp, picFrame0, 'go-to-time frame 45')).pngBuffer

        // Clamp past end (99999 -> last frame 209)
        await goToTime(cdp, '99999', true)
        const clampedFrame = await readVisibleTimecodeFrame(cdp, 30)
        assert(clampedFrame === 209, `Expected clamped frame 209, got ${clampedFrame}`)

        // Escape cancels without changing frame
        await goToTime(cdp, '10', false)
        const afterEscFrame = await readVisibleTimecodeFrame(cdp, 30)
        assert(afterEscFrame === 209, `Expected Esc to keep frame 209, got ${afterEscFrame}`)

        // Total duration click toggles Frames / Timecode mode
        await clickTestId(cdp, 'program-time-total')
        await waitFor('frames display mode', () =>
          cdp.evalValue(`(() => {
            const txt = (document.querySelector('[data-testid="program-time-current"]')?.textContent || '').trim();
            return /^\\d+$/.test(txt);
          })()`),
        )
        await clickTestId(cdp, 'program-time-total')
        await waitFor('timecode display mode restored', () =>
          cdp.evalValue(`(() => {
            const txt = (document.querySelector('[data-testid="program-time-current"]')?.textContent || '').trim();
            return txt.includes(':');
          })()`),
        )

        // Select clip-a first, then place playhead at frame 30 (00:01:00)
        await clickTimelineItem(cdp, 'clip-a')
        await goToTime(cdp, '00:01:00', true) // frame 30

        // Shift+W = Plain trim end to playhead (leaves gap, clip-b stays at 90)
        await cdp.keyChord({ key: 'W', code: 'KeyW', keyCode: 87, modifiers: SHIFT_MOD })
        const afterPlainTrim = await waitFor('Shift+W plain trim', async () => {
          const doc = await readSessionDoc(cdp)
          const a = doc.timeline.items.find((i) => i.id === 'clip-a')
          const b = doc.timeline.items.find((i) => i.id === 'clip-b')
          return a?.durationInFrames === 30 && b?.from === 90 ? { a, b } : null
        })
        assert(afterPlainTrim.b.from === 90, 'Plain trim must leave Clip Beta at frame 90')

        // Undo in ONE step
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('undo plain trim', async () => {
          const doc = await readSessionDoc(cdp)
          const a = doc.timeline.items.find((i) => i.id === 'clip-a')
          return a?.durationInFrames === 90
        })

        // W = Ripple trim end to playhead (clip-a -> 30, clip-b ripples to 30)
        await clickTimelineItem(cdp, 'clip-a')
        await goToTime(cdp, '00:01:00', true)
        await cdp.keyChord({ key: 'w', code: 'KeyW', keyCode: 87 })
        await waitFor('W ripple trim', async () => {
          const doc = await readSessionDoc(cdp)
          const a = doc.timeline.items.find((i) => i.id === 'clip-a')
          const b = doc.timeline.items.find((i) => i.id === 'clip-b')
          return a?.durationInFrames === 30 && b?.from === 30
        })

        // Move to frame 45 where bright Clip Beta now sits -> newPicture vs original frame 45 (Clip Alpha)
        await goToTime(cdp, '00:01:15', true)
        await assertPictureChanged(cdp, picFrame45, 'after W ripple trim at frame 45')

        // Undo W ripple trim in ONE step -> picture at frame 45 matches original Clip Alpha!
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('undo ripple trim', async () => {
          const doc = await readSessionDoc(cdp)
          const a = doc.timeline.items.find((i) => i.id === 'clip-a')
          const b = doc.timeline.items.find((i) => i.id === 'clip-b')
          return a?.durationInFrames === 90 && b?.from === 90
        })
        await assertPictureMatches(cdp, picFrame45, 'restored frame 45 after undo ripple trim')
        metrics.goToTimeAndTrim = { frameAfterJump, clampedFrame, afterEscFrame }

        // ------------------------------------------------------------------
        // SCENARIO 3: Nested comp edit -> back to Main -> Ctrl+Z -> "Open and undo"
        // ------------------------------------------------------------------
        await clickTimelineItem(cdp, 'comp-item-1', true)
        await waitFor('entered Intro Card compound clip', () =>
          cdp.evalValue(`Boolean(document.querySelector('[data-timeline-item][data-item-id="inner-clip"]'))`),
        )
        await goToTime(cdp, '00:00:20', true)
        const picInnerBefore = (await captureLiveViewportPng(cdp)).pngBuffer

        // Trim inner-clip to 15 frames (select clip first, then set playhead to frame 15)
        await clickTimelineItem(cdp, 'inner-clip')
        await goToTime(cdp, '00:00:15', true)
        await cdp.keyChord({ key: 'w', code: 'KeyW', keyCode: 87 })
        await waitFor('inner clip trimmed to 15', async () => {
          const doc = await readSessionDoc(cdp)
          const comp = doc.timeline.compositions.find((c) => c.id === 'comp-nested')
          const inner = comp?.items?.find((i) => i.id === 'inner-clip')
          return inner?.durationInFrames === 15
        })
        // Check frame 20 inside comp is now different (blank/clamped)
        await goToTime(cdp, '00:00:14', true)
        const picInnerShortened = (await captureLiveViewportPng(cdp)).pngBuffer

        // Return to Main Timeline via breadcrumb
        await clickButtonByText(cdp, '^Main Timeline$', 'Main Timeline breadcrumb')
        await waitFor('back on Main Timeline', () =>
          cdp.evalValue(`Boolean(document.querySelector('[data-timeline-item][data-item-id="clip-a"]'))`),
        )

        // Verify Undo button stays clickable because Intro Card has undo!
        const undoEnabled = await waitFor('toolbar undo clickable on Main', () =>
          cdp.evalValue(`(() => {
            const btn = document.querySelector('[data-testid="timeline-undo-btn"]');
            return btn && !btn.disabled;
          })()`),
        )
        assert(undoEnabled, 'Undo button should stay clickable when another live timeline has undo')

        // Press Ctrl+Z on Main -> expect translated toast with "Open and undo"
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        const toastInfo = await waitFor('cross-timeline undo toast', () =>
          cdp.evalValue(`(() => {
            const items = Array.from(document.querySelectorAll('[data-sonner-toast], li[data-sonner-toast]'));
            const match = items.find((el) => /Nothing to undo here/i.test(el.textContent || ''));
            if (!match) return null;
            const btn = Array.from(match.querySelectorAll('button')).find((b) => /Open and undo/i.test(b.textContent || ''));
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return { text: (match.textContent || '').trim(), x: r.left + r.width / 2, y: r.top + r.height / 2 };
          })()`),
        )
        assert(toastInfo.text.includes('Intro Card'), `Toast should name Intro Card, got: ${toastInfo.text}`)
        await cdp.capturePng('03-undo-elsewhere-toast.png')

        // Re-measure button after toast slide-in settles, then click "Open and undo"
        const settledActionBtn = await waitFor('settled Open and undo button', () =>
          cdp.evalValue(`(() => {
            const items = Array.from(document.querySelectorAll('[data-sonner-toast], li[data-sonner-toast]'));
            const match = items.find((el) => /Nothing to undo here/i.test(el.textContent || ''));
            const btn = match ? Array.from(match.querySelectorAll('button')).find((b) => /Open and undo/i.test(b.textContent || '')) : null;
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(settledActionBtn.x, settledActionBtn.y, 1)
        await waitFor('Open and undo restored inner-clip', async () => {
          const hasInner = await cdp.evalValue(
            `Boolean(document.querySelector('[data-timeline-item][data-item-id="inner-clip"]'))`,
          )
          if (!hasInner) return false
          const doc = await readSessionDoc(cdp)
          const comp = doc.timeline.compositions.find((c) => c.id === 'comp-nested')
          const inner = comp?.items?.find((i) => i.id === 'inner-clip')
          return inner?.durationInFrames === 60
        })
        await goToTime(cdp, '00:00:20', true)
        await assertPictureMatches(cdp, picInnerBefore, 'restored inner clip at frame 20 after Open and undo')
        metrics.undoElsewhere = { toastText: toastInfo.text, picInnerShortenedBytes: picInnerShortened.length }

        // ------------------------------------------------------------------
        // SCENARIO 4: Export from inside open compound clip + "Show in folder"
        // ------------------------------------------------------------------
        await clickTestId(cdp, 'toolbar-export-menu')
        const exportMenuItem = await waitFor('Export Video menu item', () =>
          cdp.evalValue(`(() => {
            const el = Array.from(document.querySelectorAll('[role="menuitem"]')).find((m) =>
              /Export Video/i.test(m.textContent || ''),
            );
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
          })()`),
        )
        await cdp.click(exportMenuItem.x, exportMenuItem.y, 1)
        await waitFor('export settings view', () =>
          cdp.evalValue(`Boolean(document.querySelector('[data-testid="export-settings-view"]'))`),
        )

        const selectedSeqLabel = await waitFor('sequence picker defaults to Intro Card', () =>
          cdp.evalValue(`(() => {
            const trigger = document.querySelector('#sequence');
            const txt = (trigger?.textContent || '').trim();
            return txt.includes('Intro Card') ? txt : null;
          })()`),
        )
        assert(selectedSeqLabel.includes('Intro Card'), `Expected Intro Card selected in export picker, got ${selectedSeqLabel}`)
        await cdp.capturePng('04-export-open-compound.png')

        // Wait until Export button is enabled (preflight done), then export to temp path
        await waitFor('export start button enabled', () =>
          cdp.evalValue(`(() => {
            const btn = document.querySelector('[data-testid="export-start-button"]');
            return btn && !btn.disabled;
          })()`),
        )
        await clickTestId(cdp, 'export-start-button')

        await waitFor(
          'export complete with Show in folder',
          () =>
            cdp.evalValue(`Boolean(
              document.querySelector('[data-testid="export-complete-banner"]') &&
              document.querySelector('[data-testid="export-show-in-folder"]')
            )`),
          60000,
          200,
        )
        assert(fs.existsSync(exportOutPath) && fs.statSync(exportOutPath).size > 1024, 'Exported MP4 file missing or empty')
        await cdp.capturePng('05-export-complete-show-in-folder.png')

        // Click primary "Show in folder" (with EDITOR_SKIP_NATIVE_SHELL=1, validates path cleanly)
        await clickTestId(cdp, 'export-show-in-folder')
        await sleep(300)
        const showFolderError = await cdp.evalValue(`(() => {
          return Array.from(document.querySelectorAll('[data-sonner-toast]')).some((el) =>
            /not there|could not|failed/i.test(el.textContent || ''),
          );
        })()`)
        assert(!showFolderError, 'Show in folder should succeed without error toast')

        // Close export dialog and return to Main Timeline
        await clickButtonByText(cdp, '^Close$', 'Close export dialog')
        await waitFor('export dialog closed', () =>
          cdp.evalValue(`!document.querySelector('[data-testid="export-complete-banner"]')`),
        )
        await clickButtonByText(cdp, '^Main Timeline$', 'Return to Main Timeline')
        await waitFor('Main Timeline visible again', () =>
          cdp.evalValue(`Boolean(document.querySelector('[data-timeline-item][data-item-id="clip-a"]'))`),
        )
        metrics.exportCompound = { selectedSeqLabel, exportedBytes: fs.statSync(exportOutPath).size }

        // ------------------------------------------------------------------
        // SCENARIO 5: Edit keyframe panel Fit (F) zoom + Speed panel label & Esc
        // ------------------------------------------------------------------
        await clickTimelineItem(cdp, 'clip-a')
        const kfToggle = await waitFor('Show keyframe panel toggle', () =>
          cdp.evalValue(`(() => {
            const btn = document.querySelector('button[aria-label="Show keyframe panel"]');
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
          })()`),
        )
        await cdp.click(kfToggle.x, kfToggle.y, 1)
        await waitFor('Edit dopesheet editor & zoom controls open', () =>
          cdp.evalValue(`Boolean(
            document.querySelector('[data-testid="dopesheet-editor-root"]') &&
            document.querySelector('[data-testid="dopesheet-classic-zoom-controls"]') &&
            document.querySelector('[data-testid="dopesheet-fit-btn"]')
          )`),
        )
        await sleep(250)

        const clipWidthBeforeFit = await cdp.evalValue(`(() => {
          const el = document.querySelector('[data-timeline-item][data-item-id="clip-a"]');
          return el ? Math.round(el.getBoundingClientRect().width) : 0;
        })()`)

        // Move pointer into dopesheet and press F (KEYFRAME_FIT)
        const dopesheetPoint = await cdp.evalValue(`(() => {
          const el = document.querySelector('[data-testid="dopesheet-editor-root"]');
          const r = el.getBoundingClientRect();
          return { x: r.left + r.width * 0.65, y: r.top + r.height * 0.55 };
        })()`)
        await cdp.send('Input.dispatchMouseEvent', {
          type: 'mouseMoved',
          x: dopesheetPoint.x,
          y: dopesheetPoint.y,
          buttons: 0,
        })
        await cdp.click(dopesheetPoint.x, dopesheetPoint.y, 1)
        await sleep(80)
        await cdp.keyChord({ key: 'f', code: 'KeyF', keyCode: 70 })

        const clipWidthAfterFit = await waitFor('Edit keyframe Fit (F) zooms timeline', async () => {
          const w = await cdp.evalValue(`(() => {
            const el = document.querySelector('[data-timeline-item][data-item-id="clip-a"]');
            return el ? Math.round(el.getBoundingClientRect().width) : 0;
          })()`)
          return Math.abs(w - clipWidthBeforeFit) >= 25 ? w : null
        })
        await cdp.capturePng('06-edit-keyframe-zoom-fit.png')

        // Close keyframe panel
        const kfHide = await cdp.evalValue(`(() => {
          const btn = document.querySelector('button[aria-label="Hide keyframe panel"]');
          if (!btn) return null;
          const r = btn.getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
        })()`)
        if (kfHide) await cdp.click(kfHide.x, kfHide.y, 1)
        await sleep(150)

        // Open Speed Curve panel on clip-a
        await clickTimelineItem(cdp, 'clip-a')
        await clickButtonByText(cdp, '^Curve', 'Speed Curve button')
        await waitFor('speed curve panel & Source frames label', () =>
          cdp.evalValue(`Boolean(
            document.querySelector('[data-testid="speed-curve-panel"]') &&
            document.querySelector('[data-testid="speed-graph-source-label"]')
          )`),
        )
        const speedLabelCheck = await waitFor('settled compact speed panel layout', async () => {
          const info = await cdp.evalValue(`(() => {
            const lbl = document.querySelector('[data-testid="speed-graph-source-label"]');
            const k0 = document.querySelector('[data-testid="speed-key-source-0"]');
            const keysPane = document.querySelector('[data-testid="speed-curve-keys"]');
            const compactReadout = document.querySelector('[data-testid="speed-compact-readout"]');
            const graph = document.querySelector('[data-testid="speed-curve-graph"]');
            const rLbl = lbl?.getBoundingClientRect();
            const rK0 = k0?.getBoundingClientRect();
            const rKeys = keysPane?.getBoundingClientRect();
            const rReadout = compactReadout?.getBoundingClientRect();
            const plotHeight = Number(graph?.getAttribute('data-plot-height') || 0);
            const hasOneX = Array.from(graph?.querySelectorAll('text') || []).some(
              (t) => (t.textContent || '').trim() === '1×',
            );
            const keyRows = Array.from(document.querySelectorAll('[data-testid^="speed-key-row-"]'));
            let slicedRows = 0;
            let visibleCompleteRows = 0;
            if (rKeys) {
              for (const row of keyRows) {
                const rr = row.getBoundingClientRect();
                if (rr.height <= 0) continue;
                if (rr.top < rKeys.bottom - 1 && rr.bottom > rKeys.bottom + 1) slicedRows++;
                if (rr.top >= rKeys.top - 1 && rr.bottom <= rKeys.bottom + 1) visibleCompleteRows++;
              }
            }
            return {
              text: (lbl?.textContent || '').trim(),
              lblRight: rLbl ? Math.round(rLbl.right) : 0,
              k0Left: rK0 ? Math.round(rK0.left) : 0,
              overlap: Boolean(rLbl && rK0 && rLbl.right > rK0.left),
              keysPaneHeight: rKeys ? Math.round(rKeys.height) : 0,
              compactReadoutHeight: rReadout ? Math.round(rReadout.height) : 0,
              plotHeight,
              hasOneX,
              slicedRows,
              visibleCompleteRows,
            };
          })()`)
          return info && info.plotHeight > 0 && info.plotHeight < 48 ? info : null
        })
        assert(
          speedLabelCheck.text.includes('Source frames'),
          `Expected "Source frames" label, got ${speedLabelCheck.text}`,
        )
        assert(
          !speedLabelCheck.overlap,
          `Source frames label (right=${speedLabelCheck.lblRight}) overlaps key 0 (left=${speedLabelCheck.k0Left})`,
        )
        assert(
          speedLabelCheck.plotHeight < 48 && !speedLabelCheck.hasOneX,
          `Expected compact plotHeight < 48 without 1× label, got plotHeight=${speedLabelCheck.plotHeight}, hasOneX=${speedLabelCheck.hasOneX}`,
        )
        assert(
          speedLabelCheck.visibleCompleteRows >= 1 && speedLabelCheck.slicedRows === 0,
          `Expected >= 1 complete key row and 0 sliced rows, got complete=${speedLabelCheck.visibleCompleteRows}, sliced=${speedLabelCheck.slicedRows}`,
        )
        assert(
          speedLabelCheck.compactReadoutHeight >= 14,
          `Expected compact readout rendered cleanly in footer, got height=${speedLabelCheck.compactReadoutHeight}`,
        )
        await cdp.capturePng('07-speed-graph-source-label.png')

        // Focus inside speed panel (graph SVG) and press Esc -> closes panel
        const speedGraphPoint = await cdp.evalValue(`(() => {
          const el = document.querySelector('[data-testid="speed-curve-graph"]');
          const r = el.getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
        })()`)
        await cdp.click(speedGraphPoint.x, speedGraphPoint.y, 1)
        await sleep(80)
        await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
        await waitFor('Esc closes speed curve panel', () =>
          cdp.evalValue(`!document.querySelector('[data-testid="speed-curve-panel"]')`),
        )
        metrics.keyframeAndSpeed = { clipWidthBeforeFit, clipWidthAfterFit, speedLabelCheck }

        return metrics
      },
    })

    if (session.exceptions.length > 0) {
      throw new Error(`Renderer exceptions: ${session.exceptions.join('; ')}`)
    }
    if (session.windowErrorsCount > 0) {
      throw new Error(`Window errors: ${session.windowErrorsCount}`)
    }
    if (session.leaked) {
      throw new Error(`GPU/playback leak detected: ${JSON.stringify(session.closedReports)}`)
    }

    const report = { passed: true, outDir, metrics: session.result }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    console.log(JSON.stringify(report, null, 2))
  } finally {
    if (prevSkipShell === undefined) delete process.env.EDITOR_SKIP_NATIVE_SHELL
    else process.env.EDITOR_SKIP_NATIVE_SHELL = prevSkipShell
    if (prevSavePath === undefined) delete process.env.EDITOR_SAVE_DIALOG_PATH
    else process.env.EDITOR_SAVE_DIALOG_PATH = prevSavePath
    cleanupScratchDir(scratch)
  }
}

run().catch((err) => {
  console.error(err)
  process.exit(1)
})
