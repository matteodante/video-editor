#!/usr/bin/env node
// Live check, in the standalone app over CDP, of HDR video in a colour-managed project:
// - a PQ or HLG clip opens and draws (tone mapped for SDR while the project is not colour managed);
// - colour management is turned on from the Settings dialog;
// - the viewer's HDR toggle reopens the viewport on an extended-range canvas: read back as floats from the
//   presenter, mid-tones stay where the SDR view shows them and highlights rise above SDR white (1.0); turning it
//   off again gives the SDR view back;
// - the colour scopes draw in both views;
// - a 10-bit PQ HEVC export of the project carries BT.2020 primaries, the SMPTE ST 2084 transfer and the BT.2020
//   non-constant-luminance matrix.
// Without --clip it first makes its own PQ clip with the `editor` CLI (scene mid grey, white, white three stops
// up and a colour, exported through the ACES 2.0 1,000 cd/m² view), which fixes what the readback must show; real
// clips are read in place.
// Needs `npm --prefix desktop/apps/standalone run build` and an `editor` CLI build (`cargo build -p editor-cli`).
// Usage: node desktop/scripts/live-hdr.mjs [--out-dir <dir>] [--clip <file>]... [--export-frames <n>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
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

const COLOR_MANAGEMENT = {
  config: 'ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5',
  workingSpace: 'ACEScg',
  display: 'sRGB - Display',
  view: 'ACES 2.0 - SDR 100 nits (Rec.709)',
  hdrView: 'ACES 2.0 - HDR 1000 nits (P3 D65)',
}
const SYNTHETIC = { width: 1280, height: 720, fps: 30, frames: 60 }
// Patch centres of the synthetic clip, in viewport (u, v): scene mid grey (sRGB 118, linear 0.18), white, white
// three stops up (a highlight the HDR view shows near 1,000 cd/m²), a colour.
const PATCHES = { grey: [1 / 8, 0.5], white: [3 / 8, 0.5], bright: [5 / 8, 0.5], colour: [7 / 8, 0.5] }
// A 6 x 4 grid over a real clip's picture.
const GRID = Array.from({ length: 24 }, (_, i) => [((i % 6) + 0.5) / 6, (Math.floor(i / 6) + 0.5) / 4])
const PROBE_FRAME = 15
const TAGS = { Bt2020: 'bt2020', Pq: 'smpte2084', Hlg: 'arib-std-b67', Bt2020Ncl: 'bt2020nc', Bt709: 'bt709' }

function parseArgs(argv) {
  const args = { outDir: path.resolve('live-hdr-out'), clips: [], exportFrames: 30 }
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--out-dir') args.outDir = path.resolve(argv[++i])
    else if (argv[i] === '--clip') args.clips.push(path.resolve(argv[++i]))
    else if (argv[i] === '--export-frames') args.exportFrames = Number(argv[++i])
    else throw new Error(`unknown argument ${argv[i]}`)
  }
  return args
}

function probe(cli, env, file) {
  const raw = JSON.parse(execFileSync(cli, ['probe', file], { env, encoding: 'utf8' }))
  const color = /primaries: (\w+), transfer: (\w+), matrix: (\w+), range: (\w+)/.exec(String(raw.color ?? '')) ?? []
  return {
    raw,
    tags: {
      color_primaries: TAGS[color[1]] ?? color[1] ?? null,
      color_transfer: TAGS[color[2]] ?? color[2] ?? null,
      color_space: TAGS[color[3]] ?? color[3] ?? null,
      range: color[4]?.toLowerCase() ?? null,
    },
  }
}

const track = { id: 'track-0', name: 'V1', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, items: [] }

function patchProject(now) {
  const { width: W, height: H, fps, frames } = SYNTHETIC
  const patch = (id, color, u, stops = 0) => ({
    id,
    type: 'shape',
    trackId: track.id,
    from: 0,
    durationInFrames: frames,
    shapeType: 'rectangle',
    fillColor: color,
    transform: { x: (u - 0.5) * W, y: 0, width: W / 5, height: H / 2, rotation: 0, opacity: 1 },
    ...(stops
      ? { effects: [{ id: `${id}-up`, enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-exposure', params: { exposure: stops } } }] }
      : {}),
  })
  return {
    schemaVersion: '2.1',
    id: 'hdr-patches',
    name: 'HDR patches',
    createdAt: now,
    updatedAt: now,
    metadata: { width: W, height: H, fps, backgroundColor: '#000000', workingFormat: 'float32', colorManagement: COLOR_MANAGEMENT },
    media: {},
    timeline: {
      tracks: [track],
      items: [
        patch('grey', '#767676', PATCHES.grey[0]),
        patch('white', '#ffffff', PATCHES.white[0]),
        patch('bright', '#ffffff', PATCHES.bright[0], 3),
        patch('colour', '#d94f3a', PATCHES.colour[0]),
      ],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
}

function clipProject(id, clip, info, now) {
  const fps = info.fps
  const frames = Math.max(1, Math.min(Math.floor(info.duration * fps) - 1, 240))
  return {
    schemaVersion: '2.1',
    id,
    name: path.basename(clip),
    createdAt: now,
    updatedAt: now,
    duration: frames / fps,
    metadata: { width: info.width, height: info.height, fps, backgroundColor: '#000000' },
    media: { clip0: clip },
    timeline: {
      tracks: [track],
      items: [
        {
          id: 'clip',
          type: 'video',
          trackId: track.id,
          from: 0,
          durationInFrames: frames,
          label: 'Clip',
          mediaId: 'clip0',
          sourceWidth: info.width,
          sourceHeight: info.height,
          sourceFps: fps,
          sourceStart: 0,
          sourceEnd: frames,
          sourceDuration: frames,
          embeddedAudioMuted: true,
          volume: -60,
          transform: { x: 0, y: 0, width: info.width, height: info.height, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
}

function seedWorkspace(workspaceDir, doc, clip, info) {
  const now = Date.now()
  const mediaDir = path.join(workspaceDir, 'media', 'clip0')
  fs.mkdirSync(mediaDir, { recursive: true })
  fs.writeFileSync(
    path.join(mediaDir, 'metadata.json'),
    JSON.stringify({
      id: 'clip0',
      storageType: 'path',
      filePath: clip,
      fileName: path.basename(clip),
      fileSize: fs.statSync(clip).size,
      mimeType: 'video/mp4',
      duration: info.duration,
      width: info.width,
      height: info.height,
      fps: info.fps,
      frameRateIsConstant: true,
      createdAt: now,
      updatedAt: now,
    }),
  )
  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify({ version: '1.0', updatedAt: now, projects: [{ id: doc.id, name: doc.name, updatedAt: now }] }),
  )
  const dir = path.join(workspaceDir, 'projects', doc.id)
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(path.join(dir, 'media-links.json'), JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }] }))
  fs.writeFileSync(path.join(dir, 'project.json'), JSON.stringify(doc, null, 2))
}

async function clickElement(cdp, selector) {
  const at = await waitFor(selector, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return null;
      el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
    })()`),
  )
  await cdp.click(at.x, at.y)
  await sleep(300)
}

// Seeks to `frame`, waits for the engine to deliver it and for the presenter to show it, then reads `points`.
async function sampleAt(cdp, frame, points) {
  const delivered = await cdp.evalValue(`(async () => {
    const got = new Promise((resolve) => {
      let unsub = () => {};
      const timer = setTimeout(() => { unsub(); resolve(false); }, 10000);
      unsub = window.editorHost.frames.subscribe((f) => {
        try { f.open().close(); } catch {}
        if (f.n === ${frame}) { clearTimeout(timer); unsub(); resolve(true); }
      });
    });
    window.__m3Seek(${frame === 0 ? 1 : 0});
    await new Promise((r) => setTimeout(r, 150));
    window.__m3Seek(${frame});
    return got;
  })()`)
  await sleep(500)
  const sample = await cdp.evalValue(`window.__m3Sample(${JSON.stringify(points)})`)
  return { delivered, ...sample }
}

// Waits until the program stream reopens with `hdr` as asked (the toggle reopens the engine on a new ring).
async function streamHdr(cdp, hdr) {
  return waitFor(`stream hdr=${hdr}`, async () => {
    const info = await cdp.evalValue('window.editorHost.frames.info()')
    return Boolean(info?.hdr) === hdr ? info : null
  })
}

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const round = (values) => values.map((rgb) => rgb.map((v) => Number(v.toFixed(4))))
const luma709 = ([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b

async function runClip({ cli, env, clip, info, exportFrames, outDir, scratch, synthetic }) {
  const dirs = Object.fromEntries(['user-data', 'workspace', 'cache'].map((d) => [d, path.join(scratch, d)]))
  for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true })
  const doc = clipProject('live-hdr', clip, info, Date.now())
  seedWorkspace(dirs.workspace, doc, clip, info)
  const exportMp4 = path.join(scratch, 'export-pq.mp4')
  const points = synthetic ? Object.values(PATCHES) : GRID
  fs.mkdirSync(outDir, { recursive: true })

  const session = await withElectronSession({
    userDataDir: dirs['user-data'],
    workspaceDir: dirs.workspace,
    cacheDir: dirs.cache,
    outDir,
    run: async (cdp, liveLogPath) => {
      await openProjectFromDashboard(cdp, doc.id)
      await waitForEditorReady(cdp, liveLogPath, 1)
      const viewport = await measurePreviewViewport(cdp)
      const unmanaged = await sampleAt(cdp, PROBE_FRAME, points)
      await cdp.capturePng('viewer-unmanaged.png')

      // Colour management on, from the Settings dialog (found by its icon: the UI language changes its label).
      await clickElement(cdp, 'button:has(> svg.lucide-settings)')
      await clickElement(cdp, '[data-testid="settings-section-colorManagement"]')
      await clickElement(cdp, '[data-testid="color-management-switch"]')
      await waitFor('working space select', () =>
        cdp.evalValue(`Boolean(document.querySelector('[data-testid="color-management-working-space-select"]'))`),
      )
      await sleep(600)
      await cdp.capturePng('settings-color-management.png')
      const settingsPanel = await cdp.evalValue(`(() => {
        const text = (id) => document.querySelector('[data-testid="' + id + '"]')?.textContent?.trim() ?? null;
        return {
          switchOn: document.querySelector('[data-testid="color-management-switch"]')?.getAttribute('aria-checked'),
          workingSpace: text('color-management-working-space-select'),
          view: text('color-management-view-select'),
          hdrView: text('color-management-hdr-view-select'),
        };
      })()`)
      await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
      await sleep(500)
      const raw = await cdp.evalValue('window.editorHost.session.projectJson()')
      const managedSettings = (typeof raw === 'string' ? JSON.parse(raw) : raw).metadata?.colorManagement ?? null

      // Every managed sample is read in the Color workspace, so the viewer keeps one size between the views.
      await clickElement(cdp, '[data-testid="workspace-tab-color"]')
      await sleep(1500)
      const sdr = await sampleAt(cdp, PROBE_FRAME, points)
      await cdp.capturePng('scopes-sdr.png')

      // The HDR view.
      await clickElement(cdp, '[data-testid="hdr-view-toggle"]')
      const hdrInfo = await streamHdr(cdp, true)
      const hdr = await sampleAt(cdp, PROBE_FRAME, points)
      await sleep(1000)
      await cdp.capturePng('viewer-hdr-scopes-hdr.png')
      const toggle = await cdp.evalValue(`(() => {
        const el = document.querySelector('[data-testid="hdr-view-toggle"]');
        return el && { pressed: el.getAttribute('aria-pressed'), headroom: el.getAttribute('data-headroom'),
          tooltip: el.getAttribute('data-tooltip'), label: el.getAttribute('aria-label') };
      })()`)
      const display = await cdp.evalValue(`({
        dynamicRangeHigh: matchMedia('(dynamic-range: high)').matches,
        videoDynamicRangeHigh: matchMedia('(video-dynamic-range: high)').matches,
        devicePixelRatio,
      })`)
      const toggleRect = await cdp.evalValue(`(() => {
        const r = document.querySelector('[data-testid="hdr-view-toggle"]').closest('div').getBoundingClientRect();
        return { x: Math.max(0, r.left - 240), y: Math.max(0, r.top - 12), width: r.width + 480, height: r.height + 24 };
      })()`)
      const toolbarShot = await cdp.send('Page.captureScreenshot', {
        format: 'png',
        clip: { ...toggleRect, scale: 2 },
      })
      fs.writeFileSync(path.join(outDir, 'hdr-toggle.png'), Buffer.from(toolbarShot.data, 'base64'))

      // And back to the SDR view.
      await clickElement(cdp, '[data-testid="hdr-view-toggle"]')
      await streamHdr(cdp, false)
      const back = await sampleAt(cdp, PROBE_FRAME, points)

      let exported = null
      if (exportFrames > 0) {
        exported = await cdp.evalValue(`(async () => {
          const projectJson = await window.editorHost.session.projectJson();
          const jobId = await window.editorHost.export.start({
            projectJson,
            mediaFiles: { clip0: ${JSON.stringify(clip)} },
            outPath: ${JSON.stringify(exportMp4)},
            codec: 'hevc_main10',
            audioCodec: 'none',
            fromFrame: 0,
            toFrame: ${exportFrames},
            overwrite: true,
            hdr: 'pq',
          });
          for (let i = 0; i < 12000; i++) {
            const p = await window.editorHost.export.progress(jobId);
            if (p.status === 'done' || p.status === 'error' || p.status === 'cancelled') return p;
            await new Promise((r) => setTimeout(r, 100));
          }
          throw new Error('export timed out');
        })()`)
      }
      // An ordinary edit after the switch: the clip nudged one pixel right reaches the engine as a document patch,
      // which leaves the engine's colour management as it is. Then saved, closed to the dashboard and opened again.
      const engineDoc = () => cdp.evalValue('window.editorHost.session.projectJson().then((t) => JSON.parse(t))')
      const clipX = (d) => d?.timeline?.items?.find((i) => i.id === 'clip')?.transform?.x
      const xBefore = clipX(await engineDoc())
      await cdp.evalValue(`window.__m3Select(['clip'])`)
      await sleep(300)
      await cdp.keyChord({ key: 'ArrowRight', code: 'ArrowRight', keyCode: 39, modifiers: 8 })
      const edited = await waitFor('the nudge in the engine', async () => {
        const d = await engineDoc()
        return clipX(d) !== xBefore ? d : null
      })
      await cdp.keyChord({
        key: 's',
        code: 'KeyS',
        keyCode: 83,
        modifiers: process.platform === 'darwin' ? 4 : 2,
      })
      const stored = await waitFor('the save on disk', async () => {
        const p = await cdp.evalValue(`window.__DEBUG__.getProject(${JSON.stringify(doc.id)})`)
        return p && clipX(p) === clipX(edited) ? p : null
      })
      const generation = (await cdp.evalValue('window.editorHost.frames.info()')).generation
      await clickElement(cdp, 'button:has(> svg.lucide-arrow-left)')
      await openProjectFromDashboard(cdp, doc.id)
      const reopened = await waitFor(
        'the reopened session',
        async () => {
          const info = await cdp.evalValue('window.editorHost.frames.info()')
          // The editor reopens in the Color workspace it was left in, which shows no timeline items.
          const ready = await cdp.evalValue(`Boolean(document.querySelector('[data-engine-preview]'))`)
          return ready && info?.generation > generation ? engineDoc() : null
        },
        60000,
      )
      const reopenedSample = await sampleAt(cdp, PROBE_FRAME, points)
      const afterEdit = {
        x: [xBefore, clipX(edited), clipX(reopened)],
        editedColorManagement: edited.metadata?.colorManagement ?? null,
        storedColorManagement: stored.metadata?.colorManagement ?? null,
        reopenedColorManagement: reopened.metadata?.colorManagement ?? null,
        reopenedSample,
      }
      return { viewport, unmanaged, settingsPanel, managedSettings, sdr, hdrInfo, hdr, toggle, display, back, exported, afterEdit }
    },
  })

  const r = session.result
  const exportProbe = r.exported?.status === 'done' ? probe(cli, env, exportMp4) : null
  const finite = (sample) => sample?.values?.every((rgb) => rgb.every(Number.isFinite)) === true
  const peak = (sample) => Math.max(...(sample?.values ?? [[0, 0, 0]]).flat())
  const checks = {
    cleanHost:
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.consoleErrors.length === 0 &&
      session.exceptions.length === 0 &&
      session.exitCode === 0,
    viewerDrawn: r.viewport.nonBlackPct >= 1 && r.unmanaged.delivered,
    settingsTurnedColourManagementOn:
      r.settingsPanel.switchOn === 'true' && JSON.stringify(r.managedSettings) === JSON.stringify(COLOR_MANAGEMENT),
    sdrViewDelivered: r.sdr.delivered && r.sdr.extended === false,
    hdrViewOpensAnExtendedRangeRing: r.hdrInfo.hdr === true && r.hdr.delivered && r.hdr.extended === true && finite(r.hdr),
    toggleShowsItsState: r.toggle?.pressed === 'true' && (r.toggle?.headroom === 'high' || r.toggle?.headroom === 'none'),
    sdrViewBackAfterTheToggle:
      r.back.delivered &&
      r.back.extended === false &&
      r.back.values.every((rgb, i) => rgb.every((v, c) => Math.abs(v - r.sdr.values[i][c]) <= 3 / 255)),
    colourManagementChangesThePicture: r.unmanaged.values.some((rgb, i) =>
      rgb.some((v, c) => Math.abs(v - r.sdr.values[i][c]) > 0.02),
    ),
    colourManagementSurvivesAnEdit:
      r.afterEdit.x[1] !== r.afterEdit.x[0] && same(r.afterEdit.editedColorManagement, COLOR_MANAGEMENT),
    colourManagementSurvivesSaveAndReopen:
      r.afterEdit.x[2] === r.afterEdit.x[1] &&
      same(r.afterEdit.storedColorManagement, COLOR_MANAGEMENT) &&
      same(r.afterEdit.reopenedColorManagement, COLOR_MANAGEMENT) &&
      r.afterEdit.reopenedSample.delivered &&
      r.afterEdit.reopenedSample.values.some((rgb, i) => rgb.some((v, c) => Math.abs(v - r.unmanaged.values[i][c]) > 0.02)),
  }
  if (synthetic) {
    const [greySdr, , brightSdr] = r.sdr.values
    const [greyHdr, , brightHdr] = r.hdr.values
    // Mid grey matches between the views by construction (the HDR viewport's SDR white is set from it), within
    // the PQ round trip; the highlight rises above SDR white only in the HDR view.
    checks.midGreyStaysPut = Math.abs(luma709(greyHdr) - luma709(greySdr)) <= 0.04
    checks.highlightsRiseAboveSdrWhite = luma709(brightHdr) > 1.05 && Math.max(...brightSdr) <= 1
  }
  if (exportFrames > 0) {
    checks.exportDone = r.exported?.status === 'done' && r.exported?.summary?.frames === exportFrames
    checks.exportIs10BitPq =
      exportProbe?.raw?.codec === 'hevc' &&
      exportProbe?.raw?.bitDepth === 10 &&
      exportProbe?.tags.color_primaries === 'bt2020' &&
      exportProbe?.tags.color_transfer === 'smpte2084' &&
      exportProbe?.tags.color_space === 'bt2020nc'
  }
  return {
    clip: path.basename(clip),
    clipProbe: info.probe,
    passed: Object.values(checks).every(Boolean),
    checks,
    viewport: r.viewport,
    settingsPanel: r.settingsPanel,
    managedSettings: r.managedSettings,
    toggle: r.toggle,
    display: r.display,
    points,
    samples: {
      unmanaged: round(r.unmanaged.values),
      sdr: round(r.sdr.values),
      hdr: round(r.hdr.values),
      back: round(r.back.values),
    },
    peaks: { sdr: peak(r.sdr), hdr: peak(r.hdr) },
    afterEdit: { ...r.afterEdit, reopenedSample: round(r.afterEdit.reopenedSample.values) },
    export: r.exported && { status: r.exported.status, error: r.exported.error, summary: r.exported.summary, probe: exportProbe },
    host: {
      leaked: session.leaked,
      windowErrors: session.windowErrorsCount,
      consoleErrors: session.consoleErrors,
      exceptions: session.exceptions,
      exitCode: session.exitCode,
      closedReports: session.closedReports,
    },
  }
}

async function main() {
  const { outDir, clips, exportFrames } = parseArgs(process.argv.slice(2))
  assertBuiltArtifacts()
  const cli = findEditorCli()
  if (!cli) throw new Error('no editor CLI build; run `cargo build -p editor-cli` first')
  const env = runtimeEnv(process.env)
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-hdr-'))
  try {
    fs.mkdirSync(outDir, { recursive: true })
    const runs = []
    if (clips.length === 0) {
      const projectFile = path.join(scratch, 'patches.json')
      const synthetic = path.join(scratch, 'patches-pq.mp4')
      fs.writeFileSync(projectFile, JSON.stringify(patchProject(Date.now())))
      execFileSync(cli, ['export', projectFile, '--out', synthetic, '--codec', 'hevc_main10', '--hdr', 'pq', '--audio-codec', 'none'], {
        env,
        stdio: 'inherit',
      })
      runs.push({ clip: synthetic, synthetic: true, name: 'synthetic-pq' })
    } else {
      for (const clip of clips) runs.push({ clip, synthetic: false, name: path.basename(clip, path.extname(clip)).replace(/[^\w.-]+/g, '-') })
    }
    const reports = []
    for (const [i, run] of runs.entries()) {
      const probed = probe(cli, env, run.clip)
      const lib = probed.raw.library ?? {}
      const info = {
        width: lib.width ?? probed.raw.width,
        height: lib.height ?? probed.raw.height,
        fps: lib.fps ?? 30,
        duration: lib.duration ?? probed.raw.durationSeconds,
        probe: { codec: probed.raw.codec, bitDepth: probed.raw.bitDepth, rotationDegrees: probed.raw.rotationDegrees ?? 0, ...probed.tags },
      }
      const runDir = path.join(scratch, `run-${i}`)
      fs.mkdirSync(runDir)
      const report = await runClip({
        cli,
        env,
        clip: run.clip,
        info,
        exportFrames,
        outDir: path.join(outDir, run.name),
        scratch: runDir,
        synthetic: run.synthetic,
      })
      reports.push(report)
      console.log(JSON.stringify({ clip: report.clip, passed: report.passed, checks: report.checks, peaks: report.peaks }, null, 2))
    }
    const passed = reports.every((r) => r.passed)
    fs.writeFileSync(
      path.join(outDir, 'report.json'),
      JSON.stringify({ timestamp: new Date().toISOString(), platform: process.platform, passed, runs: reports }, null, 2),
    )
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
