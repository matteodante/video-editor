#!/usr/bin/env node
// Unified synthetic mathematical oracle + full-frame preview/export/project/UI coherence E2E.
// Usage: node desktop/scripts/e2e-oracle-coherence.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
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
  assertColorExpectations,
  assertWorkspaceTab,
  captureDirectPreviewPng,
  captureLiveViewportPng,
  clickBackToProjects,
  clickButtonByText,
  clickTestId,
  compareFrameParity,
  dispatchOrThrow,
  exportAndExtractFrames,
  findFfmpeg,
  samplePngRegions,
  saveAndWaitRevision,
  seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const PROJECT_ID = 'e2e-oracle-coherence'
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

const QUAD_RGB = {
  tl: [0xe6 / 255, 0x20 / 255, 0x20 / 255],
  tr: [0x20 / 255, 0xc8 / 255, 0x20 / 255],
  bl: [0x20 / 255, 0x40 / 255, 0xe6 / 255],
  br: [0xe6 / 255, 0xd0 / 255, 0x20 / 255],
}
const CYAN_RGB = [0x20 / 255, 0xd0 / 255, 0xe0 / 255]
const BG_BLUE_RGB = [0, 0, 0x80 / 255]
const PURE_RED = [1, 0, 0]
const COMP_GREEN = [0, 0x80 / 255, 0]

function blendSrgb(fg, bg, alpha) {
  return [0, 1, 2].map((i) => fg[i] * alpha + bg[i] * (1 - alpha))
}

function invertSrgb(rgb) {
  return rgb.map((c) => Math.max(0, 1 - c))
}

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-oracle-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function generateSyntheticVideos(scratchDir) {
  const ffmpeg = findFfmpeg()
  if (!ffmpeg) {
    throw new Error('Missing ffmpeg binary required to synthesize deterministic oracle test videos')
  }
  const quadPath = path.join(scratchDir, 'quadrants.mp4')
  const cyanPath = path.join(scratchDir, 'solid-cyan.mp4')

  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f', 'lavfi', '-i', 'color=c=0xe62020:s=320x180:r=30:d=3',
      '-f', 'lavfi', '-i', 'color=c=0x20c820:s=320x180:r=30:d=3',
      '-f', 'lavfi', '-i', 'color=c=0x2040e6:s=320x180:r=30:d=3',
      '-f', 'lavfi', '-i', 'color=c=0xe6d020:s=320x180:r=30:d=3',
      '-filter_complex', '[0:v][1:v]hstack=inputs=2[top];[2:v][3:v]hstack=inputs=2[bot];[top][bot]vstack=inputs=2[v]',
      '-map', '[v]',
      '-c:v', 'libx264',
      '-crf', '10',
      '-pix_fmt', 'yuv420p',
      '-colorspace', 'bt709',
      '-color_primaries', 'bt709',
      '-color_trc', 'bt709',
      quadPath,
    ],
    { stdio: 'pipe' },
  )

  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f', 'lavfi', '-i', 'color=c=0x20d0e0:s=640x360:r=30:d=3',
      '-c:v', 'libx264',
      '-crf', '10',
      '-pix_fmt', 'yuv420p',
      '-colorspace', 'bt709',
      '-color_primaries', 'bt709',
      '-color_trc', 'bt709',
      cyanPath,
    ],
    { stdio: 'pipe' },
  )

  return { quadPath, cyanPath }
}

function buildOracleProject(quadPath, cyanPath) {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Mathematical Oracle Coherence',
    createdAt: now,
    updatedAt: now,
    duration: 4,
    revision: 1,
    metadata: {
      width: 640,
      height: 360,
      fps: 30,
      backgroundColor: '#000080',
    },
    media: {
      quad: quadPath,
      cyan: cyanPath,
    },
    timeline: {
      tracks: [
        { id: 'v-base', name: 'V1 Base', height: 54, locked: false, visible: true, muted: false, solo: false, order: 2, items: [] },
        { id: 'v-overlay', name: 'V2 Overlay', height: 54, locked: false, visible: true, muted: false, solo: false, order: 1, items: [] },
        { id: 'v-comp', name: 'V3 Comp', height: 54, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
      ],
      items: [
        {
          id: 'clip-quad',
          type: 'video',
          trackId: 'v-base',
          from: 0,
          durationInFrames: 60,
          label: 'Quadrants',
          mediaId: 'quad',
          sourceWidth: 640,
          sourceHeight: 360,
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'clip-cyan',
          type: 'video',
          trackId: 'v-base',
          from: 60,
          durationInFrames: 60,
          label: 'Solid Cyan',
          mediaId: 'cyan',
          sourceWidth: 640,
          sourceHeight: 360,
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'mover-red',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-overlay',
          from: 0,
          durationInFrames: 40,
          label: 'Mover Red',
          fillColor: '#ff0000',
          transform: { x: -180, y: 0, width: 160, height: 120, rotation: 0, opacity: 1 },
        },
        {
          id: 'comp-wrap',
          type: 'composition',
          trackId: 'v-comp',
          from: 75,
          durationInFrames: 45,
          label: 'Oracle Comp',
          compositionId: 'comp-oracle',
          compositionWidth: 640,
          compositionHeight: 360,
          sourceStart: 0,
          sourceEnd: 45,
          sourceDuration: 45,
          sourceFps: 30,
          speed: 1,
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
        },
      ],
      transitions: [],
      keyframes: [
        {
          itemId: 'mover-red',
          lanes: [
            {
              property: 'x',
              keyframes: [
                { id: 'kf-x-0', frame: 0, value: -180, easing: 'linear' },
                { id: 'kf-x-15', frame: 15, value: 0, easing: 'linear' },
                { id: 'kf-x-30', frame: 30, value: 180, easing: 'linear' },
              ],
            },
            {
              property: 'opacity',
              keyframes: [
                { id: 'kf-op-0', frame: 0, value: 0.0, easing: 'linear' },
                { id: 'kf-op-15', frame: 15, value: 0.5, easing: 'linear' },
                { id: 'kf-op-30', frame: 30, value: 1.0, easing: 'linear' },
              ],
            },
          ],
          links: [],
          expressions: [],
        },
      ],
      compositions: [
        {
          id: 'comp-oracle',
          name: 'Oracle Comp',
          editorKind: 'composite-2d',
          fps: 30,
          width: 640,
          height: 360,
          durationInFrames: 45,
          backgroundColor: '#008000',
          tracks: [
            { id: 'co-v0', name: 'Background', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
            { id: 'co-v1', name: 'Center Box', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
          ],
          items: [
            {
              id: 'co-bg',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'co-v0',
              from: 0,
              durationInFrames: 45,
              label: 'Green Field',
              fillColor: '#008000',
              transform: { x: 0, y: 0, width: 1200, height: 1200, rotation: 0, opacity: 1 },
            },
            {
              id: 'co-center',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'co-v1',
              from: 0,
              durationInFrames: 45,
              label: 'Center Red',
              fillColor: '#ff0000',
              transform: { x: 0, y: 0, width: 200, height: 200, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [
            {
              itemId: 'co-center',
              lanes: [
                {
                  property: 'opacity',
                  keyframes: [
                    { id: 'co-op-0', frame: 0, value: 1.0, easing: 'linear' },
                    { id: 'co-op-20', frame: 20, value: 0.5, easing: 'linear' },
                    { id: 'co-op-40', frame: 40, value: 1.0, easing: 'linear' },
                  ],
                },
              ],
              links: [],
              expressions: [],
            },
          ],
        },
      ],
    },
  }
}

async function readPropertySlider(cdp, rowLabelPattern) {
  return waitFor(`PropertyRow slider ${rowLabelPattern}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      for (const span of document.querySelectorAll('span')) {
        if (!re.test((span.textContent || '').trim())) continue;
        const row = span.parentElement;
        const slider = row?.querySelector('[role="slider"]');
        if (!slider) continue;
        slider.scrollIntoView({ block: 'center', inline: 'center' });
        const r = slider.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) continue;
        const ariaNow = slider.getAttribute('aria-valuenow');
        const txt = (slider.textContent || '').trim();
        const num = ariaNow !== null ? Number(ariaNow) : Number(txt.replace(/[^0-9.+-]/g, ''));
        return { x: r.left + r.width / 2, y: r.top + r.height / 2, num: Number.isFinite(num) ? num : null };
      }
      return null;
    })()`),
  )
}

async function setPropertySlider(cdp, rowLabelPattern, textValue) {
  const sl = await readPropertySlider(cdp, rowLabelPattern)
  await cdp.click(sl.x, sl.y, 1)
  let opened = await waitFor(
    `inline input ${rowLabelPattern}`,
    () => cdp.evalValue(`Boolean(document.activeElement && document.activeElement.tagName === 'INPUT')`),
    1200,
  ).catch(() => false)
  if (!opened) {
    const again = await readPropertySlider(cdp, rowLabelPattern)
    await cdp.click(again.x, again.y, 2)
    await waitFor(
      `inline input dblclick ${rowLabelPattern}`,
      () => cdp.evalValue(`Boolean(document.activeElement && document.activeElement.tagName === 'INPUT')`),
      4000,
    )
  }
  await cdp.evalValue(`document.activeElement?.select?.()`)
  await cdp.send('Input.insertText', { text: String(textValue) })
  await sleep(60)
  await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
  await sleep(200)
}

async function readPropertyInput(cdp, rowLabelPattern, index = 0) {
  return waitFor(`PropertyRow input ${rowLabelPattern}[${index}]`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      for (const span of document.querySelectorAll('span')) {
        if (!re.test((span.textContent || '').trim())) continue;
        const row = span.parentElement;
        if (!row) continue;
        const inputs = Array.from(row.querySelectorAll('input')).filter((i) => {
          const r = i.getBoundingClientRect();
          return r.width > 0 && r.height > 0;
        });
        const inp = inputs[${index}];
        if (!inp) continue;
        return { value: inp.value, num: Number(String(inp.value).replace(/[^0-9.+-]/g, '')) };
      }
      return null;
    })()`),
  )
}

async function readDopesheetInput(cdp, ariaLabelPattern) {
  return waitFor(`dopesheet input ${ariaLabelPattern}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(ariaLabelPattern)}, 'i');
      const el = Array.from(document.querySelectorAll('input[aria-label]')).find(
        (i) => !i.disabled && re.test(i.getAttribute('aria-label') || ''),
      );
      if (!el) return null;
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      return { value: el.value, num: Number(String(el.value).replace(/[^0-9.+-]/g, '')) };
    })()`),
  )
}

function assertFullFrameClose(metrics, label, limits = {}) {
  const maxMean = limits.maxMean ?? 0.025
  const maxP99 = limits.maxP99 ?? 0.08
  const maxPct10 = limits.maxPct10 ?? 1.5
  const maxAspect = limits.maxAspect ?? 0.03
  const errs = []
  if (metrics.aspectDiff > maxAspect) errs.push(`aspectDiff=${metrics.aspectDiff} > ${maxAspect}`)
  if (metrics.meanAbsDiff > maxMean) errs.push(`meanAbsDiff=${metrics.meanAbsDiff} > ${maxMean}`)
  if (metrics.p99Diff > maxP99) errs.push(`p99Diff=${metrics.p99Diff} > ${maxP99}`)
  if (metrics.pctAbove10 > maxPct10) errs.push(`pctAbove10=${metrics.pctAbove10}% > ${maxPct10}%`)
  if (errs.length > 0) {
    throw new Error(`Full-frame coherence failed [${label}]: ${errs.join(', ')} (${JSON.stringify(metrics)})`)
  }
}

async function assertLiveAndDirectRegions(cdp, expectations, label) {
  await waitFor(`${label}: preview viewport painted`, async () => {
    const vp = await measurePreviewViewport(cdp)
    return vp && vp.width >= 32 && vp.height >= 32 && vp.nonBlackPct >= 20 ? vp : null
  }, 5000)
  await sleep(120)
  const directBuf = await captureDirectPreviewPng(cdp)
  const { pngBuffer: liveBuf, rect } = await captureLiveViewportPng(cdp)
  const directRes = assertColorExpectations(
    await samplePngRegions(cdp, directBuf, expectations),
    expectations,
    `${label} direct-webgpu`,
  )
  const viewportExpectations = expectations.map((e) => {
    if (!e.rgb) return e
    const luma = 0.2126 * e.rgb[0] + 0.7152 * e.rgb[1] + 0.0722 * e.rgb[2]
    return {
      name: e.name,
      u: e.u,
      v: e.v,
      radius: e.radius,
      minLuma: Math.max(0, Number((luma - 0.12).toFixed(4))),
      maxLuma: Math.min(1, Number((luma + 0.12).toFixed(4))),
    }
  })
  const liveRes = assertColorExpectations(
    await samplePngRegions(cdp, liveBuf, viewportExpectations),
    viewportExpectations,
    `${label} live-viewport`,
  )
  return { direct: directRes.regions, live: liveRes.regions, rect }
}

const QUAD_REGIONS = [
  { name: 'tl', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.045 },
  { name: 'tr', u: 0.8, v: 0.2, rgb: QUAD_RGB.tr, tol: 0.045 },
  { name: 'bl', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.045 },
  { name: 'br', u: 0.8, v: 0.8, rgb: QUAD_RGB.br, tol: 0.045 },
]

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  if (!editorCli) {
    throw new Error('Missing editor CLI binary (run `cargo build -p editor-cli` first)')
  }

  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-oracle-'))
  try {
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(cacheDir, { recursive: true })

    const { quadPath, cyanPath } = generateSyntheticVideos(scratchDir)
    seedSimpleWorkspace(workspaceDir, buildOracleProject(quadPath, cyanPath), [
      { id: 'quad', filePath: quadPath, fileName: 'quadrants.mp4', width: 640, height: 360, duration: 3, fps: 30 },
      { id: 'cyan', filePath: cyanPath, fileName: 'solid-cyan.mp4', width: 640, height: 360, duration: 3, fps: 30 },
    ])
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')
    const mediaArgs = [`quad=${quadPath}`, `cyan=${cyanPath}`]

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        await assertWorkspaceTab(cdp, 'edit', 'initial Edit load')
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-oracle': [640, 360] },
        })

        // Phase 1: Keyframe interpolation + exact alpha-blend oracle + Properties UI sync
        await cdp.evalValue(`window.__m3Select?.(['mover-red'])`)
        await clickTestId(cdp, 'clip-tab-transform')
        await sleep(150)

        // f0: opacity=0%, x=-180 -> mover-red is completely invisible, pure quadrants everywhere
        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(280)
        const uiF0 = {
          opacity: (await readPropertySlider(cdp, '^Opacity$')).num,
          posX: (await readPropertyInput(cdp, '^Position$', 0)).num,
        }
        if (Math.abs(uiF0.opacity - 0) > 1 || Math.abs(uiF0.posX - -180) > 1) {
          throw new Error(`UI mismatch at f0: ${JSON.stringify(uiF0)}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(160)
        const parityF0 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 0,
          outDir,
          mediaArgs,
          tag: 'oracle-f0',
          expectedRegions: QUAD_REGIONS,
        })
        assertFullFrameClose(parityF0.fullFrame.directVsOffline, 'oracle-f0 directVsOffline')
        assertFullFrameClose(parityF0.fullFrame.liveVsOffline, 'oracle-f0 liveVsOffline', {
          maxMean: 0.1,
          maxP99: 0.25,
          maxPct10: 60,
        })

        // f15: opacity=50%, x=0 -> red 50% blended over each quadrant near center!
        await cdp.evalValue(`window.__m3Select?.(['mover-red'])`)
        await cdp.evalValue(`window.__m3Seek?.(15)`)
        await sleep(280)
        const uiF15 = {
          opacity: (await readPropertySlider(cdp, '^Opacity$')).num,
          posX: (await readPropertyInput(cdp, '^Position$', 0)).num,
        }
        if (Math.abs(uiF15.opacity - 50) > 1 || Math.abs(uiF15.posX - 0) > 1) {
          throw new Error(`UI mismatch at f15: ${JSON.stringify(uiF15)}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(160)
        // Inside mover-red (x=0, w=160 -> u in [0.375, 0.625], h=120 -> v in [0.333, 0.667]):
        // Sample inside each quadrant overlap (away from the center cross seam):
        const f15Expected = [
          ...QUAD_REGIONS,
          { name: 'blend-tr', u: 0.56, v: 0.42, rgb: blendSrgb(PURE_RED, QUAD_RGB.tr, 0.5), tol: 0.035 },
          { name: 'blend-bl', u: 0.44, v: 0.58, rgb: blendSrgb(PURE_RED, QUAD_RGB.bl, 0.5), tol: 0.035 },
        ]
        const parityF15 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 15,
          outDir,
          mediaArgs,
          tag: 'oracle-f15',
          expectedRegions: f15Expected,
        })
        assertFullFrameClose(parityF15.fullFrame.directVsOffline, 'oracle-f15 directVsOffline')

        // f30: opacity=100%, x=+180 -> mover-red covers u in [0.656, 0.906], v in [0.333, 0.667] with pure red
        await cdp.evalValue(`window.__m3Select?.(['mover-red'])`)
        await cdp.evalValue(`window.__m3Seek?.(30)`)
        await sleep(280)
        const uiF30 = {
          opacity: (await readPropertySlider(cdp, '^Opacity$')).num,
          posX: (await readPropertyInput(cdp, '^Position$', 0)).num,
        }
        if (Math.abs(uiF30.opacity - 100) > 1 || Math.abs(uiF30.posX - 180) > 1) {
          throw new Error(`UI mismatch at f30: ${JSON.stringify(uiF30)}`)
        }
        // Live UI edit ON keyframe at f30: 100% -> 0%, verify preview immediately shows unblended green/yellow!
        await setPropertySlider(cdp, '^Opacity$', '0')
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tr-unblended', u: 0.78, v: 0.42, rgb: QUAD_RGB.tr, tol: 0.045 },
            { name: 'br-unblended', u: 0.78, v: 0.58, rgb: QUAD_RGB.br, tol: 0.045 },
          ],
          'f30 after UI Opacity=0%',
        )
        // Undo -> must snap back to exact PURE RED and UI Opacity=100%
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'mover-pure-red', u: 0.78, v: 0.5, rgb: PURE_RED, tol: 0.035 },
            { name: 'left-still-red-quad', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.045 },
            { name: 'left-still-blue-quad', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.045 },
          ],
          'f30 after Undo Opacity=100%',
        )
        await cdp.evalValue(`window.__m3Select?.(['mover-red'])`)
        const uiF30AfterUndo = (await readPropertySlider(cdp, '^Opacity$')).num
        if (Math.abs(uiF30AfterUndo - 100) > 1) {
          throw new Error(`UI Opacity after Undo expected 100, got ${uiF30AfterUndo}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)

        // Phase 2: Exact Mathematical Effect & Crop Oracle at frame 48 (clip-quad solo)
        await cdp.evalValue(`window.__m3Seek?.(48)`)
        await sleep(280)
        const baseQuadSample = await assertLiveAndDirectRegions(cdp, QUAD_REGIONS, 'f48 baseline')

        // 2a. gpu-invert: exact linear 1 - rgb in all 4 quadrants
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-invert',
          kind: 'gpu-invert',
          params: {},
        })
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl', u: 0.2, v: 0.2, rgb: invertSrgb(QUAD_RGB.tl), tol: 0.04 },
            { name: 'tr', u: 0.8, v: 0.2, rgb: invertSrgb(QUAD_RGB.tr), tol: 0.04 },
            { name: 'bl', u: 0.2, v: 0.8, rgb: invertSrgb(QUAD_RGB.bl), tol: 0.04 },
            { name: 'br', u: 0.8, v: 0.8, rgb: invertSrgb(QUAD_RGB.br), tol: 0.04 },
          ],
          'f48 gpu-invert exact RGB',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(220)
        await assertLiveAndDirectRegions(cdp, QUAD_REGIONS, 'f48 undo gpu-invert')

        // 2b. gpu-mirror (horizontal): TL <-> TR and BL <-> BR swap exact colors
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-mirror',
          kind: 'gpu-mirror',
          params: { horizontal: true, vertical: false },
        })
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl-kept-red', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.05 },
            { name: 'tr-mirrored-from-tl', u: 0.8, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.05 },
            { name: 'bl-kept-blue', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.05 },
            { name: 'br-mirrored-from-bl', u: 0.8, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.05 },
          ],
          'f48 gpu-mirror horizontal exact symmetry',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(220)

        // 2c. gpu-grayscale (amount=1.0): zero chroma in all 4 quadrants + luminance ordering Yellow > Green > Red > Blue
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-gray',
          kind: 'gpu-grayscale',
          params: { amount: 1.0 },
        })
        await sleep(240)
        const grayRes = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl', u: 0.2, v: 0.2, grayscale: true, maxChroma: 0.03 },
            { name: 'tr', u: 0.8, v: 0.2, grayscale: true, maxChroma: 0.03 },
            { name: 'bl', u: 0.2, v: 0.8, grayscale: true, maxChroma: 0.03 },
            { name: 'br', u: 0.8, v: 0.8, grayscale: true, maxChroma: 0.03 },
          ],
          'f48 gpu-grayscale exact neutrality',
        )
        const gl = grayRes.direct
        if (!(gl.br.luma > gl.tr.luma && gl.tr.luma > gl.tl.luma && gl.tl.luma > gl.bl.luma)) {
          throw new Error(
            `Grayscale luma ordering violated: br=${gl.br.luma} tr=${gl.tr.luma} tl=${gl.tl.luma} bl=${gl.bl.luma}`,
          )
        }
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(220)

        // 2d. gpu-brightness (+0.2): all 4 quadrants measurably brighter than baseline
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-bright',
          kind: 'gpu-brightness',
          params: { amount: 0.2 },
        })
        await sleep(240)
        const brightRes = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl', u: 0.2, v: 0.2, minLuma: baseQuadSample.direct.tl.luma + 0.06 },
            { name: 'tr', u: 0.8, v: 0.2, minLuma: baseQuadSample.direct.tr.luma + 0.06 },
            { name: 'bl', u: 0.2, v: 0.8, minLuma: baseQuadSample.direct.bl.luma + 0.06 },
            { name: 'br', u: 0.8, v: 0.8, minLuma: baseQuadSample.direct.br.luma + 0.06 },
          ],
          'f48 gpu-brightness +0.2',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(220)

        // 2e. setCrop (left=0.5): left half reveals exact project background #000080, right half keeps Green & Yellow
        await dispatchOrThrow(cdp, {
          op: 'setCrop',
          item_id: 'clip-quad',
          crop: { left: 0.5, right: 0, top: 0, bottom: 0, softness: 0 },
        })
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl-bg', u: 0.2, v: 0.2, rgb: BG_BLUE_RGB, tol: 0.04 },
            { name: 'bl-bg', u: 0.2, v: 0.8, rgb: BG_BLUE_RGB, tol: 0.04 },
            { name: 'tr-intact', u: 0.8, v: 0.2, rgb: QUAD_RGB.tr, tol: 0.045 },
            { name: 'br-intact', u: 0.8, v: 0.8, rgb: QUAD_RGB.br, tol: 0.045 },
          ],
          'f48 crop left=0.5 reveals background',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(220)
        await assertLiveAndDirectRegions(cdp, QUAD_REGIONS, 'f48 undo crop restores quadrants')

        // Phase 3: Wipe transition geometry oracle (Clip A Quadrants -> Clip B Solid Cyan)
        const trRes = await dispatchOrThrow(cdp, {
          op: 'addTransition',
          transition: {
            id: 'tr-oracle-wipe',
            trackId: 'v-base',
            leftClipId: 'clip-quad',
            rightClipId: 'clip-cyan',
            presentation: 'wipe',
            durationInFrames: 20,
          },
        })
        await saveAndWaitRevision(cdp, projectSavePath, trRes.revision ?? 2, CMD_MOD)
        const wipeMidExpected = [
          { name: 'left-wiped-cyan', u: 0.15, v: 0.25, rgb: CYAN_RGB, tol: 0.055 },
          { name: 'left-wiped-cyan-bot', u: 0.15, v: 0.75, rgb: CYAN_RGB, tol: 0.055 },
          { name: 'right-quad-green', u: 0.85, v: 0.25, rgb: QUAD_RGB.tr, tol: 0.055 },
          { name: 'right-quad-yellow', u: 0.85, v: 0.75, rgb: QUAD_RGB.br, tol: 0.055 },
        ]
        const parityWipeMid = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 60,
          outDir,
          mediaArgs,
          tag: 'oracle-wipe-60',
          expectedRegions: wipeMidExpected,
        })
        assertFullFrameClose(parityWipeMid.fullFrame.directVsOffline, 'oracle-wipe-60 directVsOffline')

        // Phase 4: Motion workspace full-frame parity + Dopesheet/Properties UI sync + Aspect Ratio Swap + Tab Abuse
        const compRect = await waitFor('comp-wrap DOM item', () =>
          cdp.evalValue(`(() => {
            const el = document.querySelector('[data-item-id="comp-wrap"]');
            if (!el) return null;
            el.scrollIntoView({ block: 'center', inline: 'center' });
            const r = el.getBoundingClientRect();
            return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(compRect.x, compRect.y, 2)
        await assertWorkspaceTab(cdp, 'motion', 'double-click comp-wrap into Motion')
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(240)

        // Motion 16:9 at f0: pure Red center, pure Green outer left/right, FULL-FRAME parity against offline comp render
        const motion16x9F0 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          compositionId: 'comp-oracle',
          frame: 0,
          outDir,
          mediaArgs,
          tag: 'motion-16x9-f0',
          expectedRegions: [
            { name: 'center-red', u: 0.5, v: 0.5, rgb: PURE_RED, tol: 0.035 },
            { name: 'left-green', u: 0.12, v: 0.5, rgb: COMP_GREEN, tol: 0.035 },
            { name: 'right-green', u: 0.88, v: 0.5, rgb: COMP_GREEN, tol: 0.035 },
          ],
        })
        assertFullFrameClose(motion16x9F0.fullFrame.directVsOffline, 'motion-16x9-f0 directVsOffline')
        assertFullFrameClose(motion16x9F0.fullFrame.liveVsOffline, 'motion-16x9-f0 liveVsOffline', {
          maxMean: 0.1,
          maxP99: 0.25,
          maxPct10: 60,
        })

        // Motion f20: check Dopesheet AND Properties UI both read Opacity 50% AND live Motion pixels match 50% red-over-green!
        await cdp.evalValue(`window.__m3Select?.(['co-center'])`)
        await sleep(180)
        const expandBtn = await waitFor('Motion layer expand button', () =>
          cdp.evalValue(`(() => {
            const cell = document.querySelector('[data-testid="motion-layer-name-cell-co-center"]') ||
              document.querySelector('[data-testid^="motion-layer-name-cell-"]');
            const btn = cell?.querySelector('button[aria-label*="Expand"], button[aria-label*="expand"], button[aria-label*="Espandi"]');
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(expandBtn.x, expandBtn.y, 1)
        await sleep(220)
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(260)
        const motionDopeOp = (await readDopesheetInput(cdp, 'Opacity')).num
        const motionPropsOp = (await readPropertySlider(cdp, '^Opacity$')).num
        if (Math.abs(motionDopeOp - 0.5) > 0.03 || Math.abs(motionPropsOp - 50) > 1.5) {
          throw new Error(`Motion UI sync mismatch at f20: dopesheet=${motionDopeOp} props=${motionPropsOp}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(180)
        const motion16x9F20 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          compositionId: 'comp-oracle',
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'motion-16x9-f20',
          expectedRegions: [
            { name: 'center-blend', u: 0.5, v: 0.5, rgb: blendSrgb(PURE_RED, COMP_GREEN, 0.5), tol: 0.035 },
            { name: 'left-green', u: 0.12, v: 0.5, rgb: COMP_GREEN, tol: 0.035 },
          ],
        })
        assertFullFrameClose(motion16x9F20.fullFrame.directVsOffline, 'motion-16x9-f20 directVsOffline')

        // Swap Motion to 9:16 portrait (360x640) while Edit stays 16:9 (640x360)
        await clickButtonByText(cdp, '^Swap$', 'Motion Swap 640x360 -> 360x640')
        await waitFor('comp-oracle swapped to 360x640', async () => {
          try {
            await verifyProjectCoherence(cdp, null, {
              metaWidth: 640,
              metaHeight: 360,
              compositionSizes: { 'comp-oracle': [360, 640] },
            })
            return true
          } catch {
            return null
          }
        })
        const motion9x16F0 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          compositionId: 'comp-oracle',
          frame: 0,
          outDir,
          mediaArgs,
          tag: 'motion-9x16-f0',
          expectedRegions: [
            { name: 'center-red', u: 0.5, v: 0.5, rgb: PURE_RED, tol: 0.035 },
            { name: 'top-green', u: 0.5, v: 0.1, rgb: COMP_GREEN, tol: 0.035 },
            { name: 'bot-green', u: 0.5, v: 0.9, rgb: COMP_GREEN, tol: 0.035 },
          ],
        })
        if (motion9x16F0.viewportRect.height <= motion9x16F0.viewportRect.width) {
          throw new Error(`Motion 9:16 viewport not portrait: ${JSON.stringify(motion9x16F0.viewportRect)}`)
        }
        assertFullFrameClose(motion9x16F0.fullFrame.directVsOffline, 'motion-9x16-f0 directVsOffline')
        assertFullFrameClose(motion9x16F0.fullFrame.liveVsOffline, 'motion-9x16-f0 liveVsOffline', {
          maxMean: 0.1,
          maxP99: 0.25,
          maxPct10: 60,
        })

        // Workspace Tab Chaos while Motion=9:16 and Edit=16:9: verify EVERY tab shows the RIGHT aspect & exact pixels!
        await clickTestId(cdp, 'workspace-tab-edit')
        await assertWorkspaceTab(cdp, 'edit', 'tab switch Motion(9:16) -> Edit(16:9)')
        await cdp.evalValue(`window.__m3Seek?.(30)`)
        await sleep(280)
        const editDuringSplitAspect = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'mover-pure-red', u: 0.78, v: 0.5, rgb: PURE_RED, tol: 0.035 },
            { name: 'tl-quad', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.045 },
          ],
          'Edit 16:9 while Motion is 9:16',
        )
        if (editDuringSplitAspect.rect.width <= editDuringSplitAspect.rect.height) {
          throw new Error(`Edit viewport leaked portrait aspect: ${JSON.stringify(editDuringSplitAspect.rect)}`)
        }

        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'Alt+2 to Color')
        await sleep(280)
        const colorDuringSplitAspect = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'mover-pure-red', u: 0.78, v: 0.5, rgb: PURE_RED, tol: 0.035 },
            { name: 'tl-quad', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.045 },
          ],
          'Color 16:9 while Motion is 9:16',
        )
        if (colorDuringSplitAspect.rect.width <= colorDuringSplitAspect.rect.height) {
          throw new Error(`Color viewport leaked portrait aspect: ${JSON.stringify(colorDuringSplitAspect.rect)}`)
        }

        await cdp.keyChord({ key: '4', code: 'Digit4', keyCode: 52, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'audio', 'Alt+4 to Audio')
        await sleep(160)

        await cdp.keyChord({ key: '3', code: 'Digit3', keyCode: 51, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'motion', 'Alt+3 back to Motion(9:16)')
        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(280)
        const motionBackPortrait = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'center-red', u: 0.5, v: 0.5, rgb: PURE_RED, tol: 0.035 },
            { name: 'top-green', u: 0.5, v: 0.1, rgb: COMP_GREEN, tol: 0.035 },
          ],
          'Motion 9:16 after Edit->Color->Audio->Motion chaos',
        )
        if (motionBackPortrait.rect.height <= motionBackPortrait.rect.width) {
          throw new Error(`Motion lost 9:16 portrait after tab chaos: ${JSON.stringify(motionBackPortrait.rect)}`)
        }

        // Match Project back to 640x360 and return to Edit
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(140)
        await clickButtonByText(cdp, '^Match Project$', 'Motion Match Project -> 640x360')
        await waitFor('comp-oracle matched back to 640x360', async () => {
          try {
            await verifyProjectCoherence(cdp, null, {
              metaWidth: 640,
              metaHeight: 360,
              compositionSizes: { 'comp-oracle': [640, 360] },
            })
            return true
          } catch {
            return null
          }
        })
        await clickTestId(cdp, 'motion-in-main-badge')
        await assertWorkspaceTab(cdp, 'edit', 'Reveal in Main back to Edit')

        // Phase 5: Mid-playback abuse (quality switch + aspect swap + J/K/L shuttle)
        await cdp.evalValue(`window.__m3Select?.([])`)
        await cdp.evalValue(`window.__m3Seek?.(5)`)
        await sleep(120)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        for (const q of [0.5, 0.25, 1]) {
          await sleep(140)
          await cdp.evalValue(`window.__m3SetQuality?.(${q})`)
        }
        await clickButtonByText(cdp, '^Swap$', 'Mid-play Edit Swap -> 360x640')
        await sleep(220)
        await clickButtonByText(cdp, '^Swap$', 'Mid-play Edit Swap -> 640x360')
        await sleep(180)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(200)
        await cdp.keyChord({ key: 'l', code: 'KeyL', keyCode: 76 })
        await sleep(200)
        await cdp.keyChord({ key: 'j', code: 'KeyJ', keyCode: 74 })
        await sleep(200)
        await cdp.keyChord({ key: 'k', code: 'KeyK', keyCode: 75 })
        await sleep(180)

        // Final Save -> Full H.264 MP4 Export -> 4-Way Full-Frame + Mathematical Oracle Coherence!
        const finalRev = await cdp.evalValue(`window.editorHost.session.revision()`)
        await saveAndWaitRevision(cdp, projectSavePath, finalRev, CMD_MOD)
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-oracle': [640, 360] },
        })

        const checkFrames = [0, 15, 30, 60, 85]
        const { framePngs } = exportAndExtractFrames({
          editorCli,
          projectSavePath,
          mediaArgs,
          fromFrame: 0,
          toFrame: 92,
          framesToExtract: checkFrames,
          outDir,
          tag: 'oracle-export',
        })

        const expectedByFrame = {
          0: QUAD_REGIONS,
          15: f15Expected,
          30: [
            { name: 'mover-pure-red', u: 0.78, v: 0.5, rgb: PURE_RED, tol: 0.05 },
            { name: 'tl-quad', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.05 },
            { name: 'bl-quad', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.05 },
          ],
          60: wipeMidExpected,
          // Frame 85 = 10 frames into comp-wrap (from=75): comp-oracle frame 10 -> opacity=0.75 red over green!
          85: [
            { name: 'comp-center-blend', u: 0.5, v: 0.5, rgb: blendSrgb(PURE_RED, COMP_GREEN, 0.75), tol: 0.04 },
            { name: 'comp-left-green', u: 0.12, v: 0.5, rgb: COMP_GREEN, tol: 0.05 },
            { name: 'comp-right-green', u: 0.88, v: 0.5, rgb: COMP_GREEN, tol: 0.05 },
          ],
        }

        const fourWayResults = {}
        for (const frame of checkFrames) {
          const res = await compareFrameParity({
            cdp,
            editorCli,
            projectSavePath,
            frame,
            outDir,
            mediaArgs,
            tag: `final-f${frame}`,
            expectedRegions: expectedByFrame[frame],
            exportedFramePng: framePngs[frame],
          })
          assertFullFrameClose(res.fullFrame.directVsOffline, `final-f${frame} directVsOffline`)
          assertFullFrameClose(res.fullFrame.liveVsOffline, `final-f${frame} liveVsOffline`, {
            maxMean: 0.1,
            maxP99: 0.25,
            maxPct10: 60,
          })
          assertFullFrameClose(res.fullFrame.exportVsOffline, `final-f${frame} exportVsOffline`, {
            maxMean: 0.035,
            maxP99: 0.12,
            maxPct10: 2.5,
          })
          assertFullFrameClose(res.fullFrame.exportVsDirect, `final-f${frame} exportVsDirect`, {
            maxMean: 0.035,
            maxP99: 0.12,
            maxPct10: 2.5,
          })
          fourWayResults[`f${frame}`] = {
            directVsOffline: res.fullFrame.directVsOffline,
            liveVsOffline: res.fullFrame.liveVsOffline,
            exportVsOffline: res.fullFrame.exportVsOffline,
            exportVsDirect: res.fullFrame.exportVsDirect,
          }
        }

        // Reload from disk -> re-verify Project + UI + Live Preview + Export coherence!
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, finalRev)
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-oracle': [640, 360] },
        })
        await cdp.evalValue(`window.__m3Select?.(['mover-red'])`)
        await cdp.evalValue(`window.__m3Seek?.(15)`)
        await sleep(240)
        const reloadedUiF15 = {
          opacity: (await readPropertySlider(cdp, '^Opacity$')).num,
          posX: (await readPropertyInput(cdp, '^Position$', 0)).num,
        }
        if (Math.abs(reloadedUiF15.opacity - 50) > 1 || Math.abs(reloadedUiF15.posX - 0) > 1) {
          throw new Error(`Post-reload UI mismatch at f15: ${JSON.stringify(reloadedUiF15)}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)
        const postReloadF85 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 85,
          outDir,
          mediaArgs,
          tag: 'post-reload-f85',
          expectedRegions: expectedByFrame[85],
          exportedFramePng: framePngs[85],
        })
        assertFullFrameClose(postReloadF85.fullFrame.directVsOffline, 'post-reload-f85 directVsOffline')
        assertFullFrameClose(postReloadF85.fullFrame.exportVsDirect, 'post-reload-f85 exportVsDirect', {
          maxMean: 0.035,
          maxP99: 0.12,
          maxPct10: 2.5,
        })

        return {
          uiF0,
          uiF15,
          uiF30,
          reloadedUiF15,
          brightLumaDeltaTL: Number((brightRes.direct.tl.luma - baseQuadSample.direct.tl.luma).toFixed(4)),
          motion16x9F0: motion16x9F0.fullFrame.directVsOffline,
          motion16x9F20: motion16x9F20.fullFrame.directVsOffline,
          motion9x16F0: motion9x16F0.fullFrame.directVsOffline,
          fourWayResults,
          postReloadF85: postReloadF85.fullFrame.directVsOffline,
        }
      },
    })

    const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')
    const events = readLiveLogEvents(liveLogPath)
    const commandErrors = events.filter((e) => e.ev === 'command.error')
    const producerFails = events.filter((e) => e.ev === 'producer_fail')

    const cleanHost =
      session.exitCode === 0 &&
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.exceptions.length === 0 &&
      commandErrors.length === 0 &&
      producerFails.length === 0

    const summary = {
      passed: Boolean(cleanHost),
      cleanHost,
      commandErrorCount: commandErrors.length,
      producerFailCount: producerFails.length,
      leaked: session.leaked,
      exitCode: session.exitCode,
      ...session.result,
    }
    fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2))
    console.log(JSON.stringify(summary, null, 2))
    if (!summary.passed) {
      if (commandErrors.length > 0) console.error('commandErrors:', commandErrors)
      if (producerFails.length > 0) console.error('producerFails:', producerFails)
      process.exitCode = 1
    }
  } catch (err) {
    const liveLogPath = path.join(scratchDir, 'user-data', 'logs', 'live.jsonl')
    if (fs.existsSync(liveLogPath)) {
      fs.copyFileSync(liveLogPath, path.join(outDir, 'live.jsonl'))
      console.error('--- live.jsonl tail ---\n' + fs.readFileSync(liveLogPath, 'utf8').slice(-4000))
    }
    throw err
  } finally {
    fs.rmSync(scratchDir, { recursive: true, force: true })
  }
}

await main()
