#!/usr/bin/env node
// Live check, in the standalone app over CDP, of a 4K project holding a nested title composition with Drop Shadow,
// Outer Glow, a cross-layer Displacement Map and keyframed Precomp Time Remapping:
// - the preview draws it, holds the freeze exactly and plays it smoothly;
// - a 4K export matches the engine's own renders of the same frames.
// Needs `npm --prefix desktop/apps/standalone run build` and an `editor` CLI build (`cargo build -p editor-cli`).
// Usage: node desktop/scripts/live-layer-styles.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import { parseArgs, seedSimpleWorkspace } from './e2e-cdp-utils.mjs'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  comparePngLuma as compare,
  meanAbs,
  playback as runPlayback,
  previewAt,
} from './live-helpers.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  runtimeEnv,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const PROJECT_ID = 'live-layer-styles'
const FPS = 30
const FRAMES = 120
const [W, H] = [3840, 2160]
// Outer frame -> remapped time: real time to 1 s, held to frame 50, back to 0.25 s by frame 80, then fast forward.
const REMAP = [
  [0, 0],
  [30, 1],
  [50, 1],
  [80, 0.25],
  [119, 1.95],
]
const PROBES = [15, 35, 45, 65, 100]

const track = (id, name, order, visible) => ({
  id,
  name,
  kind: 'video',
  height: 60,
  locked: false,
  visible,
  muted: false,
  solo: false,
  order,
})

function project(now) {
  const title = {
    id: 'title-comp',
    name: 'Title',
    fps: FPS,
    width: 1920,
    height: 1080,
    durationInFrames: 60,
    tracks: [track('c-text', 'Text', 0, true), track('c-map', 'Map', 1, false)],
    items: [
      {
        id: 'title',
        type: 'text',
        trackId: 'c-text',
        from: 0,
        durationInFrames: 60,
        label: 'Title',
        text: 'LAYER STYLES',
        color: '#f4f4f4',
        fontFamily: 'Inter',
        fontSize: 150,
        transform: { x: 0, y: 0, width: 1500, height: 260, rotation: 0, opacity: 1 },
        layerStyles: [
          { id: 'ds', kind: 'dropShadow', color: '#000000', opacity: 0.8, angle: 120, distance: 12, spread: 10, size: 14 },
          { id: 'og', kind: 'outerGlow', color: '#ffd84a', opacity: 0.9, spread: 0, size: 22 },
        ],
        effects: [
          {
            id: 'title-dm',
            enabled: true,
            effect: {
              type: 'gpu-effect',
              gpuEffectType: 'gpu-displacement-map',
              params: { layer: 'ripple', horizontalSource: 'luminance', verticalSource: 'off', maxHorizontal: 28, maxVertical: 0 },
            },
          },
        ],
      },
      {
        id: 'ripple',
        type: 'shape',
        trackId: 'c-map',
        from: 0,
        durationInFrames: 60,
        label: 'Ripple',
        shapeType: 'circle',
        fillColor: '#ffffff',
        transform: { x: 0, y: 0, width: 360, height: 360, rotation: 0, opacity: 1 },
      },
    ],
    transitions: [],
    keyframes: [
      {
        itemId: 'ripple',
        lanes: [
          {
            property: 'x',
            keyframes: [
              { id: 'r0', frame: 0, value: -800, easing: 'linear' },
              { id: 'r1', frame: 59, value: 800, easing: 'linear' },
            ],
          },
        ],
      },
    ],
  }
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'Live Layer Styles',
    createdAt: now,
    updatedAt: now,
    duration: FRAMES / FPS,
    metadata: { width: W, height: H, fps: FPS, backgroundColor: '#0d1424' },
    media: {},
    timeline: {
      tracks: [track('t-title', 'V2', 0, true), track('t-bg', 'V1', 1, true)],
      items: [
        {
          id: 'bg',
          type: 'shape',
          trackId: 't-bg',
          from: 0,
          durationInFrames: FRAMES,
          label: 'Background',
          shapeType: 'rectangle',
          fillColor: '#1b2a4a',
          transform: { x: 0, y: 0, width: W * 0.9, height: H * 0.9, rotation: 0, opacity: 1 },
        },
        {
          id: 'nest',
          type: 'composition',
          trackId: 't-title',
          compositionId: 'title-comp',
          from: 0,
          durationInFrames: FRAMES,
          label: 'Title',
          compositionWidth: 1920,
          compositionHeight: 1080,
          sourceStart: 0,
          speed: 1,
          transform: { x: 0, y: 0, width: W, height: H, rotation: 0, opacity: 1 },
        },
      ],
      transitions: [],
      keyframes: [
        {
          itemId: 'nest',
          lanes: [
            {
              property: 'timeRemap',
              keyframes: REMAP.map(([frame, value], i) => ({ id: `tr${i}`, frame, value, easing: 'linear' })),
            },
          ],
        },
      ],
      compositions: [title],
    },
  }
}

function seedWorkspace(workspaceDir) {
  const now = Date.now()
  seedSimpleWorkspace(workspaceDir, project(now), [], { now })
}

// The nested frame the remap shows at an outer frame (linear keys, clamped to the 60-frame composition).
function nestedFrame(outer) {
  let seconds = REMAP[REMAP.length - 1][1]
  for (let i = 1; i < REMAP.length; i++) {
    const [f0, v0] = REMAP[i - 1]
    const [f1, v1] = REMAP[i]
    if (outer <= f1) {
      seconds = outer <= f0 ? v0 : v0 + ((v1 - v0) * (outer - f0)) / (f1 - f0)
      break
    }
  }
  return Math.min(59, Math.max(0, Math.floor(seconds * FPS + 1e-6)))
}

const playback = (cdp, ms) => runPlayback(cdp, ms, { includeAfterPause: true })

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2), 'editor-live-layer-styles')
  assertBuiltArtifacts()
  const cli = findEditorCli()
  if (!cli) throw new Error('no editor CLI build; run `cargo build -p editor-cli` first')
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-layer-styles-'))
  try {
    fs.mkdirSync(outDir, { recursive: true })
    const dirs = Object.fromEntries(
      ['user-data', 'workspace', 'cache'].map((d) => [d, path.join(scratch, d)]),
    )
    for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true })
    seedWorkspace(dirs.workspace)
    const exportMp4 = path.join(scratch, 'export-4k.mp4')
    const projectFile = path.join(scratch, 'project.json')

    const session = await withElectronSession({
      userDataDir: dirs['user-data'],
      workspaceDir: dirs.workspace,
      cacheDir: dirs.cache,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        const viewport = await measurePreviewViewport(cdp)
        await cdp.capturePng('editor.png')
        const probes = []
        for (const frame of PROBES) probes.push(await previewAt(cdp, frame, outDir))
        const play = await playback(cdp, 3500)
        const live = await cdp.evalValue('window.editorHost.session.projectJson()')
        fs.writeFileSync(projectFile, typeof live === 'string' ? live : JSON.stringify(live))
        const exported = await cdp.evalValue(`(async () => {
          const projectJson = await window.editorHost.session.projectJson();
          const jobId = await window.editorHost.export.start({
            projectJson,
            mediaFiles: {},
            outPath: ${JSON.stringify(exportMp4)},
            codec: 'h264',
            audioCodec: 'aac',
            width: ${W},
            height: ${H},
            overwrite: true,
          });
          for (let i = 0; i < 6000; i++) {
            const p = await window.editorHost.export.progress(jobId);
            if (p.status === 'done' || p.status === 'error' || p.status === 'cancelled') return p;
            await new Promise((r) => setTimeout(r, 100));
          }
          throw new Error('export timed out');
        })()`)
        return { viewport, probes, play, exported }
      },
    })

    const env = runtimeEnv(process.env)
    const probe = JSON.parse(execFileSync(cli, ['probe', exportMp4], { env, encoding: 'utf8' }))
    const video = probe.video ?? probe
    // Each export frame against the engine's own render of it, at the middle of the frame's time.
    const exportFrames = [15, 35, 45, 65, 100].map((frame) => {
      const exp = path.join(outDir, `export-${String(frame).padStart(3, '0')}.png`)
      const ref = path.join(outDir, `render-${String(frame).padStart(3, '0')}.png`)
      execFileSync(cli, ['frame', exportMp4, '--at', String((frame + 0.5) / FPS), '--out', exp], { env })
      execFileSync(cli, ['render', projectFile, '--frame', String(frame), '--out', ref], { env })
      return { frame, nested: nestedFrame(frame), ...compare(exp, ref) }
    })
    const exportFreeze = compare(
      path.join(outDir, 'export-035.png'),
      path.join(outDir, 'export-045.png'),
    )

    const { viewport, probes, play, exported } = session.result
    const byFrame = Object.fromEntries(probes.map((p) => [p.frame, p]))
    const previewFreezeDiff = Number(meanAbs(byFrame[35].luma, byFrame[45].luma).toFixed(3))
    const previewMotionDiff = Number(meanAbs(byFrame[15].luma, byFrame[35].luma).toFixed(3))
    const expectedFrames = (play.spanMs / 1000) * FPS
    const checks = {
      cleanHost:
        !session.leaked &&
        session.windowErrorsCount === 0 &&
        session.consoleErrors.length === 0 &&
        session.exceptions.length === 0 &&
        session.exitCode === 0,
      viewportDrawn: viewport.nonBlackPct >= 5 && viewport.lumaStdDev > 1,
      everyProbeDelivered: probes.every((p) => p.delivered),
      previewHoldsTheFreeze: previewFreezeDiff < 0.5,
      previewMovesOutsideIt: previewMotionDiff > 1,
      smoothPlayback:
        play.distinct >= 0.9 * expectedFrames &&
        play.backwards === 0 &&
        play.p95GapMs <= 50 &&
        play.maxGapMs <= 100 &&
        play.spanMs >= 3000,
      exportDone: exported?.status === 'done',
      export4k: video.width === W && video.height === H,
      exportMatchesTheEngine: exportFrames.every((f) => f.psnr >= 35 && f.badPct < 0.1),
      exportHoldsTheFreeze: exportFreeze.psnr >= 45,
    }
    const passed = Object.values(checks).every(Boolean)
    const report = {
      timestamp: new Date().toISOString(),
      platform: process.platform,
      passed,
      checks,
      viewport,
      previewFreezeDiff,
      previewMotionDiff,
      playback: play,
      export: { status: exported?.status, summary: exported, probe: video, frames: exportFrames, freeze: exportFreeze },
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
    const { frames: _frames, ...playSummary } = play
    console.log(JSON.stringify({ passed, outDir, checks, playback: playSummary, exportFrames, exportFreeze }, null, 2))
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
