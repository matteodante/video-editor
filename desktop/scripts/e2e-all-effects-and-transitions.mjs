#!/usr/bin/env node
// Usage: node desktop/scripts/e2e-all-effects-and-transitions.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  findEditorCli,
  openProjectFromDashboard,
  readLiveLogEvents,
  runtimeEnv,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import {
  DIRECT_PARITY_LIMITS,
  EXPORT_PARITY_LIMITS,
  SAMPLE_GRID,
  analyzeGridSamples,
  assertFullFrameParity,
  captureDirectPreviewPng,
  cleanupScratchDir,
  clickBackToProjects,
  compareFrameParity,
  comparePngFullFrame,
  dispatchOrThrow,
  exportAndExtractFrames,
  findFfmpeg,
  samplePngAtGrid,
  saveAndWaitRevision,
  seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const PROJECT_ID = 'e2e-all-effects-transitions'
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const CMD_MOD = process.platform === 'darwin' ? 4 : 2

function buildSwapRbLutBase64() {
  const bytes = []
  for (let b = 0; b < 2; b++) {
    for (let g = 0; g < 2; g++) {
      for (let r = 0; r < 2; r++) {
        bytes.push(b * 255, g * 255, r * 255, 255)
      }
    }
  }
  return Buffer.from(bytes).toString('base64')
}

const LUT_DATA_B64 = buildSwapRbLutBase64()

const ALL_GPU_EFFECTS = [
  ['gpu-brightness', { amount: 0.22 }],
  ['gpu-contrast', { amount: 1.35 }],
  ['gpu-exposure', { exposure: 0.35, offset: 0.02, gamma: 1.05 }],
  ['gpu-hue-shift', { shift: 0.25, span: 1.0, flow: 0.0 }],
  ['gpu-invert', {}],
  ['gpu-levels', { inputBlack: 0.05, inputWhite: 0.92, gamma: 1.15, outputBlack: 0.02, outputWhite: 0.98 }],
  ['gpu-saturation', { amount: 1.6 }],
  ['gpu-temperature', { temperature: 0.3, tint: -0.15 }],
  ['gpu-grayscale', { amount: 1.0 }],
  ['gpu-sepia', { amount: 0.85 }],
  ['gpu-vibrance', { amount: 0.5 }],
  ['gpu-posterize', { levels: 5.0 }],
  ['gpu-threshold', { level: 0.45 }],
  ['gpu-curves', {
    masterPoints: JSON.stringify([[0, 0], [0.5, 0.78], [1, 1]]),
    shadows: 35,
    midtones: 25,
    highlights: -25,
    contrast: 40,
  }],
  ['gpu-hue-curves', {
    strength: 1.0,
    hueVsSatPoints: JSON.stringify([[0.0, 0.95], [0.33, 0.05], [0.66, 0.95]]),
    hueVsLumaPoints: JSON.stringify([[0.0, 0.85], [0.5, 0.15]]),
  }],
  ['gpu-color-match', { slopeR: 1.15, slopeG: 0.95, slopeB: 1.1, saturation: 1.2, strength: 0.85 }],
  ['gpu-color-wheels', { exposure: 0.2, contrast: 1.15, saturation: 0.2, temperature: 0.15 }],
  ['gpu-secondary-qualifier', { hueCenter: 120.0, hueWidth: 50.0, exposure: 0.3, saturation: 0.4, strength: 1.0 }],
  ['gpu-power-window', { shape: 'ellipse', centerX: 0.5, centerY: 0.5, sizeX: 0.45, sizeY: 0.45, exposure: 0.5, strength: 1.0 }],
  ['gpu-gradient-map', { preset: 'sunset', mix: 0.85 }],
  ['gpu-lut', { lutSize: 2, lutData: LUT_DATA_B64, intensity: 0.9 }],
  ['gpu-sky', { strength: 0.7, density: 0.5, horizon: 0.5 }],
  ['gpu-gaussian-blur', { radius: 8.0, samples: 5.0 }],
  ['gpu-box-blur', { radius: 6.0 }],
  ['gpu-motion-blur', { amount: 0.08, angle: 30.0, samples: 12.0 }],
  ['gpu-radial-blur', { amount: 0.4, centerX: 0.5, centerY: 0.5, samples: 16.0 }],
  ['gpu-zoom-blur', { amount: 0.3, centerX: 0.5, centerY: 0.5, samples: 12.0 }],
  ['gpu-glow', { amount: 1.1, threshold: 0.5, radius: 14.0, softness: 0.5 }],
  ['gpu-vignette', { amount: 0.6, size: 0.55, softness: 0.5, roundness: 1.0 }],
  ['gpu-sharpen', { amount: 1.2, radius: 1.2 }],
  ['gpu-edge-detect', { strength: 1.0, invert: false }],
  ['gpu-grain', { amount: 0.18, size: 1.2, speed: 1.0 }],
  ['gpu-scanlines', { density: 6.0, opacity: 0.4, speed: 0.0 }],
  ['gpu-pixelate', { size: 10.0 }],
  ['gpu-rgb-split', { amount: 0.02, angle: 15.0 }],
  ['gpu-twirl', { amount: 1.2, radius: 0.5, centerX: 0.5, centerY: 0.5 }],
  ['gpu-wave', { amplitudeX: 0.03, amplitudeY: 0.02, frequencyX: 6.0, frequencyY: 5.0 }],
  ['gpu-bulge', { amount: 0.55, radius: 0.5, centerX: 0.5, centerY: 0.5 }],
  ['gpu-kaleidoscope', { segments: 6.0, rotation: 0.2 }],
  ['gpu-mirror', { horizontal: true, vertical: false }],
  ['gpu-chroma-key', { keyColor: '#00ff00', tolerance: 0.25, spillSuppression: 0.5 }],
  ['gpu-luma-key', { thresholdLow: 0.1, thresholdHigh: 0.35, softness: 0.1 }],
  ['gpu-trigger-wave', { strength: 0.04, radius: 0.85, frequency: 16.0 }],
  ['gpu-fluted-glass', { size: 0.5, distortion: 0.55, edges: 0.25 }],
  ['gpu-ripple-glass', { amount: 0.5, rings: 12.0, originX: 0.5, originY: 0.5 }],
  ['gpu-glass-mosaic', { amount: 0.5, cells: 16.0 }],
  ['gpu-blocks', { size: 20.0, depth: 0.5, studSize: 0.55 }],
  ['gpu-droste', { strength: 0.9, scale: 2.0, centerX: 0.5, centerY: 0.5 }],
  ['gpu-color-glitch', { intensity: 0.5, speed: 1.0 }],
  ['gpu-block-glitch', { coverage: 0.35, intensity: 0.6, blockSize: 32.0, speed: 1.0 }],
  ['gpu-crt', { curvature: 0.3, scanlines: 0.35, vignette: 0.3, chroma: 0.4 }],
  ['gpu-halftone', { contrast: 0.45, originalColors: true }],
  ['gpu-dither', { cellSize: 6.0, angle: 45.0, scale: 100.0 }],
  ['gpu-ascii', { fontSize: 10.0, matchSourceColor: true, asciiOpacity: 100.0 }],
  ['gpu-vhs', { bleed: 0.4, waviness: 0.3, noise: 0.25, scanline: 0.35 }],
  ['gpu-ink', { strength: 0.9, spacing: 6.0, thickness: 1.2, edgeStrength: 1.4 }],
  ['gpu-pixel-sort', { low: 0.25, high: 0.95, length: 48.0 }],
  ['gpu-pixel-sort-hq', { low: 0.25, high: 0.9, orientation: 'vertical', order: 'descending' }],
  ['gpu-displacement-map', { layer: 'src-driver', maxHorizontal: 18.0, maxVertical: 14.0 }],
  ['gpu-set-matte', { layer: 'src-driver', channel: 'alpha', invert: false }],
  ['gpu-compound-blur', { layer: 'src-driver', maxBlur: 16.0, invert: false }],
  ['gpu-calculations', { layer: 'src-driver', mode: 'screen', opacity: 0.65 }],
]

const ALL_TRANSITIONS = [
  'dissolve',
  'additiveDissolve',
  'blurDissolve',
  'dipToColorDissolve',
  'nonAdditiveDissolve',
  'smoothCut',
  'sparkles',
  'glitch',
  'pixelate',
  'chromatic',
  'radialBlur',
  'fade',
  'wipe',
  'slide',
  'flip',
  'clockWipe',
  'iris',
  'liquidDistort',
  'lensWarpZoom',
  'lightLeakBurn',
  'filmGateSlip',
  'barnDoor',
  'split',
  'bandWipe',
  'centerWipe',
  'edgeWipe',
  'radialWipe',
  'spiralWipe',
  'venetianBlindWipe',
  'xWipe',
  'arrowIris',
  'crossIris',
  'diamondIris',
  'eyeIris',
  'hexagonIris',
  'ovalIris',
  'pentagonIris',
  'squareIris',
  'triangleIris',
  'boxShape',
  'heartShape',
  'starShape',
  'triangleLeftShape',
  'triangleRightShape',
]

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-effects-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function buildInitialProject() {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E All Effects and Transitions',
    createdAt: now,
    updatedAt: now,
    duration: 120,
    revision: 1,
    metadata: {
      width: 640,
      height: 360,
      fps: 30,
      backgroundColor: '#182030',
    },
    timeline: {
      tracks: [
        { id: 'v-bg', name: 'V0 BG', height: 50, locked: false, visible: true, muted: false, solo: false, order: 9, items: [] },
        { id: 'v-main', name: 'V1 Main', height: 50, locked: false, visible: true, muted: false, solo: false, order: 8, items: [] },
        { id: 'v-driver', name: 'V2 Driver', height: 50, locked: false, visible: true, muted: false, solo: false, order: 7, items: [] },
        { id: 'v-styles', name: 'V3 Styles', height: 50, locked: false, visible: true, muted: false, solo: false, order: 6, items: [] },
        { id: 'v-3d', name: 'V4 3D', height: 50, locked: false, visible: true, muted: false, solo: false, order: 5, items: [] },
        { id: 'v-cam', name: 'V5 Camera', height: 50, locked: false, visible: true, muted: false, solo: false, order: 4, items: [] },
        { id: 'v-text', name: 'V6 Text', height: 50, locked: false, visible: true, muted: false, solo: false, order: 3, items: [] },
        { id: 'v-mask', name: 'V7 Mask', height: 50, locked: false, visible: true, muted: false, solo: false, order: 2, items: [] },
        { id: 'v-adj', name: 'V8 Adj', height: 50, locked: false, visible: true, muted: false, solo: false, order: 1, items: [] },
        { id: 'a-main', name: 'A1 Audio', height: 42, locked: false, visible: true, muted: false, solo: false, order: 10, items: [] },
      ],
      items: [
        {
          id: 'bg-plate',
          type: 'shape',
          trackId: 'v-bg',
          from: 0,
          durationInFrames: 120,
          label: 'BG Plate',
          shapeType: 'rectangle',
          fillColor: '#2d3a5e',
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
        },
        {
          id: 'v-left',
          type: 'video',
          trackId: 'v-main',
          from: 0,
          durationInFrames: 60,
          label: 'Clip Left',
          mediaId: 'clip0',
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'v-right',
          type: 'video',
          trackId: 'v-main',
          from: 60,
          durationInFrames: 60,
          label: 'Clip Right',
          mediaId: 'clipRight',
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'src-driver',
          type: 'shape',
          trackId: 'v-driver',
          from: 0,
          durationInFrames: 120,
          label: 'Driver Shape',
          shapeType: 'ellipse',
          fillColor: '#f59e0b',
          transform: { x: 110, y: -30, width: 220, height: 180, rotation: 12, opacity: 0.75 },
        },
        {
          id: 'audio-1',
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
          volume: -30,
        },
      ],
      transitions: [],
      keyframes: [],
      markers: [],
      compositions: [],
    },
  }
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-fx-'))
  try {
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(cacheDir, { recursive: true })
    const fixtureCopy = path.join(scratchDir, 'fixture.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    const ffmpeg = findFfmpeg()
    if (!ffmpeg) {
      throw new Error('Missing ffmpeg binary required to synthesize distinct right-clip fixture')
    }
    const cyanCopy = path.join(scratchDir, 'solid-cyan.mp4')
    execFileSync(
      ffmpeg,
      [
        '-y',
        '-f', 'lavfi', '-i', 'color=c=0x20d0e0:s=256x144:r=30:d=3',
        '-c:v', 'libx264',
        '-crf', '10',
        '-pix_fmt', 'yuv420p',
        '-colorspace', 'bt709',
        '-color_primaries', 'bt709',
        '-color_trc', 'bt709',
        cyanCopy,
      ],
      { stdio: 'pipe' },
    )
    seedSimpleWorkspace(workspaceDir, buildInitialProject(), [
      { id: 'clip0', filePath: fixtureCopy, fileName: 'fixture.mp4', width: 256, height: 144, duration: 3, fps: 30 },
      { id: 'clipRight', filePath: cyanCopy, fileName: 'solid-cyan.mp4', width: 256, height: 144, duration: 3, fps: 30 },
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
        await sleep(300)
        const basePng20 = await captureDirectPreviewPng(cdp)
        const baseGrid20 = await samplePngAtGrid(cdp, basePng20, SAMPLE_GRID)
        if (analyzeGridSamples(baseGrid20).nonBlackPoints < 20) {
          throw new Error('Baseline frame 20 direct preview is unexpectedly dark')
        }

        // Part 1: Every single one of the 62 GPU effects live at the EXACT SAME frame 20
        // (falsifiable: disabling addEffect yields 0/62 changed against basePng20!)
        const effectFailures = []
        let effectChangedCount = 0
        for (let i = 0; i < ALL_GPU_EFFECTS.length; i++) {
          const [kind, params] = ALL_GPU_EFFECTS[i]
          const effId = `fx-sweep-${i}`
          await dispatchOrThrow(cdp, {
            op: 'addEffect',
            item_id: 'v-left',
            effect_id: effId,
            kind,
            params,
          })
          await sleep(130)
          const fxPng = await captureDirectPreviewPng(cdp)
          const diff = await comparePngFullFrame(cdp, fxPng, basePng20)
          const pts = await samplePngAtGrid(cdp, fxPng, SAMPLE_GRID)
          const stats = analyzeGridSamples(pts)
          const visiblyChanged = diff.meanAbsDiff > 0.002 || diff.maxTileMeanDiff > 0.015
          if (visiblyChanged) {
            effectChangedCount += 1
          } else {
            effectFailures.push({
              kind,
              reason: 'no-op vs same-frame baseline',
              meanAbsDiff: diff.meanAbsDiff,
              maxTileMeanDiff: diff.maxTileMeanDiff,
            })
          }
          if (stats.finitePoints !== SAMPLE_GRID.length || diff.nonBlackPct < 3) {
            effectFailures.push({ kind, reason: 'invalid/black frame', ...stats, nonBlackPct: diff.nonBlackPct })
          }
          await dispatchOrThrow(cdp, {
            op: 'removeEffect',
            item_id: 'v-left',
            effect_id: effId,
          })
        }

        // Part 2: Every single one of the 44 GPU and Mask transitions live at midpoint
        // Compare against BOTH pure-left (same frame) AND pure-right baselines so hard cuts FAIL!
        await cdp.evalValue(`window.__m3Seek?.(59)`)
        await sleep(240)
        const pureLeftPng59 = await captureDirectPreviewPng(cdp)
        await cdp.evalValue(`window.__m3Seek?.(54)`)
        await sleep(240)
        const pureLeftPng54 = await captureDirectPreviewPng(cdp)
        await cdp.evalValue(`window.__m3Seek?.(60)`)
        await sleep(240)
        const pureRightPng60 = await captureDirectPreviewPng(cdp)

        const transitionFailures = []
        let transitionDistinctCount = 0
        for (let i = 0; i < ALL_TRANSITIONS.length; i++) {
          const presentation = ALL_TRANSITIONS[i]
          const trId = `tr-sweep-${i}`
          const seekFrame = presentation === 'dipToColorDissolve' ? 54 : 59
          const pureLeftRef = seekFrame === 54 ? pureLeftPng54 : pureLeftPng59
          await dispatchOrThrow(cdp, {
            op: 'addTransition',
            transition: {
              id: trId,
              trackId: 'v-main',
              leftClipId: 'v-left',
              rightClipId: 'v-right',
              presentation,
              durationInFrames: 24,
            },
          })
          await cdp.evalValue(`window.__m3Seek?.(${seekFrame})`)
          await sleep(140)
          const trPng = await captureDirectPreviewPng(cdp)
          const diffLeft = await comparePngFullFrame(cdp, trPng, pureLeftRef)
          const diffRight = await comparePngFullFrame(cdp, trPng, pureRightPng60)
          const pts = await samplePngAtGrid(cdp, trPng, SAMPLE_GRID)
          const stats = analyzeGridSamples(pts)
          const distinctFromLeft = diffLeft.meanAbsDiff > 0.008 || diffLeft.maxTileMeanDiff > 0.04
          const distinctFromRight = diffRight.meanAbsDiff > 0.008 || diffRight.maxTileMeanDiff > 0.04
          if (distinctFromLeft && distinctFromRight) {
            transitionDistinctCount += 1
          } else {
            transitionFailures.push({
              presentation,
              reason: !distinctFromLeft ? 'identical to pure-left (hard cut/no-op)' : 'identical to pure-right',
              diffLeftMean: diffLeft.meanAbsDiff,
              diffLeftTile: diffLeft.maxTileMeanDiff,
              diffRightMean: diffRight.meanAbsDiff,
              diffRightTile: diffRight.maxTileMeanDiff,
            })
          }
          if (stats.finitePoints !== SAMPLE_GRID.length || diffLeft.nonBlackPct < 5) {
            transitionFailures.push({ presentation, reason: 'invalid/black frame', ...stats })
          }
          await dispatchOrThrow(cdp, {
            op: 'removeTransition',
            transition_id: trId,
          })
        }

        // Part 3: Kitchen-sink combo scene with 3D, all 6 layer styles, blend modes, masks, text animator/path,
        // cross-layer effects, speed curve + optical flow, expressions, property links, and audio mixer
        const styleKinds = ['dropShadow', 'innerShadow', 'outerGlow', 'innerGlow', 'bevel', 'stroke']
        const blendModes = [1, 2, 3, 4, 5, 6]
        const comboItems = [
          ...styleKinds.map((kind, idx) => ({
            id: `styled-shape-${idx}`,
            type: 'shape',
            trackId: 'v-styles',
            from: 0,
            durationInFrames: 120,
            label: `Style ${kind}`,
            shapeType: idx % 2 === 0 ? 'rectangle' : 'star',
            fillColor: ['#ef4444', '#22c55e', '#3b82f6', '#eab308', '#ec4899', '#06b6d4'][idx],
            transform: {
              x: -220 + idx * 88,
              y: 95,
              width: 68,
              height: 46,
              rotation: idx * 8 - 20,
              opacity: 0.9,
            },
          })),
          {
            id: 'card-3d',
            type: 'shape',
            trackId: 'v-3d',
            from: 0,
            durationInFrames: 120,
            label: '3D Card',
            shapeType: 'rectangle',
            fillColor: '#a855f7',
            transform: { x: -130, y: -45, width: 140, height: 90, rotation: 0, opacity: 0.92 },
          },
          {
            id: 'title-animated',
            type: 'text',
            trackId: 'v-text',
            from: 0,
            durationInFrames: 120,
            label: 'Path Title',
            text: 'FULL ENGINE PARITY',
            fontSize: 26,
            color: '#ffffff',
            transform: { x: 0, y: -115, width: 380, height: 50, rotation: 0, opacity: 1 },
          },
          {
            id: 'mask-oval',
            type: 'shape',
            trackId: 'v-mask',
            from: 0,
            durationInFrames: 120,
            label: 'Mask Oval',
            shapeType: 'ellipse',
            fillColor: '#ffffff',
            isMask: true,
            maskType: 'clip',
            maskFeather: 6,
            transform: { x: 0, y: 0, width: 580, height: 320, rotation: 0, opacity: 1 },
          },
          {
            id: 'adj-grade',
            type: 'adjustment',
            trackId: 'v-adj',
            from: 0,
            durationInFrames: 120,
            label: 'Master Grade',
            effects: [
              {
                id: 'fx-adj-exp',
                enabled: true,
                effect: { type: 'gpu-effect', gpuEffectType: 'gpu-exposure', params: { exposure: 0.08, gamma: 1.0, offset: 0.0 } },
              },
              {
                id: 'fx-adj-vib',
                enabled: true,
                effect: { type: 'gpu-effect', gpuEffectType: 'gpu-vibrance', params: { amount: 0.25 } },
              },
            ],
          },
        ]

        await dispatchOrThrow(cdp, {
          op: 'insertItems',
          items_json: JSON.stringify(comboItems),
        })
        for (let i = 0; i < styleKinds.length; i++) {
          await dispatchOrThrow(cdp, {
            op: 'addLayerStyle',
            item_id: `styled-shape-${i}`,
            style_id: `ls-${i}`,
            kind: styleKinds[i],
          })
          await dispatchOrThrow(cdp, {
            op: 'setBlendMode',
            item_id: `styled-shape-${i}`,
            blend_mode: blendModes[i],
          })
        }
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'v-left',
          effect_id: 'fx-combo-wheels',
          kind: 'gpu-color-wheels',
          params: { exposure: 0.1, contrast: 1.12, saturation: 0.15, temperature: 0.08 },
        })
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'v-left',
          effect_id: 'fx-combo-disp',
          kind: 'gpu-displacement-map',
          params: { layer: 'src-driver', maxHorizontal: 10.0, maxVertical: 8.0 },
        })
        await dispatchOrThrow(cdp, {
          op: 'addEffect',
          item_id: 'src-driver',
          effect_id: 'fx-combo-glow',
          kind: 'gpu-glow',
          params: { amount: 0.7, threshold: 0.5, radius: 12.0, softness: 0.5 },
        })
        await dispatchOrThrow(cdp, {
          op: 'setSpeedCurve',
          item_id: 'v-left',
          keys: [
            { frame: 0, speed: 1.35, ease: 'smooth' },
            { frame: 25, speed: 0.75, ease: 'smooth' },
            { frame: 55, speed: 1.35, ease: 'linear' },
          ],
        })
        await dispatchOrThrow(cdp, {
          op: 'setMotionBlur',
          item_id: 'v-left',
          motion_blur: {
            shutterDegrees: 180,
            smoothSlowMotion: 'optical-flow',
            flowDetail: 'normal',
            flowEdges: 'nearest',
          },
        })
        const vLeftEnd = await cdp.evalValue(`(async () => {
          const p = JSON.parse(await window.editorHost.session.projectJson());
          const it = (p?.timeline?.items ?? []).find((x) => x.id === 'v-left');
          return it ? (it.from ?? 0) + (it.durationInFrames ?? 60) : 60;
        })()`)
        await dispatchOrThrow(cdp, {
          op: 'moveItems',
          moves: [{ item_id: 'v-right', new_from: vLeftEnd, new_track_id: 'v-main' }],
        })
        await dispatchOrThrow(cdp, {
          op: 'addTransition',
          transition: {
            id: 'tr-combo-cross',
            trackId: 'v-main',
            leftClipId: 'v-left',
            rightClipId: 'v-right',
            presentation: 'liquidDistort',
            durationInFrames: 20,
          },
        })
        await dispatchOrThrow(cdp, { op: 'setLayer3d', item_id: 'card-3d', is_3d: true })
        await dispatchOrThrow(cdp, {
          op: 'setTransform3d',
          item_id: 'card-3d',
          patch: { position: [-110, -30, 40], rotation: [18, -28, 8] },
        })
        await dispatchOrThrow(cdp, {
          op: 'addCamera',
          id: 'cam-combo',
          track_id: 'v-cam',
          from: 0,
          duration_in_frames: 120,
          mode: 'twoNode',
          position: [0, 0, -600],
          point_of_interest: [0, 0, 0],
          focal_length_mm: 35,
        })
        await dispatchOrThrow(cdp, {
          op: 'addLight3d',
          id: 'light-combo',
          track_id: 'v-cam',
          from: 0,
          duration_in_frames: 120,
          kind: 'point',
          patch: { position: [-180, -140, -260], intensity: 1.25, color: [1, 0.96, 0.9] },
        })
        await dispatchOrThrow(cdp, {
          op: 'addNull3d',
          id: 'null-combo',
          track_id: 'v-cam',
          from: 0,
          duration_in_frames: 120,
          position: [0, 0, 0],
        })
        await dispatchOrThrow(cdp, {
          op: 'addTextAnimator',
          item_id: 'title-animated',
          animator_id: 'ta-1',
          name: 'Wave Lift',
        })
        await dispatchOrThrow(cdp, {
          op: 'setTextPath',
          item_id: 'title-animated',
          path: {
            vertices: [
              { position: [0.05, 0.55], inHandle: [0, 0], outHandle: [0.25, -0.35] },
              { position: [0.95, 0.55], inHandle: [-0.25, -0.35], outHandle: [0, 0] },
            ],
            closed: false,
          },
        })
        await dispatchOrThrow(cdp, { op: 'setMaskExpansion', item_id: 'mask-oval', expansion: 12 })
        await dispatchOrThrow(cdp, { op: 'setMaskBooleanMode', item_id: 'mask-oval', mode: 'add' })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'src-driver',
          property: 'x',
          frame: 0,
          value: 80,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'src-driver',
          property: 'x',
          frame: 40,
          value: 150,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setPropertyLink',
          item_id: 'styled-shape-0',
          target_property: 'rotation',
          source_item_id: 'src-driver',
          source_property: 'x',
          enabled: true,
          offset_frames: 0,
        })
        await dispatchOrThrow(cdp, {
          op: 'setPropertyExpression',
          item_id: 'styled-shape-1',
          target_property: 'y',
          source: '95 + Math.sin(time * 4) * 12',
          enabled: true,
        })
        const lastRes = await dispatchOrThrow(cdp, {
          op: 'setAudioBusState',
          master_bus_db: -2.5,
        })
        const currentRev = lastRes.revision ?? 1
        const transitionMidFrame = Math.max(5, Math.min(vLeftEnd, 80))

        await saveAndWaitRevision(cdp, projectSavePath, currentRev, CMD_MOD)
        await verifyProjectCoherence(cdp, projectSavePath, { metaWidth: 640, metaHeight: 360 })
        const mediaArgs = [`clip0=${fixtureCopy}`, `clipRight=${cyanCopy}`]
        const { framePngs } = exportAndExtractFrames({
          editorCli,
          projectSavePath,
          mediaArgs,
          fromFrame: 0,
          toFrame: 30,
          framesToExtract: [20],
          outDir,
          tag: 'combo-export',
        })
        const parityFrame20 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'combo-20',
          minLiveNonBlackPoints: 15,
          exportedFramePng: framePngs[20],
        })
        const parityTransitionMid = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: transitionMidFrame,
          outDir,
          mediaArgs,
          tag: 'combo-trans',
          minLiveNonBlackPoints: 15,
        })
        const exportParity = {
          exportVsOffline: parityFrame20.fullFrame.exportVsOffline,
          exportVsLive: parityFrame20.fullFrame.exportVsDirect,
        }

        // Reload from disk and verify post-reload live preview full-frame parity
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, currentRev)
        await verifyProjectCoherence(cdp, projectSavePath, { metaWidth: 640, metaHeight: 360 })
        const postReload = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'combo-20-reloaded',
          minLiveNonBlackPoints: 15,
          exportedFramePng: framePngs[20],
        })

        return {
          effectsTested: ALL_GPU_EFFECTS.length,
          effectChangedCount,
          effectFailures,
          transitionsTested: ALL_TRANSITIONS.length,
          transitionDistinctCount,
          transitionFailures,
          parityFrame20: {
            meanAbsDiff: parityFrame20.meanAbsDiff,
            directMeanAbsDiff: parityFrame20.directMeanAbsDiff,
            fullFrame: parityFrame20.fullFrame.directVsOffline,
            nonBlackPoints: parityFrame20.nonBlackPoints,
          },
          parityTransitionMid: {
            meanAbsDiff: parityTransitionMid.meanAbsDiff,
            directMeanAbsDiff: parityTransitionMid.directMeanAbsDiff,
            fullFrame: parityTransitionMid.fullFrame.directVsOffline,
            nonBlackPoints: parityTransitionMid.nonBlackPoints,
          },
          exportParity,
          postReload: {
            meanAbsDiff: postReload.meanAbsDiff,
            directMeanAbsDiff: postReload.directMeanAbsDiff,
            fullFrame: postReload.fullFrame.directVsOffline,
            nonBlackPoints: postReload.nonBlackPoints,
          },
        }
      },
    })

    const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')
    const events = readLiveLogEvents(liveLogPath)
    const commandErrors = events.filter((e) => e.ev === 'command.error')
    const producerFails = events.filter((e) => e.ev === 'producer_fail')

    const effectsOk =
      session.result.effectFailures.length === 0 &&
      session.result.effectChangedCount === ALL_GPU_EFFECTS.length
    const transitionsOk =
      session.result.transitionFailures.length === 0 &&
      session.result.transitionDistinctCount === ALL_TRANSITIONS.length
    let parityOk = false
    try {
      const comboDirectLimits = { ...DIRECT_PARITY_LIMITS, maxTileMean: 0.085 }
      const comboExportLimits = { ...EXPORT_PARITY_LIMITS, maxP99: 0.13, maxTileMean: 0.1 }
      assertFullFrameParity(session.result.parityFrame20.fullFrame, 'combo-20 directVsOffline', comboDirectLimits)
      assertFullFrameParity(session.result.parityTransitionMid.fullFrame, 'combo-trans directVsOffline', comboDirectLimits)
      assertFullFrameParity(session.result.postReload.fullFrame, 'combo-20-reloaded directVsOffline', comboDirectLimits)
      assertFullFrameParity(session.result.exportParity.exportVsOffline, 'combo-20 exportVsOffline', comboExportLimits)
      assertFullFrameParity(session.result.exportParity.exportVsLive, 'combo-20 exportVsDirect', comboExportLimits)
      parityOk =
        session.result.parityFrame20.nonBlackPoints >= 15 &&
        session.result.parityTransitionMid.nonBlackPoints >= 15 &&
        session.result.postReload.nonBlackPoints >= 15
    } catch (parityErr) {
      console.error(String(parityErr))
      parityOk = false
    }
    const cleanHost =
      session.exitCode === 0 &&
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.exceptions.length === 0 &&
      commandErrors.length === 0 &&
      producerFails.length === 0

    const summary = {
      passed: Boolean(effectsOk && transitionsOk && parityOk && cleanHost),
      cleanHost,
      effectsOk,
      transitionsOk,
      parityOk,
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
  } finally {
    cleanupScratchDir(scratchDir)
  }
}

await main()
