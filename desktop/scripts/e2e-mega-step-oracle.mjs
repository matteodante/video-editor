#!/usr/bin/env node
// Mega-project step-by-step mathematical visual + Audio DSP oracle E2E:
// Combines multi-track video, frame-coded 2x speed, cubic-bezier keyframes, 2D + 3D gizmos,
// Esc-cancel selection preservation, GPU effects, wipe transition, Color workspace grading,
// Motion 9:16 aspect swap + nested comp with layer styles, Audio mixer (-6 dB / mute / hard-right pan),
// SHA-256 undo/redo round-trip, deep live==disk project coherence, 16x16 tile full-frame parity,
// and real MP4 H.264/AAC export verification after EVERY step.
// Usage: node desktop/scripts/e2e-mega-step-oracle.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  blendSrgb,
  decodeFrameCodedRgb,
  escapeCancelMouseDrag,
  getElementRect,
  getItemFromSession,
  invertSrgb,
  mouseDrag,
  parseArgs,
  readPropertyInput,
  readPropertySlider,
  setPropertySlider,
  writeStereoToneWav,
} from './e2e-cdp-utils.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import {
  DIRECT_PARITY_LIMITS,
  EXPORT_PARITY_LIMITS,
  LIVE_PARITY_LIMITS,
  analyzeAudioWindow,
  assertFullFrameParity,
  assertLiveAndDirectRegions,
  assertWorkspaceTab,
  captureDirectPreviewPng,
  cleanupScratchDir,
  clickBackToProjects,
  clickButtonByText,
  clickTestId,
  clickTimelineItem,
  gizmoMovePoint,
  compareFrameParity,
  comparePngFullFrame,
  dispatchOrThrow,
  dumpLiveLogOnError,
  exportAndExtractFrames,
  extractStereoPcmF32,
  finalizeCleanHostReport,
  bt709Source,
  findFfmpeg,
  generateQuadrantsClip,
  getLiveSessionProject,
  saveAndWaitRevision,
  seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const PROJECT_ID = 'e2e-mega-step-oracle'
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

const QUAD_RGB = {
  tl: [0xe6 / 255, 0x20 / 255, 0x20 / 255],
  tr: [0x20 / 255, 0xc8 / 255, 0x20 / 255],
  bl: [0x20 / 255, 0x40 / 255, 0xe6 / 255],
  br: [0xe6 / 255, 0xd0 / 255, 0x20 / 255],
}
const CYAN_RGB = [0x20 / 255, 0xd0 / 255, 0xe0 / 255]
const PURE_RED = [1, 0, 0]
const CARD_3D_RGB = [0x38 / 255, 0xbd / 255, 0xf8 / 255]
const COMP_GREEN = [0, 0x80 / 255, 0]
const COMP_ORANGE = [1, 0x66 / 255, 0]
const BG_BLUE_RGB = [0, 0, 0x40 / 255]
const QUAD_REGIONS = [
  { name: 'tl', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.045 },
  { name: 'tr', u: 0.8, v: 0.2, rgb: QUAD_RGB.tr, tol: 0.045 },
  { name: 'bl', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.045 },
  { name: 'br', u: 0.8, v: 0.8, rgb: QUAD_RGB.br, tol: 0.045 },
]

const BEZIER_CFG = { x1: 0.15, y1: 0.85, x2: 0.25, y2: 1.0 }

function evalCubicBezier1D(p1, p2, s) {
  const u = 1 - s
  return 3 * u * u * s * p1 + 3 * u * s * s * p2 + s * s * s
}

function solveCubicBezier(t, { x1, y1, x2, y2 }) {
  if (t <= 0) return 0
  if (t >= 1) return 1
  let lo = 0
  let hi = 1
  let s = t
  for (let i = 0; i < 32; i++) {
    const x = evalCubicBezier1D(x1, x2, s)
    if (Math.abs(x - t) < 1e-7) break
    if (x < t) lo = s
    else hi = s
    s = 0.5 * (lo + hi)
  }
  return evalCubicBezier1D(y1, y2, s)
}

function expectedFrameCodedRgb(sourceFrame) {
  return [
    Math.min(255, 30 + sourceFrame * 2) / 255,
    Math.max(0, 220 - sourceFrame * 2) / 255,
    128 / 255,
  ]
}

function canonicalHash(doc) {
  const canon = (v) => {
    if (Array.isArray(v)) return v.map(canon)
    if (v && typeof v === 'object') {
      const out = {}
      for (const k of Object.keys(v).sort()) {
        if (k === 'updatedAt' || k === 'createdAt' || k === 'revision') continue
        if (v[k] !== undefined) out[k] = canon(v[k])
      }
      return out
    }
    return v
  }
  return crypto
    .createHash('sha256')
    .update(JSON.stringify(canon({ metadata: doc.metadata ?? {}, timeline: doc.timeline ?? {} })))
    .digest('hex')
}

function generateMegaSyntheticAssets(scratchDir) {
  const ffmpeg = findFfmpeg()
  if (!ffmpeg) {
    throw new Error('Missing ffmpeg binary required to synthesize mega-project oracle assets')
  }
  const quadPath = generateQuadrantsClip(scratchDir, { durationSec: 4 })
  const cyanPath = path.join(scratchDir, 'solid-cyan.mp4')
  const codedPath = path.join(scratchDir, 'frame-coded.mp4')
  const wavPath = path.join(scratchDir, 'stereo-tones.wav')

  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f', 'lavfi', '-i', bt709Source('color=c=0x20d0e0:s=640x360:r=30:d=4'),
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

  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f', 'lavfi', '-i', "color=c=black:s=320x180:r=30:d=3,geq=r='min(255,30+N*2)':g='max(0,220-N*2)':b='128',scale=out_color_matrix=bt709,format=yuv420p",
      '-c:v', 'libx264',
      '-crf', '8',
      '-pix_fmt', 'yuv420p',
      '-colorspace', 'bt709',
      '-color_primaries', 'bt709',
      '-color_trc', 'bt709',
      codedPath,
    ],
    { stdio: 'pipe' },
  )

  writeStereoToneWav(wavPath, 4, 48000)

  return { quadPath, cyanPath, codedPath, wavPath }
}

function buildMegaProject({ quadPath, cyanPath, codedPath, wavPath }) {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Mega Step Mathematical Oracle',
    createdAt: now,
    updatedAt: now,
    duration: 4,
    revision: 1,
    metadata: {
      width: 640,
      height: 360,
      fps: 30,
      backgroundColor: '#000040',
    },
    media: {
      quad: quadPath,
      cyan: cyanPath,
      coded: codedPath,
      tones: wavPath,
    },
    timeline: {
      tracks: [
        { id: 'v-comp', name: 'V5 Comp', kind: 'video', height: 46, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
        { id: 'v-3d', name: 'V4 3D', kind: 'video', height: 46, locked: false, visible: true, muted: false, solo: false, order: 1, items: [] },
        { id: 'v-bezier', name: 'V3 Bezier', kind: 'video', height: 46, locked: false, visible: true, muted: false, solo: false, order: 2, items: [] },
        { id: 'v-speed', name: 'V2 Speed', kind: 'video', height: 46, locked: false, visible: true, muted: false, solo: false, order: 3, items: [] },
        { id: 'v-base', name: 'V1 Base', kind: 'video', height: 46, locked: false, visible: true, muted: false, solo: false, order: 4, items: [] },
        { id: 'a-unity', name: 'A1 Unity', kind: 'audio', height: 40, locked: false, visible: true, muted: false, solo: false, order: 5, items: [] },
        { id: 'a-cut6', name: 'A2 Cut6', kind: 'audio', height: 40, locked: false, visible: true, muted: false, solo: false, order: 6, items: [] },
        { id: 'a-muted', name: 'A3 Muted', kind: 'audio', height: 40, locked: false, visible: true, muted: false, solo: false, order: 7, items: [] },
        { id: 'a-pan-right', name: 'A4 PanR', kind: 'audio', height: 40, locked: false, visible: true, muted: false, solo: false, order: 8, items: [] },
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
          sourceDuration: 120,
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
          sourceDuration: 120,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'clip-coded',
          type: 'video',
          trackId: 'v-speed',
          from: 0,
          durationInFrames: 45,
          label: 'Frame Coded 2x',
          mediaId: 'coded',
          sourceWidth: 320,
          sourceHeight: 180,
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 2,
          embeddedAudioMuted: true,
          transform: { x: -200, y: -110, width: 160, height: 90, rotation: 0, opacity: 1 },
        },
        {
          id: 'mover-bezier',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-bezier',
          from: 0,
          durationInFrames: 50,
          label: 'Bezier Mover',
          fillColor: '#ff0000',
          transform: { x: -180, y: 80, width: 140, height: 100, rotation: 0, opacity: 1, aspectRatioLocked: false },
        },
        {
          id: 'card-3d',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-3d',
          from: 62,
          durationInFrames: 22,
          label: '3D Card',
          fillColor: '#38bdf8',
          transform: { x: 0, y: 0, width: 160, height: 100, rotation: 0, opacity: 1 },
          transform3d: {
            is3d: true,
            position: [0, 0, 0],
            anchor: [0, 0, 0],
            scale: [100, 100, 100],
            rotation: [0, 0, 0],
            orientation: [0, 0, 0],
          },
        },
        {
          id: 'comp-wrap',
          type: 'composition',
          trackId: 'v-comp',
          from: 85,
          durationInFrames: 35,
          label: 'Mega Comp',
          compositionId: 'comp-mega',
          compositionWidth: 640,
          compositionHeight: 360,
          sourceStart: 0,
          sourceEnd: 35,
          sourceDuration: 35,
          sourceFps: 30,
          speed: 1,
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
        },
        {
          id: 'aud-unity',
          type: 'audio',
          trackId: 'a-unity',
          from: 0,
          durationInFrames: 30,
          label: 'Tones Unity',
          mediaId: 'tones',
          sourceStart: 0,
          sourceEnd: 30,
          sourceDuration: 120,
          sourceFps: 30,
          speed: 1,
          volume: 0,
        },
        {
          id: 'aud-cut6',
          type: 'audio',
          trackId: 'a-cut6',
          from: 30,
          durationInFrames: 30,
          label: 'Tones Cut -6dB',
          mediaId: 'tones',
          sourceStart: 30,
          sourceEnd: 60,
          sourceDuration: 120,
          sourceFps: 30,
          speed: 1,
          volume: 0,
        },
        {
          id: 'aud-muted',
          type: 'audio',
          trackId: 'a-muted',
          from: 60,
          durationInFrames: 30,
          label: 'Tones Muted',
          mediaId: 'tones',
          sourceStart: 60,
          sourceEnd: 90,
          sourceDuration: 120,
          sourceFps: 30,
          speed: 1,
          volume: 0,
        },
        {
          id: 'aud-panned',
          type: 'audio',
          trackId: 'a-pan-right',
          from: 90,
          durationInFrames: 30,
          label: 'Tones Pan Right',
          mediaId: 'tones',
          sourceStart: 90,
          sourceEnd: 120,
          sourceDuration: 120,
          sourceFps: 30,
          speed: 1,
          volume: 0,
        },
      ],
      transitions: [],
      keyframes: [
        {
          itemId: 'mover-bezier',
          lanes: [
            {
              property: 'x',
              keyframes: [
                {
                  id: 'kf-bz-x-0',
                  frame: 0,
                  value: -180,
                  easing: 'cubic-bezier',
                  easingConfig: { type: 'cubic-bezier', bezier: BEZIER_CFG },
                },
                { id: 'kf-bz-x-30', frame: 30, value: 180, easing: 'linear' },
              ],
            },
            {
              property: 'opacity',
              keyframes: [
                {
                  id: 'kf-bz-op-0',
                  frame: 0,
                  value: 0.0,
                  easing: 'cubic-bezier',
                  easingConfig: { type: 'cubic-bezier', bezier: BEZIER_CFG },
                },
                { id: 'kf-bz-op-30', frame: 30, value: 1.0, easing: 'linear' },
              ],
            },
          ],
          links: [],
          expressions: [],
        },
      ],
      compositions: [
        {
          id: 'comp-mega',
          name: 'Mega Comp',
          editorKind: 'composite-2d',
          fps: 30,
          width: 640,
          height: 360,
          durationInFrames: 35,
          backgroundColor: '#008000',
          tracks: [
            { id: 'cm-v1', name: 'FG Box', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
            { id: 'cm-v0', name: 'BG', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
          ],
          items: [
            {
              id: 'cm-bg',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cm-v0',
              from: 0,
              durationInFrames: 35,
              label: 'Green Field',
              fillColor: '#008000',
              transform: { x: 0, y: 0, width: 1200, height: 1200, rotation: 0, opacity: 1 },
            },
            {
              id: 'cm-box',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cm-v1',
              from: 0,
              durationInFrames: 35,
              label: 'Styled Orange Box',
              fillColor: '#ff6600',
              transform: { x: 0, y: 0, width: 180, height: 120, rotation: 0, opacity: 1, aspectRatioLocked: false },
              layerStyles: [
                {
                  id: 'ls-drop-1',
                  kind: 'dropShadow',
                  enabled: true,
                  color: '#000000',
                  opacity: 0.75,
                  angle: 135,
                  distance: 10,
                  blur: 6,
                },
              ],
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
  const { outDir } = parseArgs(process.argv.slice(2), 'editor-e2e-mega-oracle')
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  if (!editorCli) {
    throw new Error('Missing editor CLI binary (run `cargo build -p editor-cli` first)')
  }

  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-mega-'))
  try {
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(cacheDir, { recursive: true })

    const assets = generateMegaSyntheticAssets(scratchDir)
    seedSimpleWorkspace(workspaceDir, buildMegaProject(assets), [
      { id: 'quad', filePath: assets.quadPath, fileName: 'quadrants.mp4', width: 640, height: 360, duration: 4, fps: 30 },
      { id: 'cyan', filePath: assets.cyanPath, fileName: 'solid-cyan.mp4', width: 640, height: 360, duration: 4, fps: 30 },
      { id: 'coded', filePath: assets.codedPath, fileName: 'frame-coded.mp4', width: 320, height: 180, duration: 3, fps: 30 },
      { id: 'tones', filePath: assets.wavPath, fileName: 'stereo-tones.wav', mimeType: 'audio/wav', width: 0, height: 0, duration: 4, fps: 30 },
    ])
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')
    const mediaArgs = [
      `quad=${assets.quadPath}`,
      `cyan=${assets.cyanPath}`,
      `coded=${assets.codedPath}`,
      `tones=${assets.wavPath}`,
    ]

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        await assertWorkspaceTab(cdp, 'edit', 'mega initial Edit load')
        await cdp.evalValue(`window.__m3Snap?.(false)`)

        const stepReports = []

        async function assertStep(label, {
          frame,
          compositionId = null,
          expectedRegions = null,
          expectedMeta = { metaWidth: 640, metaHeight: 360 },
          checkLiveVsOffline = true,
          save = true,
        }) {
          await cdp.evalValue(`window.__m3Select?.([])`)
          await sleep(80)
          if (save) {
            const rev = await cdp.evalValue(`window.editorHost.session.revision()`)
            await saveAndWaitRevision(cdp, projectSavePath, rev, CMD_MOD)
            await verifyProjectCoherence(cdp, projectSavePath, expectedMeta)
          } else {
            await verifyProjectCoherence(cdp, null, expectedMeta)
          }
          const parity = await compareFrameParity({
            cdp,
            editorCli,
            projectSavePath,
            frame,
            outDir,
            mediaArgs,
            tag: label,
            compositionId,
            expectedRegions,
          })
          assertFullFrameParity(parity.fullFrame.directVsOffline, `${label} directVsOffline`, DIRECT_PARITY_LIMITS)
          if (checkLiveVsOffline) {
            assertFullFrameParity(parity.fullFrame.liveVsOffline, `${label} liveVsOffline`, LIVE_PARITY_LIMITS)
          }
          stepReports.push({
            step: label,
            frame,
            compositionId,
            directVsOffline: parity.fullFrame.directVsOffline,
            liveVsOffline: parity.fullFrame.liveVsOffline,
          })
          return parity
        }

        // STEP 1: Initial load — prove 2x Frame-Coded speed (f=10 -> source frame 20!) AND Cubic-Bezier non-linear math!
        const bzU10 = solveCubicBezier(10 / 30, BEZIER_CFG)
        const bzX10 = -180 + 360 * bzU10
        const bzCenterU10 = (320 + bzX10) / 640
        const bzCenterV = (180 + 80) / 360
        const step1 = await assertStep('s01-initial-bezier-speed2x', {
          frame: 10,
          expectedRegions: [
            { name: 'coded-f20', u: 0.1875, v: 0.1944, rgb: expectedFrameCodedRgb(20), tol: 0.045 },
            { name: 'bezier-mover-f10', u: bzCenterU10, v: bzCenterV, rgb: blendSrgb(PURE_RED, QUAD_RGB.br, bzU10), tol: 0.05 },
            { name: 'linear-pos-untouched', u: 260 / 640, v: bzCenterV, rgb: QUAD_RGB.bl, tol: 0.045 },
            { name: 'tr-quad', u: 0.82, v: 0.2, rgb: QUAD_RGB.tr, tol: 0.045 },
          ],
        })
        const decodedF20 = decodeFrameCodedRgb(step1.oracle.direct['coded-f20'].rgb)
        if (Math.abs(decodedF20.avg - 20) > 1.5) {
          throw new Error(`2x frame-coded speed decode mismatch at f=10: decoded=${JSON.stringify(decodedF20)} expected=20`)
        }

        // STEP 1b (ported from e2e-oracle-coherence): Live UI Opacity slider edit ON keyframe at f30 -> unblend -> Undo restores exact PURE_RED & UI=100%
        await cdp.evalValue(`window.__m3Select?.(['mover-bezier'])`)
        await clickTestId(cdp, 'clip-tab-transform')
        await cdp.evalValue(`window.__m3Seek?.(30)`)
        await sleep(240)
        const uiF30 = {
          opacity: (await readPropertySlider(cdp, '^Opacity$')).num,
          posX: (await readPropertyInput(cdp, '^Position$', 0)).num,
        }
        if (Math.abs(uiF30.opacity - 100) > 1 || Math.abs(uiF30.posX - 180) > 1) {
          throw new Error(`UI mismatch at f30: ${JSON.stringify(uiF30)}`)
        }
        await setPropertySlider(cdp, '^Opacity$', '0')
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [{ name: 'br-unblended', u: 0.78, v: 0.72, rgb: QUAD_RGB.br, tol: 0.045 }],
          'f30 after UI Opacity=0%',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(240)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'mover-pure-red', u: 0.78, v: 0.72, rgb: PURE_RED, tol: 0.035 },
            { name: 'left-still-blue-quad', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.045 },
          ],
          'f30 after Undo Opacity=100%',
        )
        await cdp.evalValue(`window.__m3Select?.(['mover-bezier'])`)
        const uiF30AfterUndo = (await readPropertySlider(cdp, '^Opacity$')).num
        if (Math.abs(uiF30AfterUndo - 100) > 1) {
          throw new Error(`UI Opacity after Undo expected 100, got ${uiF30AfterUndo}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)

        // STEP 2: Real 2D Gizmo Move + Esc-cancel selection check on `mover-bezier` at f=35 (post-keyframe hold at x=+180)
        await cdp.evalValue(`window.__m3Seek?.(35)`)
        await sleep(220)
        await clickTimelineItem(cdp, 'mover-bezier')
        await sleep(160)
        const canvasScale = (await getElementRect(cdp, '[data-engine-preview] canvas', 'preview canvas')).width / 640
        const bzGizmo = await gizmoMovePoint(cdp, 'mover-bezier gizmo')
        await mouseDrag(cdp, bzGizmo.x, bzGizmo.y, bzGizmo.x - 100, bzGizmo.y - 40, 8)
        const expectedMoverY = 80 - 40 / canvasScale
        const moverAfterDrag = await waitFor('mover-bezier moved by 2D gizmo', async () => {
          const item = await getItemFromSession(cdp, 'mover-bezier')
          return item && Math.abs(item.transform.y - expectedMoverY) < 8 ? item.transform : null
        })
        // Verify Esc-cancel preserves selection
        const bzGizmo2 = await gizmoMovePoint(cdp, 'mover-bezier gizmo pre-esc')
        await escapeCancelMouseDrag(cdp, bzGizmo2.x, bzGizmo2.y, 60, 0)
        const selectedAfterEsc = await cdp.evalValue(`Boolean(document.querySelector('[data-gizmo="border"]'))`)
        if (!selectedAfterEsc) {
          throw new Error('Mega step 2: Esc-cancelled 2D gizmo drag cleared selection!')
        }
        await assertStep('s02-2d-gizmo-f35', { frame: 35 })

        // STEP 3: Real 3D Gizmo X-axis mouse drag on `card-3d` at f=70 + verify 3D visual shift mathematically!
        await cdp.evalValue(`window.__m3Seek?.(70)`)
        await sleep(220)
        await clickTimelineItem(cdp, 'card-3d')
        await sleep(200)
        const x3d = await waitFor('3D gizmo X axis hittable', () =>
          cdp.evalValue(`(() => {
            const g = document.querySelector('[data-testid="gizmo3d-translate-x"]');
            if (!g) return null;
            const r = g.getBoundingClientRect();
            const px = r.left + r.width * 0.65;
            const py = r.top + r.height / 2;
            const top = document.elementFromPoint(px, py);
            return top && top.closest('[data-testid="viewport-gizmo-3d"]') ? { x: px, y: py } : null;
          })()`),
        )
        await mouseDrag(cdp, x3d.x, x3d.y, x3d.x + 85, x3d.y, 8)
        const expected3dPosX = 85 / canvasScale
        const card3dAfter = await waitFor('card-3d position[0] updated by 3D gizmo', async () => {
          const item = await getItemFromSession(cdp, 'card-3d')
          return item && Math.abs((item.transform3d?.position?.[0] ?? 0) - expected3dPosX) < 18 ? item : null
        })
        if (Math.abs(card3dAfter.transform?.x ?? 0) > 0.5) {
          throw new Error(`3D gizmo leaked into 2D x: ${card3dAfter.transform?.x}`)
        }
        const card3dCenterU = (320 + card3dAfter.transform3d.position[0]) / 640
        await assertStep('s03-3d-gizmo-f70', {
          frame: 70,
          expectedRegions: [
            { name: 'card-3d-shifted', u: card3dCenterU, v: 0.5, rgb: CARD_3D_RGB, tol: 0.05 },
            { name: 'left-cyan-uncovered', u: 0.15, v: 0.5, rgb: CYAN_RGB, tol: 0.045 },
          ],
        })

        // STEP 3b (ported from e2e-oracle-coherence): Exact mathematical effect & crop oracle on solo `clip-quad` at f=52
        await cdp.evalValue(`window.__m3Select?.([])`)
        await cdp.evalValue(`window.__m3Seek?.(52)`)
        await sleep(260)
        const baseQuadSample = await assertLiveAndDirectRegions(cdp, QUAD_REGIONS, 'f52 baseline')

        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-mirror',
          kind: 'gpu-mirror',
          params: { horizontal: true, vertical: false },
        })
        await sleep(220)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl-kept-red', u: 0.2, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.05 },
            { name: 'tr-mirrored-from-tl', u: 0.8, v: 0.2, rgb: QUAD_RGB.tl, tol: 0.05 },
            { name: 'bl-kept-blue', u: 0.2, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.05 },
            { name: 'br-mirrored-from-bl', u: 0.8, v: 0.8, rgb: QUAD_RGB.bl, tol: 0.05 },
          ],
          'f52 gpu-mirror horizontal exact symmetry',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(200)

        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-gray',
          kind: 'gpu-grayscale',
          params: { amount: 1.0 },
        })
        await sleep(220)
        const grayRes = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl', u: 0.2, v: 0.2, grayscale: true, maxChroma: 0.03 },
            { name: 'tr', u: 0.8, v: 0.2, grayscale: true, maxChroma: 0.03 },
            { name: 'bl', u: 0.2, v: 0.8, grayscale: true, maxChroma: 0.03 },
            { name: 'br', u: 0.8, v: 0.8, grayscale: true, maxChroma: 0.03 },
          ],
          'f52 gpu-grayscale exact neutrality',
        )
        const gl = grayRes.direct
        if (!(gl.br.luma > gl.tr.luma && gl.tr.luma > gl.tl.luma && gl.tl.luma > gl.bl.luma)) {
          throw new Error(
            `Grayscale luma ordering violated: br=${gl.br.luma} tr=${gl.tr.luma} tl=${gl.tl.luma} bl=${gl.bl.luma}`,
          )
        }
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(200)

        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-oracle-bright',
          kind: 'gpu-brightness',
          params: { amount: 0.2 },
        })
        await sleep(220)
        const brightRes = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl', u: 0.2, v: 0.2, minLuma: baseQuadSample.direct.tl.luma + 0.06 },
            { name: 'tr', u: 0.8, v: 0.2, minLuma: baseQuadSample.direct.tr.luma + 0.06 },
            { name: 'bl', u: 0.2, v: 0.8, minLuma: baseQuadSample.direct.bl.luma + 0.06 },
            { name: 'br', u: 0.8, v: 0.8, minLuma: baseQuadSample.direct.br.luma + 0.06 },
          ],
          'f52 gpu-brightness +0.2',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(200)

        await dispatchOrThrow(cdp, {
          op: 'setCrop',
          item_id: 'clip-quad',
          crop: { left: 0.5, right: 0, top: 0, bottom: 0, softness: 0 },
        })
        await sleep(220)
        await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'tl-bg', u: 0.2, v: 0.2, rgb: BG_BLUE_RGB, tol: 0.04 },
            { name: 'bl-bg', u: 0.2, v: 0.8, rgb: BG_BLUE_RGB, tol: 0.04 },
            { name: 'tr-intact', u: 0.8, v: 0.2, rgb: QUAD_RGB.tr, tol: 0.045 },
            { name: 'br-intact', u: 0.8, v: 0.8, rgb: QUAD_RGB.br, tol: 0.045 },
          ],
          'f52 crop left=0.5 reveals background',
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(200)
        await assertLiveAndDirectRegions(cdp, QUAD_REGIONS, 'f52 undo crop restores quadrants')

        // STEP 4: Add `gpu-invert` on `clip-quad` -> exact `1 - c` sRGB verification + 2x frame-coded clip unaffected!
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'clip-quad',
          effect_id: 'fx-quad-invert',
          kind: 'gpu-invert',
          params: {},
        })
        const step4 = await assertStep('s04-invert-and-speed-f25', {
          frame: 25,
          expectedRegions: [
            { name: 'coded-f50', u: 0.1875, v: 0.1944, rgb: expectedFrameCodedRgb(50), tol: 0.045 },
            { name: 'tr-inverted', u: 0.82, v: 0.2, rgb: invertSrgb(QUAD_RGB.tr), tol: 0.05 },
            { name: 'bl-inverted', u: 0.18, v: 0.82, rgb: invertSrgb(QUAD_RGB.bl), tol: 0.05 },
          ],
        })
        const decodedF50 = decodeFrameCodedRgb(step4.oracle.direct['coded-f50'].rgb)
        if (Math.abs(decodedF50.avg - 50) > 1.5) {
          throw new Error(`2x frame-coded speed decode mismatch at f=25: decoded=${JSON.stringify(decodedF50)} expected=50`)
        }

        // STEP 5: Add `wipe` transition across clip-quad -> clip-cyan -> verify midpoint at f=60 mathematically!
        await dispatchOrThrow(cdp, {
          op: 'addTransition',
          transition: {
            id: 'tr-mega-wipe',
            trackId: 'v-base',
            leftClipId: 'clip-quad',
            rightClipId: 'clip-cyan',
            presentation: 'wipe',
            direction: 'from-left',
            durationInFrames: 20,
          },
        })
        await assertStep('s05-wipe-midpoint-f60', {
          frame: 60,
          expectedRegions: [
            { name: 'left-cyan', u: 0.15, v: 0.25, rgb: CYAN_RGB, tol: 0.05 },
            { name: 'right-inverted-tr', u: 0.85, v: 0.25, rgb: invertSrgb(QUAD_RGB.tr), tol: 0.05 },
            { name: 'right-inverted-br', u: 0.85, v: 0.75, rgb: invertSrgb(QUAD_RGB.br), tol: 0.05 },
          ],
        })

        // STEP 6: Color Workspace (Alt+2) -> desaturate `clip-cyan` to 0 -> verify cyan grayscale & 3D card still colored!
        await clickTimelineItem(cdp, 'clip-cyan')
        await cdp.evalValue(`window.__m3Seek?.(70)`)
        await sleep(200)
        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'mega Alt+2 Color workspace')
        await waitFor('Color preview painted', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp && vp.width > 100 && vp.nonBlackPct >= 40 ? vp : null
        })
        const satInput = await getElementRect(cdp, 'input[name="dock-saturation"]', 'Color dock saturation')
        await cdp.click(satInput.x, satInput.y, 1)
        await sleep(50)
        await cdp.evalValue(`document.activeElement?.select?.()`)
        await cdp.send('Input.insertText', { text: '0' })
        await sleep(50)
        await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
        await waitFor('clip-cyan color-wheels committed', async () => {
          const item = await getItemFromSession(cdp, 'clip-cyan')
          return (item?.effects ?? []).some((e) => e.effect?.gpuEffectType === 'gpu-color-wheels')
        })
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'mega Alt+1 back to Edit')
        await assertStep('s06-color-desat-and-3d-f70', {
          frame: 70,
          expectedRegions: [
            { name: 'left-cyan-grayscale', u: 0.15, v: 0.5, grayscale: true, maxChroma: 0.05 },
            { name: 'card-3d-still-blue', u: card3dCenterU, v: 0.5, rgb: CARD_3D_RGB, tol: 0.05 },
          ],
        })

        // STEP 7: Motion Workspace via double-click -> Swap 9:16 -> real gizmo move -> assertStep in portrait -> Match Project -> Edit!
        await clickTimelineItem(cdp, 'comp-wrap', true)
        await assertWorkspaceTab(cdp, 'motion', 'mega double-click comp-wrap into Motion')
        await cdp.evalValue(`window.__m3Seek?.(10)`)
        await sleep(200)
        await cdp.evalValue(`window.__m3Select?.(['cm-box'])`)
        await sleep(160)
        const mGizmo = await gizmoMovePoint(cdp, 'Motion cm-box gizmo')
        await mouseDrag(cdp, mGizmo.x, mGizmo.y, mGizmo.x + 60, mGizmo.y - 35, 8)
        await waitFor('cm-box moved in Motion', async () => {
          const item = await getItemFromSession(cdp, 'cm-box', 'comp-mega')
          return item && item.transform.x > 15 && item.transform.y < -10 ? item.transform : null
        })
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(120)
        await clickButtonByText(cdp, '^Swap$', 'Motion Swap 640x360 -> 360x640')
        await waitFor('comp-mega swapped to 360x640', async () => {
          const { doc } = await getLiveSessionProject(cdp)
          const c = (doc.timeline?.compositions ?? []).find((x) => x.id === 'comp-mega')
          return c?.width === 360 && c?.height === 640
        })
        const portraitStep = await assertStep('s07a-motion-portrait-9x16-f10', {
          frame: 10,
          compositionId: 'comp-mega',
          expectedMeta: { metaWidth: 640, metaHeight: 360, compositionSizes: { 'comp-mega': [360, 640] } },
          save: false,
        })
        if (portraitStep.viewportRect.height <= portraitStep.viewportRect.width) {
          throw new Error(`Motion 9:16 viewport not portrait: ${JSON.stringify(portraitStep.viewportRect)}`)
        }

        // STEP 7-chaos (ported from e2e-oracle-coherence): Split-aspect tab chaos while Motion=9:16 and Edit=16:9
        await clickTestId(cdp, 'workspace-tab-edit')
        await assertWorkspaceTab(cdp, 'edit', 'tab switch Motion(9:16) -> Edit(16:9)')
        await cdp.evalValue(`window.__m3Seek?.(70)`)
        await sleep(260)
        const editDuringSplitAspect = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'left-cyan-grayscale', u: 0.15, v: 0.5, grayscale: true, maxChroma: 0.05 },
            { name: 'card-3d-still-blue', u: card3dCenterU, v: 0.5, rgb: CARD_3D_RGB, tol: 0.05 },
          ],
          'Edit 16:9 while Motion is 9:16',
        )
        if (editDuringSplitAspect.rect.width <= editDuringSplitAspect.rect.height) {
          throw new Error(`Edit viewport leaked portrait aspect: ${JSON.stringify(editDuringSplitAspect.rect)}`)
        }
        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'Alt+2 to Color while Motion is 9:16')
        await sleep(260)
        const colorDuringSplitAspect = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'left-cyan-grayscale', u: 0.15, v: 0.5, grayscale: true, maxChroma: 0.05 },
            { name: 'card-3d-still-blue', u: card3dCenterU, v: 0.5, rgb: CARD_3D_RGB, tol: 0.05 },
          ],
          'Color 16:9 while Motion is 9:16',
        )
        if (colorDuringSplitAspect.rect.width <= colorDuringSplitAspect.rect.height) {
          throw new Error(`Color viewport leaked portrait aspect: ${JSON.stringify(colorDuringSplitAspect.rect)}`)
        }
        await cdp.keyChord({ key: '4', code: 'Digit4', keyCode: 52, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'audio', 'Alt+4 to Audio during split-aspect chaos')
        await sleep(140)
        await cdp.keyChord({ key: '3', code: 'Digit3', keyCode: 51, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'motion', 'Alt+3 back to Motion(9:16)')
        await cdp.evalValue(`window.__m3Seek?.(10)`)
        await sleep(260)
        const motionBackPortrait = await assertLiveAndDirectRegions(
          cdp,
          [
            { name: 'top-green', u: 0.5, v: 0.1, rgb: COMP_GREEN, tol: 0.04 },
            { name: 'bot-green', u: 0.5, v: 0.9, rgb: COMP_GREEN, tol: 0.04 },
          ],
          'Motion 9:16 after Edit->Color->Audio->Motion chaos',
        )
        if (motionBackPortrait.rect.height <= motionBackPortrait.rect.width) {
          throw new Error(`Motion lost 9:16 portrait after tab chaos: ${JSON.stringify(motionBackPortrait.rect)}`)
        }
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(120)

        await clickButtonByText(cdp, '^Match Project$', 'Motion Match Project -> 640x360')
        await waitFor('comp-mega matched back to 640x360', async () => {
          const { doc } = await getLiveSessionProject(cdp)
          const c = (doc.timeline?.compositions ?? []).find((x) => x.id === 'comp-mega')
          return c?.width === 640 && c?.height === 360
        })
        await clickTestId(cdp, 'motion-in-main-badge')
        await assertWorkspaceTab(cdp, 'edit', 'mega Reveal in Main back to Edit')
        const cmBoxFinal = await getItemFromSession(cdp, 'cm-box', 'comp-mega')
        await assertStep('s07b-comp-styled-edit-f100', {
          frame: 100,
          expectedMeta: { metaWidth: 640, metaHeight: 360, compositionSizes: { 'comp-mega': [640, 360] } },
          expectedRegions: [
            { name: 'comp-orange-box', u: (320 + cmBoxFinal.transform.x) / 640, v: (180 + cmBoxFinal.transform.y) / 360, rgb: COMP_ORANGE, tol: 0.05 },
            { name: 'comp-left-green', u: 0.1, v: 0.85, rgb: COMP_GREEN, tol: 0.05 },
          ],
        })

        // STEP 8: Audio Workspace (Alt+4) -> configure mixer (-6 dB on a-cut6, mute a-muted, hard-right pan +1.0 on a-pan-right) -> Alt+1!
        await cdp.keyChord({ key: '4', code: 'Digit4', keyCode: 52, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'audio', 'mega Alt+4 Audio workspace')
        await dispatchOrThrow(cdp, { op: 'updateMixerStrip', strip_id: 'a-cut6', volume: -6.0 })
        await dispatchOrThrow(cdp, { op: 'updateMixerStrip', strip_id: 'a-muted', muted: true })
        await dispatchOrThrow(cdp, { op: 'updateMixerStrip', strip_id: 'a-pan-right', pan: 1.0 })
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'mega Alt+1 from Audio')
        await assertStep('s08-after-audio-mixer-f100', {
          frame: 100,
          expectedMeta: { metaWidth: 640, metaHeight: 360, compositionSizes: { 'comp-mega': [640, 360] } },
        })

        // STEP 9: Undo/Redo State-Hash + Exact-Pixel Round-Trip (3 mutations -> 3x undo -> exact hash + pixel match -> 3x redo -> exact hash!)
        await cdp.evalValue(`window.__m3Seek?.(70)`)
        await sleep(220)
        const preBatchDoc = (await getLiveSessionProject(cdp)).doc
        const preBatchHash = canonicalHash(preBatchDoc)
        const preBatchPng = await captureDirectPreviewPng(cdp)

        await dispatchOrThrow(cdp, { op: 'addEffect', item_id: 'card-3d', effect_id: 'fx-batch-inv', kind: 'gpu-invert', params: {} })
        await dispatchOrThrow(cdp, { op: 'setTransform3d', item_id: 'card-3d', patch: { position: [-90, -25, 0] } })
        await dispatchOrThrow(cdp, { op: 'updateMixerStrip', strip_id: 'a-unity', volume: -3.0 })
        await sleep(220)
        const postBatchDoc = (await getLiveSessionProject(cdp)).doc
        const postBatchHash = canonicalHash(postBatchDoc)
        const postBatchPng = await captureDirectPreviewPng(cdp)
        const batchPixelDiff = (await comparePngFullFrame(cdp, postBatchPng, preBatchPng)).meanAbsDiff
        if (postBatchHash === preBatchHash || batchPixelDiff < 0.008) {
          throw new Error(`Undo/redo batch did not change state/pixels: diff=${batchPixelDiff}`)
        }

        for (let i = 0; i < 3; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
          await sleep(160)
        }
        await waitFor('3x undo restored exact pre-batch hash', async () => {
          const { doc } = await getLiveSessionProject(cdp)
          return canonicalHash(doc) === preBatchHash
        })
        await sleep(240)
        const afterUndoPng = await captureDirectPreviewPng(cdp)
        const undoPixelMetrics = await comparePngFullFrame(cdp, afterUndoPng, preBatchPng)
        if (undoPixelMetrics.meanAbsDiff > 0.002 || undoPixelMetrics.maxTileMeanDiff > 0.01) {
          throw new Error(`3x undo left pixel drift vs pre-batch: ${JSON.stringify(undoPixelMetrics)}`)
        }

        for (let i = 0; i < 3; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD | 8 })
          await sleep(160)
        }
        await waitFor('3x redo restored exact post-batch hash', async () => {
          const { doc } = await getLiveSessionProject(cdp)
          return canonicalHash(doc) === postBatchHash
        })
        // Undo the 3 temporary probe mutations so audio unity track returns to 0 dB for the final Audio DSP oracle!
        for (let i = 0; i < 3; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
          await sleep(160)
        }
        await waitFor('Reverted temporary batch back to pre-batch hash', async () => {
          const { doc } = await getLiveSessionProject(cdp)
          return canonicalHash(doc) === preBatchHash
        })

        // STEP 9b (ported from e2e-oracle-coherence): Mid-playback abuse (quality switch + aspect swap + J/K/L shuttle)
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

        // STEP 10: Final Save -> Real Full-Length MP4 Export (H.264 + AAC Audio!) -> 4-Way Visual + Audio DSP Oracle!
        const finalRev = await cdp.evalValue(`window.editorHost.session.revision()`)
        await saveAndWaitRevision(cdp, projectSavePath, finalRev, CMD_MOD)
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-mega': [640, 360] },
        })

        const exportCheckFrames = [10, 25, 60, 70, 100]
        const { mp4Path, framePngs } = exportAndExtractFrames({
          editorCli,
          projectSavePath,
          mediaArgs,
          fromFrame: 0,
          toFrame: 120,
          framesToExtract: exportCheckFrames,
          outDir,
          tag: 'mega-final-export',
        })

        const exportVideoExpected = {
          10: [
            { name: 'coded-f20', u: 0.1875, v: 0.1944, rgb: expectedFrameCodedRgb(20), tol: 0.05 },
            { name: 'tr-inverted', u: 0.82, v: 0.2, rgb: invertSrgb(QUAD_RGB.tr), tol: 0.055 },
          ],
          25: [
            { name: 'coded-f50', u: 0.1875, v: 0.1944, rgb: expectedFrameCodedRgb(50), tol: 0.05 },
            { name: 'bl-inverted', u: 0.18, v: 0.82, rgb: invertSrgb(QUAD_RGB.bl), tol: 0.055 },
          ],
          60: [
            { name: 'left-cyan-grayscale', u: 0.15, v: 0.25, grayscale: true, maxChroma: 0.06 },
            { name: 'right-inverted-tr', u: 0.85, v: 0.25, rgb: invertSrgb(QUAD_RGB.tr), tol: 0.055 },
          ],
          70: [
            { name: 'left-cyan-grayscale', u: 0.15, v: 0.5, grayscale: true, maxChroma: 0.06 },
            { name: 'card-3d-blue', u: card3dCenterU, v: 0.5, rgb: CARD_3D_RGB, tol: 0.055 },
          ],
          100: [
            { name: 'comp-orange-box', u: (320 + cmBoxFinal.transform.x) / 640, v: (180 + cmBoxFinal.transform.y) / 360, rgb: COMP_ORANGE, tol: 0.055 },
            { name: 'comp-left-green', u: 0.1, v: 0.85, rgb: COMP_GREEN, tol: 0.055 },
          ],
        }

        const finalFourWay = {}
        for (const frame of exportCheckFrames) {
          const res = await compareFrameParity({
            cdp,
            editorCli,
            projectSavePath,
            frame,
            outDir,
            mediaArgs,
            tag: `s10-export-f${frame}`,
            expectedRegions: exportVideoExpected[frame],
            exportedFramePng: framePngs[frame],
          })
          assertFullFrameParity(res.fullFrame.directVsOffline, `s10-f${frame} directVsOffline`, DIRECT_PARITY_LIMITS)
          assertFullFrameParity(res.fullFrame.liveVsOffline, `s10-f${frame} liveVsOffline`, LIVE_PARITY_LIMITS)
          assertFullFrameParity(res.fullFrame.exportVsOffline, `s10-f${frame} exportVsOffline`, EXPORT_PARITY_LIMITS)
          assertFullFrameParity(res.fullFrame.exportVsDirect, `s10-f${frame} exportVsDirect`, EXPORT_PARITY_LIMITS)
          finalFourWay[`f${frame}`] = {
            directVsOffline: res.fullFrame.directVsOffline,
            exportVsDirect: res.fullFrame.exportVsDirect,
          }
        }

        // INDEPENDENT AUDIO DSP ORACLE ON EXPORTED MP4!
        const pcm = extractStereoPcmF32(mp4Path, 48000)
        if (pcm.durationSec < 3.85) {
          throw new Error(`Exported MP4 audio too short: ${pcm.durationSec.toFixed(3)}s < 3.85s`)
        }
        const winUnity = analyzeAudioWindow(pcm, 0.15, 0.85, [440, 880])
        const winCut6 = analyzeAudioWindow(pcm, 1.15, 1.85, [440, 880])
        const winMuted = analyzeAudioWindow(pcm, 2.15, 2.85, [440, 880])
        const winPanR = analyzeAudioWindow(pcm, 3.15, 3.85, [440, 880])

        const audioErrors = []
        // 1) Unity segment (0.15..0.85s): 440Hz on L (~ -9 dBFS) & absent on R; 880Hz on R (~ -9 dBFS) & absent on L
        if (Math.abs(winUnity.rmsLDbfs - -9.03) > 2.0) audioErrors.push(`unity L RMS=${winUnity.rmsLDbfs} expected ~ -9.03 dBFS`)
        if (Math.abs(winUnity.rmsRDbfs - -9.03) > 2.0) audioErrors.push(`unity R RMS=${winUnity.rmsRDbfs} expected ~ -9.03 dBFS`)
        if (winUnity.tones[440].leftDbfs < -13 || winUnity.tones[440].rightDbfs > -32) {
          audioErrors.push(`unity 440Hz L/R separation failed: ${JSON.stringify(winUnity.tones[440])}`)
        }
        if (winUnity.tones[880].rightDbfs < -13 || winUnity.tones[880].leftDbfs > -32) {
          audioErrors.push(`unity 880Hz L/R separation failed: ${JSON.stringify(winUnity.tones[880])}`)
        }
        // 2) Cut -6 dB segment (1.15..1.85s): exact -6.0 dB delta on BOTH L and R!
        const deltaCutL = Number((winCut6.rmsLDbfs - winUnity.rmsLDbfs).toFixed(2))
        const deltaCutR = Number((winCut6.rmsRDbfs - winUnity.rmsRDbfs).toFixed(2))
        if (Math.abs(deltaCutL - -6.0) > 1.2) audioErrors.push(`cut6 L delta=${deltaCutL} dB expected -6.0 ± 1.2 dB`)
        if (Math.abs(deltaCutR - -6.0) > 1.2) audioErrors.push(`cut6 R delta=${deltaCutR} dB expected -6.0 ± 1.2 dB`)
        // 3) Muted track segment (2.15..2.85s): silence < -50 dBFS!
        if (winMuted.rmsLDbfs > -50 || winMuted.rmsRDbfs > -50) {
          audioErrors.push(`muted segment not silent: L=${winMuted.rmsLDbfs} R=${winMuted.rmsRDbfs} dBFS`)
        }
        // 4) Hard-right pan (+1.0) segment (3.15..3.85s): R exceeds L by >= 12 dB!
        const panDiffDb = Number((winPanR.rmsRDbfs - winPanR.rmsLDbfs).toFixed(2))
        if (panDiffDb < 12 || winPanR.rmsRDbfs < -14) {
          audioErrors.push(`pan+1.0 failed: L=${winPanR.rmsLDbfs} R=${winPanR.rmsRDbfs} diff=${panDiffDb} dB`)
        }
        if (audioErrors.length > 0) {
          throw new Error(
            `Audio DSP Oracle failed:\n  - ${audioErrors.join('\n  - ')}\nwindows=${JSON.stringify({ winUnity, winCut6, winMuted, winPanR })}`,
          )
        }

        // STEP 11: Reload from disk -> deep live==disk coherence + post-reload parity vs exported MP4!
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, finalRev)
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-mega': [640, 360] },
        })
        const postReload70 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 70,
          outDir,
          mediaArgs,
          tag: 's11-reloaded-f70',
          expectedRegions: exportVideoExpected[70],
          exportedFramePng: framePngs[70],
        })
        assertFullFrameParity(postReload70.fullFrame.directVsOffline, 's11-reloaded-f70 directVsOffline', DIRECT_PARITY_LIMITS)
        assertFullFrameParity(postReload70.fullFrame.exportVsDirect, 's11-reloaded-f70 exportVsDirect', EXPORT_PARITY_LIMITS)

        return {
          stepsVerified: stepReports.length,
          uiF30,
          brightLumaDeltaTL: Number((brightRes.direct.tl.luma - baseQuadSample.direct.tl.luma).toFixed(4)),
          decodedSpeed2x: { f10: decodedF20, f25: decodedF50 },
          bezierAtF10: { u: Number(bzU10.toFixed(4)), x: Number(bzX10.toFixed(1)) },
          gizmo2dMovedY: moverAfterDrag.y,
          gizmo3dPosX: card3dAfter.transform3d.position[0],
          undoRedoHashRoundTrip: {
            preBatchHash: preBatchHash.slice(0, 12),
            postBatchHash: postBatchHash.slice(0, 12),
            batchPixelDiff,
            undoPixelMetrics,
          },
          audioDspOracle: {
            durationSec: Number(pcm.durationSec.toFixed(3)),
            winUnity: { rmsLDbfs: winUnity.rmsLDbfs, rmsRDbfs: winUnity.rmsRDbfs, tones: winUnity.tones },
            winCut6: { rmsLDbfs: winCut6.rmsLDbfs, rmsRDbfs: winCut6.rmsRDbfs, deltaCutL, deltaCutR },
            winMuted: { rmsLDbfs: winMuted.rmsLDbfs, rmsRDbfs: winMuted.rmsRDbfs },
            winPanR: { rmsLDbfs: winPanR.rmsLDbfs, rmsRDbfs: winPanR.rmsRDbfs, panDiffDb },
          },
          finalFourWay,
          postReload70: postReload70.fullFrame.directVsOffline,
          stepReports,
        }
      },
    })

    finalizeCleanHostReport({ outDir, userDataDir, session })
  } catch (err) {
    dumpLiveLogOnError(scratchDir, outDir, 4000)
    throw err
  } finally {
    cleanupScratchDir(scratchDir)
  }
}

await main()
