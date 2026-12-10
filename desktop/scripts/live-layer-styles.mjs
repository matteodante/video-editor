#!/usr/bin/env node
// Live check, in the standalone app over CDP, of a 4K project holding a nested title composition with Drop Shadow,
// Outer Glow, a cross-layer Displacement Map and keyframed Precomp Time Remapping:
// - the preview draws it, holds the freeze exactly and plays it smoothly;
// - a 4K export matches the engine's own renders of the same frames.
// Needs `npm --prefix desktop/apps/standalone run build` and an `editor` CLI build (`cargo build -p editor-cli`).
// Usage: node desktop/scripts/live-layer-styles.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import zlib from 'node:zlib'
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

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-live-layer-styles-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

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
  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify({ version: '1.0', updatedAt: now, projects: [{ id: PROJECT_ID, name: 'Live Layer Styles', updatedAt: now }] }),
  )
  const dir = path.join(workspaceDir, 'projects', PROJECT_ID)
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(path.join(dir, 'media-links.json'), JSON.stringify({ version: '1.0', mediaIds: [] }))
  fs.writeFileSync(path.join(dir, 'project.json'), JSON.stringify(project(now), null, 2))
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

// Seeks to `frame`, waits until the engine delivers it, then crops the preview from a full-page capture (a clipped
// capture returns the engine surface black on macOS): a PNG of it and a 96x54 luma grid.
async function previewAt(cdp, frame, outDir) {
  const delivered = await cdp.evalValue(`(async () => {
    const got = new Promise((resolve) => {
      let unsub = () => {};
      const timer = setTimeout(() => { unsub(); resolve(false); }, 8000);
      unsub = window.editorHost.frames.subscribe((f) => {
        try { f.open().close(); } catch {}
        if (f.n === ${frame}) { clearTimeout(timer); unsub(); resolve(true); }
      });
    });
    window.__m3Seek(${frame});
    return got;
  })()`)
  await sleep(350)
  const rect = await cdp.evalValue(`(() => {
    const host = document.querySelector('[data-engine-preview]');
    const target = host && (host.querySelector('canvas') || host);
    if (!target) return null;
    const r = target.getBoundingClientRect();
    return { x: Math.max(0, r.left), y: Math.max(0, r.top), width: r.width, height: r.height };
  })()`)
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const crop = await cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const sx = bmp.width / window.innerWidth;
    const sy = bmp.height / window.innerHeight;
    const r = ${JSON.stringify(rect)};
    const full = document.createElement('canvas');
    full.width = Math.round(r.width * sx);
    full.height = Math.round(r.height * sy);
    full.getContext('2d').drawImage(bmp, r.x * sx, r.y * sy, r.width * sx, r.height * sy, 0, 0, full.width, full.height);
    const grid = document.createElement('canvas');
    grid.width = 96;
    grid.height = 54;
    const g = grid.getContext('2d');
    g.drawImage(full, 0, 0, 96, 54);
    const data = g.getImageData(0, 0, 96, 54).data;
    const luma = [];
    for (let i = 0; i < data.length; i += 4) luma.push(0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2]);
    bmp.close();
    return { png: full.toDataURL('image/png').split(',')[1], luma };
  })()`)
  fs.writeFileSync(path.join(outDir, `preview-${String(frame).padStart(3, '0')}.png`), Buffer.from(crop.png, 'base64'))
  return { frame, delivered, luma: crop.luma }
}

const meanAbs = (a, b) => a.reduce((s, v, i) => s + Math.abs(v - b[i]), 0) / a.length

// Plays from frame 0 for `ms` and records each frame the engine delivers until the pause key goes down (what the
// paused player shows after it is not playback).
async function playback(cdp, ms) {
  await cdp.evalValue(`(() => {
    window.__liveArrivals = [];
    window.__liveUnsub = window.editorHost.frames.subscribe((f) => {
      window.__liveArrivals.push([f.n, performance.now()]);
      try { f.open().close(); } catch {}
    });
    window.__m3Seek(0);
  })()`)
  await sleep(600)
  await cdp.evalValue(`window.__liveArrivals.length = 0`)
  await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  await sleep(ms)
  const pausedAt = await cdp.evalValue('performance.now()')
  await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  await sleep(300)
  const all = await cdp.evalValue(`(() => { window.__liveUnsub(); return window.__liveArrivals; })()`)
  const arrivals = all.filter(([, t]) => t < pausedAt)
  const frames = arrivals.map(([n]) => n)
  const gaps = arrivals.slice(1).map(([, t], i) => t - arrivals[i][1])
  const sorted = [...gaps].sort((a, b) => a - b)
  const span = arrivals.length > 1 ? arrivals[arrivals.length - 1][1] - arrivals[0][1] : 0
  return {
    delivered: arrivals.length,
    distinct: new Set(frames).size,
    firstFrame: frames[0] ?? null,
    lastFrame: frames[frames.length - 1] ?? null,
    backwards: frames.slice(1).filter((n, i) => n < frames[i]).length,
    skipped: frames.slice(1).reduce((s, n, i) => s + Math.max(0, n - frames[i] - 1), 0),
    spanMs: Math.round(span),
    fps: span > 0 ? Number((((arrivals.length - 1) * 1000) / span).toFixed(2)) : 0,
    p95GapMs: Number((sorted[Math.floor(sorted.length * 0.95)] ?? 0).toFixed(1)),
    maxGapMs: Number((sorted[sorted.length - 1] ?? 0).toFixed(1)),
    frames,
    afterPause: all.filter(([, t]) => t >= pausedAt).map(([n]) => n),
  }
}

// RGB(A) 8-bit, non-interlaced PNGs as the editor CLI writes them.
function readPng(file) {
  const b = fs.readFileSync(file)
  let i = 8
  let w = 0
  let h = 0
  let channels = 0
  const idat = []
  while (i < b.length) {
    const n = b.readUInt32BE(i)
    const type = b.toString('latin1', i + 4, i + 8)
    const data = b.subarray(i + 8, i + 8 + n)
    if (type === 'IHDR') {
      w = data.readUInt32BE(0)
      h = data.readUInt32BE(4)
      if (data[8] !== 8 || data[12] !== 0) throw new Error(`${file}: not an 8-bit non-interlaced PNG`)
      channels = { 2: 3, 6: 4 }[data[9]]
      if (!channels) throw new Error(`${file}: colour type ${data[9]}`)
    } else if (type === 'IDAT') idat.push(data)
    i += 12 + n
  }
  const raw = zlib.inflateSync(Buffer.concat(idat))
  const stride = w * channels
  const out = Buffer.alloc(h * stride)
  for (let y = 0; y < h; y++) {
    const filter = raw[y * (stride + 1)]
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1))
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? out[y * stride + x - channels] : 0
      const up = y > 0 ? out[(y - 1) * stride + x] : 0
      const c = x >= channels && y > 0 ? out[(y - 1) * stride + x - channels] : 0
      let pred = 0
      if (filter === 1) pred = a
      else if (filter === 2) pred = up
      else if (filter === 3) pred = (a + up) >> 1
      else if (filter === 4) {
        const p = a + up - c
        const [pa, pb, pc] = [Math.abs(p - a), Math.abs(p - up), Math.abs(p - c)]
        pred = pa <= pb && pa <= pc ? a : pb <= pc ? up : c
      }
      out[y * stride + x] = (line[x] + pred) & 255
    }
  }
  return { w, h, channels, px: out }
}

// Luma PSNR of two same-size PNGs, plus the share of pixels more than 24 codes apart (blocks, smears, garbage).
function compare(fileA, fileB) {
  const a = readPng(fileA)
  const b = readPng(fileB)
  if (a.w !== b.w || a.h !== b.h) return { psnr: 0, badPct: 100, size: [a.w, a.h, b.w, b.h] }
  let se = 0
  let bad = 0
  const n = a.w * a.h
  for (let p = 0; p < n; p++) {
    const ya = 0.2126 * a.px[p * a.channels] + 0.7152 * a.px[p * a.channels + 1] + 0.0722 * a.px[p * a.channels + 2]
    const yb = 0.2126 * b.px[p * b.channels] + 0.7152 * b.px[p * b.channels + 1] + 0.0722 * b.px[p * b.channels + 2]
    se += (ya - yb) ** 2
    if (Math.abs(ya - yb) > 24) bad++
  }
  const mse = se / n
  return {
    psnr: Number((mse === 0 ? 99 : 10 * Math.log10((255 * 255) / mse)).toFixed(2)),
    badPct: Number(((bad * 100) / n).toFixed(4)),
  }
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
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
