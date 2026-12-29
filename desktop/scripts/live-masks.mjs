#!/usr/bin/env node
// Live check, in the standalone app over CDP, of a 59.94 fps project where a clip is shown through a luma track matte
// (a grey-to-white gradient layer) and cut by two intersecting boolean masks whose Mask Expansion is keyframed:
// - the preview draws it and plays it smoothly at 59.94 fps;
// - a 60-frame export matches the engine's own renders of the same frames, and those renders keep only the masks'
//   intersection, grow with the expansion, carry the gradient's luma, and leave no halo along the cut.
// Needs `npm --prefix desktop/apps/standalone run build` and an `editor` CLI build (`cargo build -p editor-cli`).
// Usage: node desktop/scripts/live-masks.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import { parseArgs, seedSimpleWorkspace } from './e2e-cdp-utils.mjs'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  clickElement as clickLiveElement,
  comparePngLuma,
  lumaAt,
  meanAbs,
  playback,
  previewAt,
  readPng,
} from './live-helpers.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  runtimeEnv,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const PROJECT_ID = 'live-masks'
const FPS = 59.94
// Just under the 3 s fixture clip (90 frames at 30 fps).
const FRAMES = 179
const EXPORT_FRAMES = 60
const [W, H] = [1920, 1080]
const BACKGROUND = [200, 200, 200]
const FIXTURE = path.resolve(import.meta.dirname, '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
// Mask A, an ellipse left of centre (Add), grows from 0 to 40 px; mask B, a 20-degree rectangle right of centre
// (Intersect), from -20 to 20 px, both over the first 60 frames.
const EXPANSION_A = [0, 40]
const EXPANSION_B = [-20, 20]
// Points (in canvas pixels) clear of every edge at every expansion: inside A only, inside B only, inside both.
const ONLY_A = [360, 540]
const ONLY_B = [1600, 540]
const BOTH = [1000, 540]
// Frame 0 last: a seek to the frame already shown delivers nothing new.
const PROBES = [30, 59, 0]

const track = (id, name, order) => ({
  id,
  name,
  kind: 'video',
  height: 60,
  locked: false,
  visible: true,
  muted: false,
  solo: false,
  order,
})

const lane = (property, id, [from, to]) => ({
  property,
  keyframes: [
    { id: `${id}0`, frame: 0, value: from, easing: 'linear' },
    { id: `${id}1`, frame: EXPORT_FRAMES - 1, value: to, easing: 'linear' },
  ],
})

function mask(id, shapeType, transform, maskMode, maskExpansion) {
  return {
    id,
    type: 'shape',
    trackId: `t-${id}`,
    from: 0,
    durationInFrames: FRAMES,
    label: id,
    shapeType,
    fillColor: '#ffffff',
    isMask: true,
    maskType: 'alpha',
    maskFeather: 0,
    maskMode,
    maskExpansion,
    transform: { rotation: 0, opacity: 1, ...transform },
  }
}

// The seed leaves the clip without its matte and Mask B on Add: the Properties panel sets both (`editInPanel`).
function project(now) {
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'Live Masks',
    createdAt: now,
    updatedAt: now,
    duration: FRAMES / FPS,
    metadata: { width: W, height: H, fps: FPS, backgroundColor: '#c8c8c8' },
    media: { clip0: FIXTURE },
    timeline: {
      tracks: [track('t-grad', 'Matte', 0), track('t-mask-a', 'Mask A', 1), track('t-mask-b', 'Mask B', 2), track('t-clip', 'Clip', 3)],
      items: [
        {
          id: 'grad',
          type: 'shape',
          trackId: 't-grad',
          from: 0,
          durationInFrames: FRAMES,
          label: 'Gradient',
          shapeType: 'rectangle',
          fillType: 'linear',
          gradientStartColor: '#303030',
          gradientEndColor: '#ffffff',
          gradientAngle: 0,
          transform: { x: 0, y: 0, width: W, height: H, rotation: 0, opacity: 1 },
        },
        mask('mask-a', 'ellipse', { x: -150, y: 0, width: 1100, height: 800 }, 'add', EXPANSION_A[0]),
        mask('mask-b', 'rectangle', { x: 200, y: 0, width: 1000, height: 700, rotation: 20 }, 'add', EXPANSION_B[0]),
        {
          id: 'clip',
          type: 'video',
          trackId: 't-clip',
          from: 0,
          durationInFrames: FRAMES,
          label: 'Clip',
          mediaId: 'clip0',
          sourceWidth: 256,
          sourceHeight: 144,
          sourceFps: 30,
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          embeddedAudioMuted: true,
          volume: -60,
          transform: { x: 0, y: 0, width: W, height: H, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
      ],
      transitions: [],
      keyframes: [
        { itemId: 'mask-a', lanes: [lane('maskExpansion', 'ea', EXPANSION_A)] },
        { itemId: 'mask-b', lanes: [lane('maskExpansion', 'eb', EXPANSION_B)] },
      ],
      compositions: [],
    },
  }
}

function seedWorkspace(workspaceDir, fixtureCopy) {
  const now = Date.now()
  const doc = project(now)
  doc.media = { clip0: fixtureCopy }
  seedSimpleWorkspace(workspaceDir, doc, [{ id: 'clip0', filePath: fixtureCopy }], { now })
}

const clickElement = (cdp, selector) => clickLiveElement(cdp, selector, { leftOffsetMax: 40 })

// Opens the select whose trigger is `testId` and picks the option `pick` names: an index (the UI language does not
// move it) or an option's exact text (a layer's label).
async function pickOption(cdp, testId, pick) {
  await clickElement(cdp, `[data-testid="${testId}"]`)
  const at = await waitFor(`${testId} options`, () =>
    cdp.evalValue(`(() => {
      const options = [...document.querySelectorAll('[role="option"]')];
      const pick = ${JSON.stringify(pick)};
      const el = typeof pick === 'number' ? options[pick] : options.find((o) => o.textContent.trim() === pick);
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    })()`),
  )
  await cdp.click(at.x, at.y)
  await sleep(400)
}

// The edit path a user takes: select the clip, set its Track Matte to the gradient by luma, select Mask B and set
// its Mask Mode to Intersect, all in the Properties panel; then what the engine session holds.
async function editInPanel(cdp) {
  await clickElement(cdp, '[data-timeline-item][data-item-id="clip"]')
  await pickOption(cdp, 'track-matte-layer-select', 'Gradient')
  await pickOption(cdp, 'track-matte-mode-select', 2)
  await clickElement(cdp, '[data-timeline-item][data-item-id="mask-b"]')
  await clickElement(cdp, '[data-testid="clip-tab-content"]')
  await pickOption(cdp, 'mask-mode-select', 2)
  // Focus leaves the select it is on, or the Space that starts playback would open it.
  await cdp.evalValue('document.activeElement?.blur()')
  const raw = await cdp.evalValue('window.editorHost.session.projectJson()')
  const doc = typeof raw === 'string' ? JSON.parse(raw) : raw
  const byId = Object.fromEntries(doc.timeline.items.map((item) => [item.id, item]))
  const lanes = (id) =>
    doc.timeline.keyframes
      .find((k) => k.itemId === id)
      ?.lanes?.find((l) => l.property === 'maskExpansion')
      ?.keyframes.map((k) => [k.frame, k.value])
  return {
    clipTrackMatte: byId.clip?.trackMatte ?? null,
    maskModes: { 'mask-a': byId['mask-a']?.maskMode ?? null, 'mask-b': byId['mask-b']?.maskMode ?? null },
    expansionKeys: { 'mask-a': lanes('mask-a') ?? null, 'mask-b': lanes('mask-b') ?? null },
  }
}

const bgLuma = 0.2126 * BACKGROUND[0] + 0.7152 * BACKGROUND[1] + 0.0722 * BACKGROUND[2]
const offBackground = (img, x, y) => Math.abs(lumaAt(img, x, y) - bgLuma)
const compare = (a, b, where = () => true) => comparePngLuma(a, b, where)

// Where a render leaves the background, every other row: the cut's edges (each row's first and last shown pixel,
// and every switch in between), the area shown, and the halos: an edge pixel darker or lighter than both the
// background and the picture two pixels inside it, by more than 8 codes.
function edges(img) {
  const shown = (x, y) => offBackground(img, x, y) > 2
  const band = new Set()
  let area = 0
  let checked = 0
  let halos = 0
  for (let y = 0; y < img.h; y += 2) {
    for (let x = 1; x < img.w - 3; x++) {
      if (shown(x, y)) area++
      const entering = shown(x, y) && !shown(x - 1, y)
      const leaving = shown(x, y) && !shown(x + 1, y)
      if (!entering && !leaving) continue
      const inside = entering ? x + 2 : x - 2
      for (let k = -3; k <= 3; k++) band.add(y * img.w + x + k)
      if (inside < 0 || inside >= img.w || !shown(inside, y)) continue
      const [v, i] = [lumaAt(img, x, y), lumaAt(img, inside, y)]
      checked++
      if (v < Math.min(bgLuma, i) - 8 || v > Math.max(bgLuma, i) + 8) halos++
    }
  }
  return { area: area * 2, edgePixelsChecked: checked, haloPct: Number(((halos * 100) / Math.max(1, checked)).toFixed(3)), band }
}

// What the luma matte lets through, column band by column band across the masks' intersection: the shown picture's
// distance from the background over the unmatted picture's (where that stands clear of the background), beside the
// gradient's own luma at the same pixels, which is what a luma matte should let through.
function matteProfile(matted, plain, gradient, bands = 8) {
  const x0 = 620
  const x1 = 1320
  const out = []
  for (let b = 0; b < bands; b++) {
    let sum = 0
    let want = 0
    let n = 0
    for (let y = 440; y < 640; y += 2) {
      for (let x = x0 + Math.floor(((x1 - x0) * b) / bands); x < x0 + ((x1 - x0) * (b + 1)) / bands; x += 2) {
        const d = lumaAt(plain, x, y) - bgLuma
        if (Math.abs(d) < 30) continue
        sum += (lumaAt(matted, x, y) - bgLuma) / d
        want += lumaAt(gradient, x, y) / 255
        n++
      }
    }
    out.push(n ? { got: Number((sum / n).toFixed(3)), want: Number((want / n).toFixed(3)), pixels: n } : null)
  }
  return out
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2), 'editor-live-masks')
  assertBuiltArtifacts()
  const cli = findEditorCli()
  if (!cli) throw new Error('no editor CLI build; run `cargo build -p editor-cli` first')
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-masks-'))
  try {
    fs.mkdirSync(outDir, { recursive: true })
    const dirs = Object.fromEntries(['user-data', 'workspace', 'cache'].map((d) => [d, path.join(scratch, d)]))
    for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true })
    const fixtureCopy = path.join(scratch, 'clip0.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    seedWorkspace(dirs.workspace, fixtureCopy)
    const exportMp4 = path.join(scratch, 'export-60.mp4')
    const projectFile = path.join(scratch, 'project.json')

    const session = await withElectronSession({
      userDataDir: dirs['user-data'],
      workspaceDir: dirs.workspace,
      cacheDir: dirs.cache,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        const panel = await editInPanel(cdp)
        await cdp.capturePng('editor-panel.png')
        const viewport = await measurePreviewViewport(cdp)
        await cdp.capturePng('editor.png')
        const probes = []
        for (const frame of PROBES) probes.push(await previewAt(cdp, frame, outDir))
        const play = await playback(cdp, 2500)
        const live = await cdp.evalValue('window.editorHost.session.projectJson()')
        fs.writeFileSync(projectFile, typeof live === 'string' ? live : JSON.stringify(live))
        const exported = await cdp.evalValue(`(async () => {
          const projectJson = await window.editorHost.session.projectJson();
          const jobId = await window.editorHost.export.start({
            projectJson,
            mediaFiles: { clip0: ${JSON.stringify(fixtureCopy)} },
            outPath: ${JSON.stringify(exportMp4)},
            codec: 'h264',
            audioCodec: 'aac',
            width: ${W},
            height: ${H},
            fromFrame: 0,
            toFrame: ${EXPORT_FRAMES},
            overwrite: true,
          });
          for (let i = 0; i < 6000; i++) {
            const p = await window.editorHost.export.progress(jobId);
            if (p.status === 'done' || p.status === 'error' || p.status === 'cancelled') return p;
            await new Promise((r) => setTimeout(r, 100));
          }
          throw new Error('export timed out');
        })()`)
        return { panel, viewport, probes, play, exported }
      },
    })

    const env = runtimeEnv(process.env)
    const media = ['--media', `clip0=${fixtureCopy}`]
    const probe = JSON.parse(execFileSync(cli, ['probe', exportMp4], { env, encoding: 'utf8' }))
    const video = probe.video ?? probe
    // The same project without the matte (and without the gradient, which would then draw over everything), and
    // the gradient alone (drawn over everything once it is no matte): what the matte lets through, and what it should.
    const variant = (file, keepGradient) => {
      const doc = JSON.parse(fs.readFileSync(projectFile, 'utf8'))
      for (const item of doc.timeline.items) delete item.trackMatte
      if (!keepGradient) doc.timeline.items = doc.timeline.items.filter((item) => item.id !== 'grad')
      fs.writeFileSync(file, JSON.stringify(doc))
      return file
    }
    const plainFile = variant(path.join(scratch, 'project-no-matte.json'), false)
    const gradientFile = variant(path.join(scratch, 'project-gradient.json'), true)
    const renders = {}
    const frames = PROBES.map((frame) => {
      const tag = String(frame).padStart(3, '0')
      const exp = path.join(outDir, `export-${tag}.png`)
      const ref = path.join(outDir, `render-${tag}.png`)
      const plain = path.join(outDir, `render-no-matte-${tag}.png`)
      const grad = path.join(outDir, `render-gradient-${tag}.png`)
      execFileSync(cli, ['frame', exportMp4, '--at', String((frame + 0.5) / FPS), '--out', exp], { env })
      execFileSync(cli, ['render', projectFile, '--frame', String(frame), '--out', ref, ...media], { env })
      execFileSync(cli, ['render', plainFile, '--frame', String(frame), '--out', plain, ...media], { env })
      execFileSync(cli, ['render', gradientFile, '--frame', String(frame), '--out', grad, ...media], { env })
      const [e, r, p, g] = [readPng(exp), readPng(ref), readPng(plain), readPng(grad)]
      renders[frame] = r
      const cut = edges(r)
      return {
        frame,
        whole: compare(e, r),
        // The export against the render on the cut's edges only (3 px either side).
        edges: compare(e, r, (x, y) => cut.band.has(y * r.w + x)),
        area: cut.area,
        edgePixelsChecked: cut.edgePixelsChecked,
        haloPct: cut.haloPct,
        onlyA: Number(offBackground(r, ...ONLY_A).toFixed(2)),
        onlyB: Number(offBackground(r, ...ONLY_B).toFixed(2)),
        both: Number(offBackground(r, ...BOTH).toFixed(2)),
        matte: matteProfile(r, p, g),
      }
    })

    const { panel, viewport, probes, play, exported } = session.result
    const keys = (lane) => JSON.stringify([[0, lane[0]], [EXPORT_FRAMES - 1, lane[1]]])
    const byFrame = Object.fromEntries(frames.map((f) => [f.frame, f]))
    const probeAt = Object.fromEntries(probes.map((p) => [p.frame, p]))
    const previewMotion = Number(meanAbs(probeAt[0].luma, probeAt[59].luma).toFixed(3))
    const expectedFrames = (play.spanMs / 1000) * FPS
    const gap = 1000 / FPS
    const matteFollowsTheGradient = frames.every(
      ({ matte }) =>
        matte.every((band) => band && band.pixels > 100 && Math.abs(band.got - band.want) <= 0.05) &&
        matte[matte.length - 1].want - matte[0].want > 0.15,
    )
    const checks = {
      cleanHost:
        !session.leaked &&
        session.windowErrorsCount === 0 &&
        session.consoleErrors.length === 0 &&
        session.exceptions.length === 0 &&
        session.exitCode === 0,
      thePanelSetTheMatteAndTheMode:
        panel.clipTrackMatte?.layerId === 'grad' &&
        panel.clipTrackMatte?.mode === 'luma' &&
        panel.maskModes['mask-a'] === 'add' &&
        panel.maskModes['mask-b'] === 'intersect' &&
        JSON.stringify(panel.expansionKeys['mask-a']) === keys(EXPANSION_A) &&
        JSON.stringify(panel.expansionKeys['mask-b']) === keys(EXPANSION_B),
      viewportDrawn: viewport.nonBlackPct >= 5 && viewport.lumaStdDev > 1,
      everyProbeDelivered: probes.every((p) => p.delivered),
      previewMovesWithTheExpansion: previewMotion > 1,
      smoothPlaybackAt5994:
        play.distinct >= 0.9 * expectedFrames &&
        play.backwards === 0 &&
        play.p95GapMs <= 1.5 * gap &&
        play.maxGapMs <= 3 * gap &&
        play.spanMs >= 2000,
      exportDone: exported?.status === 'done',
      export60Frames: exported?.summary?.frames === EXPORT_FRAMES && video.width === W && video.height === H,
      exportMatchesTheEngine: frames.every((f) => f.whole.psnr >= 35 && f.whole.badPct < 0.1),
      exportEdgesMatchTheEngine: frames.every((f) => f.edges.psnr >= 30 && f.edges.badPct < 1),
      onlyTheIntersectionShows: frames.every((f) => f.onlyA <= 2 && f.onlyB <= 2 && f.both > 2),
      theExpansionGrowsTheCut: byFrame[59].area > 1.05 * byFrame[0].area && byFrame[30].area > byFrame[0].area,
      theLumaMatteFollowsTheGradient: matteFollowsTheGradient,
      noHaloOnTheCut: frames.every((f) => f.edgePixelsChecked > 500 && f.haloPct < 1),
    }
    const passed = Object.values(checks).every(Boolean)
    const report = {
      timestamp: new Date().toISOString(),
      platform: process.platform,
      passed,
      checks,
      panel,
      probes: probes.map(({ frame, delivered }) => ({ frame, delivered })),
      viewport,
      previewMotion,
      playback: play,
      export: { status: exported?.status, summary: exported?.summary, probe: video },
      frames,
      host: {
        leaked: session.leaked,
        windowErrors: session.windowErrorsCount,
        consoleErrors: session.consoleErrors,
        exceptions: session.exceptions,
        exitCode: session.exitCode,
        closedReports: session.closedReports,
      },
    }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    const { frames: _played, ...playSummary } = play
    console.log(JSON.stringify({ passed, outDir, checks, panel, playback: playSummary, frames }, null, 2))
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
