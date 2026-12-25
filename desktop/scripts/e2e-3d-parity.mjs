#!/usr/bin/env node
// Live hidden CDP E2E parity check for Slice 1C:
// 1. glTF (.glb) generation, import via Media Library drop, timeline drop, 3D render, mesh-bounds
//    picking (hit inside projected mesh, miss on empty canvas outside bounds), and undo;
// 2. Camera Roll tool in Active Camera view (render changes + undo restores) and disabled state
//    with human tooltip/reason in Top inspection view;
// 3. Live Camera inspector numeric readouts updating BEFORE mouse-up during a 3D drag;
// 4. 3D Light added via UI, keyframed in inspector and by dragging (new keyframe written without
//    overwriting base value, preview changes, undo restores), plus locked-track refusal toast;
// 5. Particle emitter animated birth rate via UI keyframe diamond + value change (preview pixels
//    differ between low/high frames, undo restores);
// 6. Tracker Settings disclosure + reset + Effect Point target (disabled hint with no spatial
//    effect, enabled and bindable after adding Twirl).
//
// Needs `npm --prefix video-editor/desktop/apps/standalone run build`.
// Usage: node video-editor/desktop/scripts/e2e-3d-parity.mjs [--out-dir <dir>] [--only=gltf,roll,live,lights,particles,tracker]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  cleanupScratchDir,
  clickButtonByText,
  clickTestId,
  clickTimelineItem,
  dispatchOrThrow,
  seedSimpleWorkspace,
} from './e2e-parity-helpers.mjs'
import { assert, person, testId } from './e2e-person.mjs'
import {
  assertBuiltArtifacts,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const TRACK_VIDEO_FIXTURE = path.resolve(
  __dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const PROJECT_ID = 'parity-3d-1c'
const FPS = 30
const SAME = 0.0008
const CHANGED = 0.002

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-3d-parity-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  const only = argv.find((arg) => arg.startsWith('--only='))?.slice('--only='.length).split(',')
  return { outDir, wants: (part) => !only || only.includes(part) }
}

/**
 * Generates a minimal, spec-compliant glTF 2.0 binary (`.glb`) solid cube centered at the origin
 * spanning `[-half, +half]` on X/Y/Z with outward normals and a bright orange PBR material.
 */
function buildTestCubeGlb(half = 120) {
  const h = half
  // 6 faces x 4 vertices (positions + normals), 36 u16 indices
  const faces = [
    { n: [0, 0, 1], v: [[-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]] },
    { n: [0, 0, -1], v: [[h, -h, -h], [-h, -h, -h], [-h, h, -h], [h, h, -h]] },
    { n: [1, 0, 0], v: [[h, -h, h], [h, -h, -h], [h, h, -h], [h, h, h]] },
    { n: [-1, 0, 0], v: [[-h, -h, -h], [-h, -h, h], [-h, h, h], [-h, h, -h]] },
    { n: [0, 1, 0], v: [[-h, h, h], [h, h, h], [h, h, -h], [-h, h, -h]] },
    { n: [0, -1, 0], v: [[-h, -h, -h], [h, -h, -h], [h, -h, h], [-h, -h, h]] },
  ]
  const positions = []
  const normals = []
  const indices = []
  for (let f = 0; f < faces.length; f++) {
    const base = f * 4
    for (const vert of faces[f].v) {
      positions.push(...vert)
      normals.push(...faces[f].n)
    }
    indices.push(base, base + 1, base + 2, base, base + 2, base + 3)
  }

  const posBuf = Buffer.from(new Float32Array(positions).buffer)
  const normBuf = Buffer.from(new Float32Array(normals).buffer)
  const idxBuf = Buffer.from(new Uint16Array(indices).buffer)
  const binRaw = Buffer.concat([posBuf, normBuf, idxBuf])
  const binPad = (4 - (binRaw.length % 4)) % 4
  const binChunk = Buffer.concat([binRaw, Buffer.alloc(binPad, 0)])

  const gltf = {
    asset: { version: '2.0', generator: 'e2e-3d-parity' },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [{ name: 'TestCube', mesh: 0 }],
    meshes: [
      {
        name: 'CubeMesh',
        primitives: [{ attributes: { POSITION: 0, NORMAL: 1 }, indices: 2, material: 0 }],
      },
    ],
    materials: [
      {
        name: 'OrangeMat',
        doubleSided: true,
        pbrMetallicRoughness: {
          baseColorFactor: [0.95, 0.52, 0.14, 1.0],
          metallicFactor: 0.1,
          roughnessFactor: 0.45,
        },
        emissiveFactor: [0.35, 0.18, 0.04],
      },
    ],
    buffers: [{ byteLength: binRaw.length }],
    bufferViews: [
      { buffer: 0, byteOffset: 0, byteLength: posBuf.length, target: 34962 },
      { buffer: 0, byteOffset: posBuf.length, byteLength: normBuf.length, target: 34962 },
      { buffer: 0, byteOffset: posBuf.length + normBuf.length, byteLength: idxBuf.length, target: 34963 },
    ],
    accessors: [
      {
        bufferView: 0,
        componentType: 5126,
        count: 24,
        type: 'VEC3',
        min: [-h, -h, -h],
        max: [h, h, h],
      },
      { bufferView: 1, componentType: 5126, count: 24, type: 'VEC3' },
      { bufferView: 2, componentType: 5123, count: 36, type: 'SCALAR' },
    ],
  }

  const jsonRaw = Buffer.from(JSON.stringify(gltf), 'utf8')
  const jsonPad = (4 - (jsonRaw.length % 4)) % 4
  const jsonChunk = Buffer.concat([jsonRaw, Buffer.alloc(jsonPad, 0x20)])

  const totalLen = 12 + 8 + jsonChunk.length + 8 + binChunk.length
  const header = Buffer.alloc(12)
  header.writeUInt32LE(0x46546c67, 0) // "glTF"
  header.writeUInt32LE(2, 4)
  header.writeUInt32LE(totalLen, 8)

  const jsonHdr = Buffer.alloc(8)
  jsonHdr.writeUInt32LE(jsonChunk.length, 0)
  jsonHdr.writeUInt32LE(0x4e4f534a, 4) // "JSON"

  const binHdr = Buffer.alloc(8)
  binHdr.writeUInt32LE(binChunk.length, 0)
  binHdr.writeUInt32LE(0x004e4942, 4) // "BIN\0"

  return Buffer.concat([header, jsonHdr, jsonChunk, binHdr, binChunk])
}

function parity3dProject(id, trackVideoPath) {
  const track = (tid, order) => ({
    id: tid,
    name: `V${order + 1}`,
    order,
    kind: 'video',
    visible: true,
    muted: false,
    locked: false,
    solo: false,
    height: 48,
    volume: 0,
  })
  return {
    schemaVersion: '2.1',
    id,
    name: '3D Parity 1C',
    description: '',
    createdAt: 1,
    updatedAt: 1,
    revision: 1,
    metadata: { width: 1280, height: 720, fps: FPS, backgroundColor: '#1e222a' },
    media: { 'track-video': trackVideoPath },
    duration: 12,
    timeline: {
      tracks: [track('t0', 0), track('t1', 1), track('t2', 2), track('t3', 3)],
      items: [
        {
          id: 'stage-card',
          trackId: 't0',
          from: 0,
          durationInFrames: 150,
          label: 'Stage Card',
          type: 'shape',
          shapeType: 'rectangle',
          fillColor: '#4c84d4',
          transform: { x: 0, y: 0, width: 420, height: 240, rotation: 0, opacity: 1 },
          transform3d: {
            is3d: true,
            position: [0, 0, 140],
            scale: [100, 100, 100],
            anchor: [0, 0, 0],
            rotation: [0, 14, 0],
            orientation: [0, 0, 0],
          },
          material3d: {
            acceptsLights: true,
            castsShadows: false,
            receivesShadows: true,
            shadowStrength: 0.8,
            metallic: 0.05,
            roughness: 0.65,
            reflection: 0.0,
          },
        },
        {
          id: 'particle-layer',
          trackId: 't0',
          from: 150,
          durationInFrames: 150,
          label: 'Particle Emitter',
          type: 'shape',
          shapeType: 'rectangle',
          fillColor: '#1e222a',
          transform: { x: 0, y: 0, width: 200, height: 200, rotation: 0, opacity: 1 },
          transform3d: {
            is3d: true,
            position: [0, 0, 0],
            scale: [100, 100, 100],
            anchor: [0, 0, 0],
            rotation: [0, 0, 0],
            orientation: [0, 0, 0],
          },
          metadata: {
            particleSystem: {
              emitterShape: { kind: 'point' },
              emitterOrigin: [0, 0, 0],
              emitterDirection: [0, -1, 0],
              emitterSpreadDeg: 65,
              initialSpeed: 240,
              speedRandomness: 0.2,
              physics: {
                gravity: [0, 60, 0],
                drag: 0.05,
                turbulenceStrength: 0,
                turbulenceScale: 0.01,
                turbulenceSpeed: 0,
              },
              visual: {
                sizeOverLife: [[0, 26], [1, 18]],
                colorOverLife: [[0, [1, 0.9, 0.25, 1]], [1, [1, 0.4, 0.1, 0.8]]],
                spriteKind: 'softCircle',
                motionBlurStretch: 0,
                blendMode: 'additive',
              },
              seed: 42,
              birthRate: 2000,
              lifetimeSec: 2.0,
              lifetimeRandomness: 0.1,
              maxParticles: 25000,
              substepsPerFrame: 1,
            },
          },
        },
        {
          id: 'track-clip',
          trackId: 't0',
          from: 300,
          durationInFrames: 18,
          label: 'Tracker Target',
          type: 'video',
          mediaId: 'track-video',
          src: trackVideoPath,
          sourceStart: 0,
          sourceEnd: 18,
          sourceDuration: 90,
          sourceFps: FPS,
          speed: 1,
          transform: { x: 0, y: 0, width: 520, height: 300, rotation: 0, opacity: 1 },
        },
      ],
      transitions: [],
      markers: [],
      keyframes: [],
      compositions: [],
      cameras: [
        {
          id: 'cam-main',
          name: 'Camera 1',
          trackId: 't2',
          from: 0,
          durationInFrames: 360,
          mode: 'twoNode',
          position: [0, 0, -1200],
          pointOfInterest: [0, 0, 0],
          orientation: [0, 0, 0],
          rotation: [0, 0, 0],
          focalLengthMm: 36,
          filmSizeMm: 36,
          zoomPx: 1280,
          nearPlane: 20,
          farPlane: 30000,
          enabled: true,
        },
      ],
      lights: [
        {
          id: 'light-amb',
          name: 'Ambient Fill',
          trackId: 't3',
          from: 0,
          durationInFrames: 360,
          kind: 'ambient',
          color: [1, 1, 1],
          intensity: 0.35,
          position: [0, 0, 0],
          target: [0, 0, 0],
          direction: [0, 0, 1],
          falloff: 'none',
          radius: 500,
          falloffDistance: 1000,
          coneAngleDeg: 55,
          coneFeather: 0.25,
          castsShadows: false,
          shadowDarkness: 0.85,
          shadowDiffusion: 1,
          shadowBias: 0.002,
          shadowResolution: 1024,
          shadowLightSize: 24,
          shadowFitCamera: true,
          enabled: true,
        },
      ],
    },
  }
}

function seed(workspace, scratch) {
  const trackVideoPath = path.join(scratch, 'track-target.mp4')
  fs.copyFileSync(TRACK_VIDEO_FIXTURE, trackVideoPath)
  const project = parity3dProject(PROJECT_ID, trackVideoPath)
  seedSimpleWorkspace(workspace, project, [
    {
      id: 'track-video',
      fileName: 'track-target.mp4',
      filePath: trackVideoPath,
      mimeType: 'video/mp4',
      duration: 3,
      width: 256,
      height: 144,
      fps: FPS,
    },
  ])
}

async function captureWindowPng(cdp, outDir, name) {
  const file = path.join(outDir, `${name}.png`)
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  fs.writeFileSync(file, Buffer.from(shot.data, 'base64'))
  return file
}

async function selectNothing(cdp, me) {
  const { x, y, w } = await me.locate('[data-engine-preview]')
  await cdp.click(x - w * 0.44, y - w * 0.22, 1)
  await sleep(150)
}

/** 1. Generate valid .glb, import via Media Library drop, drop on timeline, verify render, mesh picking & undo. */
async function checkGltf(cdp, me, scratch, outDir) {
  await me.seek(20)
  await selectNothing(cdp, me)
  const glbPath = path.join(scratch, 'hero-cube.glb')
  fs.writeFileSync(glbPath, buildTestCubeGlb(120))

  // Drop the .glb file from disk into the Media Library drop container via CDP Input.dispatchDragEvent.
  const dropBox = await waitFor('media library drop zone', () =>
    cdp.evalValue(`(() => {
      const container = [...document.querySelectorAll('div')].find((el) => {
        const cls = typeof el.className === 'string' ? el.className : ''
        return cls.includes('overflow-y-auto') && cls.includes('[scrollbar-gutter:stable]')
      })
      if (!container) return null
      const r = container.getBoundingClientRect()
      return r.width > 50 && r.height > 50 ? { x: r.left + r.width / 2, y: r.top + Math.min(120, r.height / 2) } : null
    })()`),
  )
  const dragData = { items: [], files: [glbPath], dragOperationsMask: 1 }
  await cdp.send('Input.dispatchDragEvent', { type: 'dragEnter', x: dropBox.x, y: dropBox.y, data: dragData })
  await cdp.send('Input.dispatchDragEvent', { type: 'dragOver', x: dropBox.x, y: dropBox.y, data: dragData })
  await cdp.send('Input.dispatchDragEvent', { type: 'drop', x: dropBox.x, y: dropBox.y, data: dragData })

  await waitFor('imported hero-cube.glb card in media library', () =>
    cdp.evalValue(`(() => {
      const card = [...document.querySelectorAll('[data-testid="media-card"]')].find((el) =>
        (el.textContent || '').includes('hero-cube.glb')
      )
      return Boolean(card)
    })()`),
  )

  const beforeDrop = await me.picture('gltf-before-drop')
  const revBefore = await me.revision()

  // Drag the imported glTF card onto track t1 using HTML5 drag events (real MediaCard onDragStart + TimelineTrack onDrop).
  await cdp.evalValue(`(() => {
    const card = [...document.querySelectorAll('[data-testid="media-card"]')].find((el) =>
      (el.textContent || '').includes('hero-cube.glb')
    )
    const track = document.querySelector('[data-timeline-drop-target="true"][data-track-id="t1"]')
    if (!card || !track) throw new Error('missing media card or track t1 drop target')
    const tr = track.getBoundingClientRect()
    const dt = new DataTransfer()
    card.dispatchEvent(new DragEvent('dragstart', { bubbles: true, cancelable: true, dataTransfer: dt }))
    const dropX = tr.left + 8
    const dropY = tr.top + tr.height / 2
    track.dispatchEvent(new DragEvent('dragenter', { bubbles: true, cancelable: true, clientX: dropX, clientY: dropY, dataTransfer: dt }))
    track.dispatchEvent(new DragEvent('dragover', { bubbles: true, cancelable: true, clientX: dropX, clientY: dropY, dataTransfer: dt }))
    track.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, clientX: dropX, clientY: dropY, dataTransfer: dt }))
    card.dispatchEvent(new DragEvent('dragend', { bubbles: true, cancelable: true, dataTransfer: dt }))
  })()`)

  await waitFor('gltf item added to session', async () => (await me.revision()) > revBefore)
  const gltfItem = await waitFor('gltf item in timeline', async () => {
    const tl = await me.timeline()
    return tl.items.find((i) => i.type === 'gltf' || i.type === 'gltfModel') ?? null
  })
  if (20 < gltfItem.from || 20 >= gltfItem.from + gltfItem.durationInFrames) {
    await me.seek(gltfItem.from + 10)
  }
  const afterDrop = await me.newPicture('gltf-after-drop', beforeDrop)
  const renderDiff = await me.difference(beforeDrop, afterDrop)
  assert(renderDiff > CHANGED, 'dropped glTF model renders in 3D preview', renderDiff)

  // Verify the glTF layer outline is projected from mesh bounds (strictly smaller than the full preview canvas).
  const previewBox = await cdp.evalValue(`(() => {
    const r = document.querySelector('[data-engine-preview]').getBoundingClientRect()
    return { left: r.left, top: r.top, width: r.width, height: r.height }
  })()`)
  const outline = await waitFor('gltf projected outline', () => me.outline(gltfItem.id))
  assert(outline.length >= 3, 'gltf outline has at least 3 hull points', outline)
  const xs = outline.map((p) => p[0])
  const ys = outline.map((p) => p[1])
  const minX = Math.min(...xs)
  const maxX = Math.max(...xs)
  const minY = Math.min(...ys)
  const maxY = Math.max(...ys)
  const hullW = maxX - minX
  const hullH = maxY - minY
  assert(
    hullW < previewBox.width * 0.75 && hullH < previewBox.height * 0.75,
    'gltf outline matches projected mesh bounds rather than full canvas',
    { hullW, hullH, previewBox },
  )

  // Click empty canvas OUTSIDE the mesh bounds -> glTF must NOT be picked.
  const emptyX = previewBox.left + 20
  const emptyY = previewBox.top + 20
  assert(emptyX < minX - 10 || emptyY < minY - 10, 'empty click point is outside mesh hull', {
    emptyX,
    emptyY,
    minX,
    minY,
  })
  await cdp.click(emptyX, emptyY, 1)
  await sleep(200)
  const selectedOutside = await me.selected3d()
  assert(!selectedOutside.includes(gltfItem.id), 'clicking outside mesh bounds does not pick glTF', selectedOutside)

  // Click INSIDE the mesh bounds -> glTF IS picked and GltfMaterialPanel appears in 3D & VFX tab.
  const hitX = (minX + maxX) / 2
  const hitY = (minY + maxY) / 2
  await cdp.click(hitX, hitY, 1)
  await waitFor('gltf picked by mesh bounds', async () => (await me.selected3d()).includes(gltfItem.id))
  await clickTestId(cdp, 'clip-tab-vfx3d')
  await me.locate(testId('scene3d-gltf-panel'))
  const screenshot = await captureWindowPng(cdp, outDir, '01-gltf-picked-3d-viewport')

  // Undo removes the glTF model and restores the preview picture.
  await me.oneEdit('undo gltf drop', me.undo)
  const afterUndo = await me.newPicture('gltf-after-undo', afterDrop)
  const undoDiff = await me.difference(beforeDrop, afterUndo)
  assert(undoDiff < SAME, 'undoing glTF drop restores pre-drop picture', undoDiff)
  const remaining = (await me.timeline()).items.filter((i) => i.type === 'gltf' || i.type === 'gltfModel')
  assert(remaining.length === 0, 'undo removes glTF item from timeline', remaining)

  return { renderDiff, hullW: Math.round(hullW), hullH: Math.round(hullH), screenshot }
}

/** 2. Camera Roll tool in camera view + disabled tooltip/reason in Top inspection view. */
async function checkRoll(cdp, me, outDir) {
  await me.seek(20)
  await clickTimelineItem(cdp, 'stage-card')
  await me.locate(testId('scene3d-nav-roll'))

  const beforeRoll = await me.picture('roll-before')
  const { x, y } = await me.locate('[data-engine-preview]')
  await me.click(testId('scene3d-nav-roll'))
  await me.oneEdit('camera roll drag', () => me.drag(x, y + 30, 120, 0))
  const afterRoll = await me.newPicture('roll-after', beforeRoll)
  const shotCam = await captureWindowPng(cdp, outDir, '02-roll-toolbar-active-camera')
  const rollDiff = await me.difference(beforeRoll, afterRoll)
  assert(rollDiff > CHANGED, 'rolling camera changes preview pixels', rollDiff)
  const camAfter = (await me.timeline()).cameras[0]
  assert(Math.abs(camAfter.rotation[2]) > 5, 'camera roll writes Rotation Z', camAfter.rotation)

  await me.oneEdit('undo camera roll', me.undo)
  const undoneRoll = await me.newPicture('roll-undone', afterRoll)
  assert((await me.difference(beforeRoll, undoneRoll)) < SAME, 'undoing roll restores picture')
  assert(Math.abs((await me.timeline()).cameras[0].rotation[2]) < 1e-4, 'undoing roll restores Rotation Z')
  await me.click(testId('scene3d-nav-roll'))

  // Switch to Top inspection view and confirm Roll is disabled with translated tooltip/reason.
  await me.pick(testId('scene3d-view-select'), 'top')
  const topState = await waitFor('roll disabled in top view', () =>
    cdp.evalValue(`(() => {
      const btn = document.querySelector('[data-testid="scene3d-nav-roll"]')
      if (!btn || btn.getAttribute('aria-disabled') !== 'true') return null
      return {
        ariaDisabled: btn.getAttribute('aria-disabled'),
        title: btn.getAttribute('title') ?? '',
        ariaLabel: btn.getAttribute('aria-label') ?? '',
      }
    })()`),
  )
  assert(
    /camera/i.test(topState.title) && /roll/i.test(topState.title),
    'disabled Roll button explains switching to camera view',
    topState,
  )
  const rollBtnBox = await me.locate(testId('scene3d-nav-roll'))
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: rollBtnBox.x, y: rollBtnBox.y })
  await sleep(300)
  const shotTop = await captureWindowPng(cdp, outDir, '03-roll-toolbar-top-view')

  await me.pick(testId('scene3d-view-select'), 'activeCamera')
  return { rollDiff, topTooltip: topState.title, screenshots: [shotCam, shotTop] }
}

/** 3. Drag camera and verify Camera inspector numeric readouts update LIVE before mouse-up. */
async function checkLiveReadout(cdp, me) {
  await me.seek(20)
  await clickTimelineItem(cdp, 'stage-card')
  await clickTestId(cdp, 'clip-tab-vfx3d')
  await me.locate(testId('scene3d-cam-pos-x'))

  const startX = await me.shown(testId('scene3d-cam-pos-x'))
  const startRev = await me.revision()
  const { x, y } = await me.locate('[data-engine-preview]')
  await me.click(testId('scene3d-nav-pan'))

  let midX1 = startX
  let midX2 = startX
  let revMid1 = -1
  let revMid2 = -1
  await me.oneEdit('live multi-step pan drag', async () => {
    const startMouseX = x
    const startMouseY = y + 30
    await cdp.send('Input.dispatchMouseEvent', {
      type: 'mousePressed',
      x: startMouseX,
      y: startMouseY,
      button: 'left',
      buttons: 1,
      clickCount: 1,
    })
    // Step 1: intermediate continuous drag moves while button remains held down
    for (let i = 1; i <= 5; i += 1) {
      await cdp.send('Input.dispatchMouseEvent', {
        type: 'mouseMoved',
        x: startMouseX + (60 * i) / 5,
        y: startMouseY + (20 * i) / 5,
        button: 'left',
        buttons: 1,
      })
      await sleep(16)
    }
    midX1 = await waitFor('first intermediate live camera pos X', async () => {
      const val = await me.shown(testId('scene3d-cam-pos-x'))
      return Number.isFinite(val) && Math.abs(val - startX) > 10 ? val : null
    })
    revMid1 = await me.revision()

    // Step 2: continue dragging further without releasing mouse -> readout advances again LIVE
    for (let i = 1; i <= 6; i += 1) {
      await cdp.send('Input.dispatchMouseEvent', {
        type: 'mouseMoved',
        x: startMouseX + 60 + (100 * i) / 6,
        y: startMouseY + 20 + (35 * i) / 6,
        button: 'left',
        buttons: 1,
      })
      await sleep(16)
    }
    midX2 = await waitFor('second intermediate live camera pos X', async () => {
      const val = await me.shown(testId('scene3d-cam-pos-x'))
      return Number.isFinite(val) && Math.abs(val - midX1) > 20 ? val : null
    })
    revMid2 = await me.revision()

    await cdp.send('Input.dispatchMouseEvent', {
      type: 'mouseReleased',
      x: startMouseX + 160,
      y: startMouseY + 55,
      button: 'left',
      buttons: 0,
      clickCount: 1,
    })
  })
  assert(
    revMid1 === startRev && revMid2 === startRev,
    'camera readout updated live across multiple steps BEFORE commit/mouse-up',
    { startRev, revMid1, revMid2, startX, midX1, midX2 },
  )

  await me.click(testId('scene3d-nav-pan'))
  await me.oneEdit('undo live pan drag', me.undo)
  const { val: restoredX } = await waitFor('restored camera pos X', async () => {
    const val = await me.shown(testId('scene3d-cam-pos-x'))
    return Math.abs(val - startX) < 0.5 ? { val } : null
  })
  return { startX, midX1, midX2, restoredX }
}

/** 4. 3D light keyframes (inspector + drag), undo, and locked-track refusal. */
async function checkLights(cdp, me, outDir) {
  await me.seek(10)
  await clickTimelineItem(cdp, 'stage-card')
  await clickTestId(cdp, 'clip-tab-vfx3d')
  await me.oneEdit('add 3D light', () => me.click(testId('scene3d-add-light-btn')))
  await waitFor('new light inspector rendered', () =>
    cdp.evalValue(`(() => {
      const panels = document.querySelectorAll('[data-testid="scene3d-light-inspector"]')
      if (panels.length < 2) return false
      panels[panels.length - 1].setAttribute('data-e2e', 'key-light')
      return true
    })()`),
  )
  const own = '[data-e2e="key-light"] '

  const lightsNow = (await me.timeline()).lights
  const light = lightsNow[lightsNow.length - 1]
  assert(Boolean(light) && light.id !== 'light-amb', 'new key light added to timeline', lightsNow)
  const baseIntensity = light.intensity
  const basePosX = light.position[0]

  // Click lightIntensity keyframe diamond at frame 10.
  const intensityDiamond = `${own}[data-testid="keyframe-toggle"][data-keyframe-property="lightIntensity"]`
  await me.oneEdit('key light intensity at frame 10', () => me.click(intensityDiamond))
  const shotLight = await captureWindowPng(cdp, outDir, '04-light-inspector-diamonds')

  // Seek to frame 40 and change intensity in inspector -> writes keyframe at frame 40, base untouched.
  await me.seek(40)
  const beforeInt = await me.picture('light-int-before')
  await me.oneEdit('edit keyed light intensity at frame 40', () => me.type(`${own}${testId('light-intensity-input')}`, 4.5))
  const afterInt = await me.newPicture('light-int-after', beforeInt)
  const intDiff = await me.difference(beforeInt, afterInt)
  assert(intDiff > CHANGED, 'keyed light intensity change is seen in preview', intDiff)

  const intKeys = await me.lane(light.id, 'lightIntensity')
  assert(
    intKeys.some((k) => k.frame === 40 && Math.abs(k.value - 4.5) < 1e-3),
    'editing keyed light writes a keyframe at frame 40',
    intKeys,
  )
  const storedAfterInt = (await me.timeline()).lights.find((l) => l.id === light.id)
  assert(
    Math.abs(storedAfterInt.intensity - baseIntensity) < 1e-6,
    'keyed light edit does not silently overwrite base intensity',
    { baseIntensity, stored: storedAfterInt.intensity },
  )

  // Undo restores both keyframes and preview picture.
  await me.oneEdit('undo keyed light intensity edit', me.undo)
  const undoneInt = await me.newPicture('light-int-undone', afterInt)
  assert((await me.difference(beforeInt, undoneInt)) < SAME, 'undo restores light intensity picture')
  assert(
    !(await me.lane(light.id, 'lightIntensity')).some((k) => k.frame === 40),
    'undo removes frame 40 intensity keyframe',
  )

  // Key light X at frame 10, seek to frame 40, boost intensity so light motion is crisp in Custom View 1,
  // then drag light handle -> writes key on X without overwriting base position.
  await me.seek(10)
  const xDiamond = `${own}[data-testid="keyframe-toggle"][data-keyframe-property="x"]`
  await me.oneEdit('key light X at frame 10', () => me.click(xDiamond))
  await me.seek(40)
  await me.oneEdit('boost keyed light intensity before drag', () =>
    me.type(`${own}${testId('light-intensity-input')}`, 8.0),
  )
  await me.pick(testId('scene3d-view-select'), 'customView1')
  const handle = await me.locate(`[data-testid="scene3d-light-handle"][data-object-id="${light.id}"]`)
  const beforeDrag = await me.picture('light-drag-before')
  await me.oneEdit('drag keyed light handle', () => me.drag(handle.x, handle.y, 240, 110))
  const afterDrag = await me.newPicture('light-drag-after', beforeDrag)
  const dragDiff = await me.difference(beforeDrag, afterDrag)
  assert(dragDiff > CHANGED, 'dragging keyed light changes preview', dragDiff)
  const xKeys = await me.lane(light.id, 'x')
  assert(xKeys.some((k) => k.frame === 40), 'dragging keyed light writes keyframe on X at frame 40', xKeys)
  const storedAfterDrag = (await me.timeline()).lights.find((l) => l.id === light.id)
  assert(
    Math.abs(storedAfterDrag.position[0] - basePosX) < 1e-6,
    'dragging keyed light does not overwrite base position X',
  )

  await me.oneEdit('undo keyed light drag', me.undo)
  const undoneDrag = await me.newPicture('light-drag-undone', afterDrag)
  assert((await me.difference(beforeDrag, undoneDrag)) < SAME, 'undo restores light drag picture')
  await me.pick(testId('scene3d-view-select'), 'activeCamera')

  // Lock the light's track and confirm inspector edit is refused cleanly with a human message.
  const tagKeyLight = () =>
    waitFor('key light inspector mounted', () =>
      cdp.evalValue(`(() => {
        const panels = document.querySelectorAll('[data-testid="scene3d-light-inspector"]')
        if (panels.length < 2) return false
        panels[panels.length - 1].setAttribute('data-e2e', 'key-light')
        return true
      })()`),
    )
  const tlNow = await me.timeline()
  const lightTrackId = tlNow.lights.find((l) => l.id === light.id).trackId
  await dispatchOrThrow(cdp, {
    op: 'setTracks',
    tracks_json: JSON.stringify(tlNow.tracks.map((tr) => (tr.id === lightTrackId ? { ...tr, locked: true } : tr))),
  })
  await tagKeyLight()
  const lockedRev = await me.revision()
  await me.type(`${own}${testId('light-intensity-input')}`, 2.2)
  const lockMsg = await waitFor('locked light track refusal toast', () =>
    cdp.evalValue(`document.querySelector('[data-sonner-toast]')?.textContent ?? null`),
  )
  assert(
    /locked/i.test(lockMsg) && !/[{}]|invalid command/.test(lockMsg),
    'locked light refusal is a plain human message',
    lockMsg,
  )
  await sleep(400)
  assert((await me.revision()) === lockedRev, 'locked light edit does not mutate session')

  // Unlock track, dismiss refusal toast, and clean up light.
  await dispatchOrThrow(cdp, {
    op: 'setTracks',
    tracks_json: JSON.stringify(tlNow.tracks.map((tr) => ({ ...tr, locked: false }))),
  })
  await cdp.evalValue(`document.querySelector('[data-sonner-toast] button')?.click()`)
  await tagKeyLight()
  await me.oneEdit('remove test light', () => me.click(`${own}${testId('light-remove-button')}`))
  return { intDiff, dragDiff, lockMsg, screenshot: shotLight }
}

/** 5. Animate particle birth rate via UI diamond + value change, verify pixels differ & undo restores. */
async function checkParticles(cdp, me, outDir) {
  // At frame 165, capture the particle inspector with a live burst and active Birth Rate diamond.
  await me.seek(165)
  await clickTimelineItem(cdp, 'particle-layer')
  await clickTestId(cdp, 'clip-tab-vfx3d')
  await me.locate(testId('particle-emitter-inspector'))
  await me.locate(
    '[data-testid="particle-emitter-inspector"] [data-testid="keyframe-toggle"][data-keyframe-property="particleColor"]',
  )
  const birthDiamond =
    '[data-testid="particle-emitter-inspector"] [data-testid="keyframe-toggle"][data-keyframe-property="particleBirthRate"]'
  const colorDiamond =
    '[data-testid="particle-emitter-inspector"] [data-testid="keyframe-toggle"][data-keyframe-property="particleColor"]'
  await me.oneEdit('key particle birth rate at frame 165', () => me.click(birthDiamond))
  const shotParticles = await captureWindowPng(cdp, outDir, '05-particle-inspector-diamonds')
  await me.oneEdit('undo showcase birth rate keyframe', me.undo)

  // Scroll to Color Over Life, key particleColor, confirm particles stay visible (compared to empty
  // birthRate=0 frame later) and undo restores exact pre-key picture.
  await cdp.evalValue(`document.querySelector('[data-testid="particle-color-ramp-section"]')?.scrollIntoView({ block: 'center', behavior: 'instant' })`)
  const beforeColorKey = await me.picture('particles-color-before')
  await me.oneEdit('key particle color at frame 165', () => me.click(colorDiamond))
  const colorKeyState = await waitFor('particleColor diamond active', () =>
    cdp.evalValue(`document.querySelector('[data-testid="particle-emitter-inspector"] [data-testid="keyframe-toggle"][data-keyframe-property="particleColor"]')?.getAttribute('data-keyframe-state') === 'active' ? 'active' : null`),
  )
  assert(colorKeyState === 'active', 'particleColor diamond lights up active')
  const afterColorKey = await me.newPicture('particles-color-after', beforeColorKey)
  const shotParticleColor = await captureWindowPng(cdp, outDir, '05b-particle-color-diamond')
  await me.oneEdit('undo particle color keyframe', me.undo)
  const undoneColorPic = await me.newPicture('particles-color-undone', afterColorKey)
  assert(
    (await me.difference(beforeColorKey, undoneColorPic)) < SAME,
    'undoing particleColor keyframe restores exact pre-key pixels',
  )
  const undoneColorState = await waitFor('particleColor diamond reset after undo', () =>
    cdp.evalValue(`document.querySelector('[data-testid="particle-emitter-inspector"] [data-testid="keyframe-toggle"][data-keyframe-property="particleColor"]')?.getAttribute('data-keyframe-state') === 'ready' ? 'ready' : null`),
  )
  assert(undoneColorState === 'ready', 'undoing particleColor keyframe restores diamond state')

  // At frame 155 (relative frame 5), key birthRate and set it to 0 via the birthRate slider thumb.
  await me.seek(155)
  await me.oneEdit('key particle birth rate at frame 155', () => me.click(birthDiamond))

  const sliderThumb = '[data-testid="particle-birth-rate-slider"] [role="slider"]'
  await me.oneEdit('set particle birth rate low at frame 155', async () => {
    await me.click(sliderThumb)
    await me.shortcut('Home', 36)
  })
  const keysAfterLow = await me.lane('particle-layer', 'particleBirthRate')
  assert(
    keysAfterLow.some((k) => k.frame === 5 && k.value === 0),
    'particleBirthRate keyframe at rel frame 5 set to 0',
    keysAfterLow,
  )

  // Seek to frame 195 (relative frame 45) — with birthRate 0, capture baseline empty picture.
  await me.seek(195)
  const lowPic = await me.picture('particles-low')
  const colorKeyVisibleDiff = await me.difference(lowPic, afterColorKey)
  assert(
    colorKeyVisibleDiff > CHANGED,
    'keyed particleColor frame renders visible particles (not vanished alpha=0)',
    colorKeyVisibleDiff,
  )

  // At frame 180 (relative frame 30), push birthRate high via slider End key.
  await me.seek(180)
  await me.oneEdit('set particle birth rate high at frame 180', async () => {
    await me.click(sliderThumb)
    await me.shortcut('End', 35)
  })
  const keysAfterHigh = await me.lane('particle-layer', 'particleBirthRate')
  assert(
    keysAfterHigh.some((k) => k.frame === 30 && k.value >= 10000),
    'particleBirthRate keyframe at rel frame 30 set high',
    keysAfterHigh,
  )

  // Seek back to frame 195 -> high burst produces unmistakably different pixels than lowPic!
  await me.seek(195)
  const highPic = await me.newPicture('particles-high', lowPic)
  const particleDiff = await me.difference(lowPic, highPic)
  assert(particleDiff > CHANGED, 'animated particle birthRate changes rendered pixels', particleDiff)

  // Undo high birthRate keyframe -> pixels at frame 195 return to lowPic!
  await me.oneEdit('undo high particle birth rate', me.undo)
  const undonePic = await me.newPicture('particles-undone', highPic)
  const undoDiff = await me.difference(lowPic, undonePic)
  assert(undoDiff < SAME, 'undoing particle birthRate restores exact frame pixels', undoDiff)

  return { particleDiff, undoDiff, colorKeyVisibleDiff, screenshots: [shotParticles, shotParticleColor] }
}

/** 6. Tracker Settings (DraftNumberField multi-digit), reset, Effect Point target & real Track+Apply. */
async function checkTracker(cdp, me, outDir) {
  await me.seek(302)
  await clickTimelineItem(cdp, 'track-clip')
  await clickTestId(cdp, 'clip-tab-vfx3d')
  await clickButtonByText(cdp, '^Tracker$', 'Tracker section')
  await me.click(testId('vfx-toggle-tracker2d-btn'))
  await me.locate(testId('tracker-controls-bar'))

  // Expand Settings disclosure, type multi-digit Search radius (48) & RANSAC iterations (256), then reset.
  await me.click(testId('tracker-settings-toggle'))
  await me.locate(testId('tracker-settings-panel'))
  await me.type(testId('tracker-setting-search-radius'), 48)
  assert(
    (await me.shown(testId('tracker-setting-search-radius'))) === 48,
    'multi-digit Search radius 48 commits without mid-keystroke clamping',
  )
  await me.click(testId('tracker-mode-planar'))
  await me.locate(testId('tracker-setting-ransac-iterations'))
  await me.type(testId('tracker-setting-ransac-iterations'), 256)
  assert(
    (await me.shown(testId('tracker-setting-ransac-iterations'))) === 256,
    'multi-digit RANSAC iterations 256 commits cleanly',
  )
  await me.click(testId('tracker-mode-point'))
  await me.click(testId('tracker-settings-reset'))
  await waitFor(
    'search radius reset to 32',
    async () => (await me.shown(testId('tracker-setting-search-radius'))) === 32,
  )

  // Choose Effect Point with no spatial effects -> dropdown disabled + clear hint + disabled Apply tooltip.
  await me.pick(testId('tracker-bind-target'), 'effect-point')
  const disabledState = await waitFor('effect-point disabled state', () =>
    cdp.evalValue(`(() => {
      const sel = document.querySelector('[data-testid="tracker-effect-target"]')
      const hint = document.querySelector('[data-testid="tracker-effect-target-hint"]')
      const applyWrap = document.querySelector('[data-testid="tracker-apply-wrapper"]')
      const applyBtn = document.querySelector('[data-testid="tracker-apply"]')
      if (!sel || !hint || !applyWrap || !applyBtn) return null
      sel.scrollIntoView({ block: 'center', behavior: 'instant' })
      return {
        disabled: sel.disabled,
        hint: hint.textContent?.trim() ?? '',
        applyDisabled: applyBtn.disabled,
        applyReason: applyWrap.getAttribute('title') ?? '',
      }
    })()`),
  )
  assert(disabledState.disabled === true, 'effect target select disabled with no spatial effects', disabledState)
  assert(/twirl|bulge/i.test(disabledState.hint), 'empty hint guides user to add Twirl/Bulge', disabledState)
  assert(
    disabledState.applyDisabled === true && /twirl|bulge|effect/i.test(disabledState.applyReason),
    'disabled Apply explains missing compatible effect',
    disabledState,
  )
  const shotDisabled = await captureWindowPng(cdp, outDir, '06-tracker-settings-effect-point-disabled')

  // Add Twirl via the Effects tab UI.
  await clickTestId(cdp, 'clip-tab-effects')
  await clickButtonByText(cdp, '^Add Effect$', 'Add Effect')
  const searchInput = await waitFor('effect search input', () =>
    cdp.evalValue(`(() => {
      const el = [...document.querySelectorAll('input[placeholder*="effect" i]')].find((i) => {
        const r = i.getBoundingClientRect()
        return r.width > 0 && r.height > 0
      })
      if (!el) return null
      el.setAttribute('data-e2e-fx-search', '1')
      return '[data-e2e-fx-search="1"]'
    })()`),
  )
  await me.write(searchInput, 'Twirl')
  await me.oneEdit('add Twirl effect', () => clickButtonByText(cdp, '^Twirl$', 'Twirl'))

  // Switch back to 3D & VFX tab -> Effect Point dropdown enabled with Twirl, Apply explains tracking first.
  await clickTestId(cdp, 'clip-tab-vfx3d')
  const enabledState = await waitFor('effect-point enabled with Twirl', () =>
    cdp.evalValue(`(() => {
      const sel = document.querySelector('[data-testid="tracker-effect-target"]')
      const hint = document.querySelector('[data-testid="tracker-effect-target-hint"]')
      const applyWrap = document.querySelector('[data-testid="tracker-apply-wrapper"]')
      if (!sel || sel.disabled || hint || !applyWrap) return null
      sel.scrollIntoView({ block: 'center', behavior: 'instant' })
      return {
        disabled: sel.disabled,
        value: sel.value,
        options: [...sel.options].map((o) => o.textContent?.trim() ?? ''),
        applyReasonBeforeTrack: applyWrap.getAttribute('title') ?? '',
      }
    })()`),
  )
  assert(
    enabledState.options.some((opt) => /twirl/i.test(opt)),
    'effect target dropdown lists Twirl',
    enabledState,
  )
  assert(
    /track/i.test(enabledState.applyReasonBeforeTrack),
    'disabled Apply explains tracking at least one frame before applying',
    enabledState,
  )

  // Click real Track Forward button to run Rust optical-flow point tracking on the video clip.
  await me.click(testId('tracker-track-forward'))
  await waitFor(
    'tracker-apply enabled after real Track Forward completes',
    () =>
      cdp.evalValue(`(() => {
        const btn = document.querySelector('[data-testid="tracker-apply"]')
        return btn && !btn.disabled ? true : null
      })()`),
    20000,
  )
  const shotEnabled = await captureWindowPng(cdp, outDir, '07-tracker-settings-effect-point-enabled')

  // Click the real Apply button (exercising handleApply2D -> applyPointTrack) and verify normalized 0..1 keyframes!
  const effectId = enabledState.value
  await me.oneEdit('click real tracker Apply for Twirl effect point', () => me.click(testId('tracker-apply')))
  const cxKeys = await me.lane('track-clip', `effect:gpu-twirl:${effectId}:centerX`)
  const cyKeys = await me.lane('track-clip', `effect:gpu-twirl:${effectId}:centerY`)
  assert(
    cxKeys.length >= 2 &&
      cyKeys.length >= 2 &&
      cxKeys.every((k) => k.value >= 0 && k.value <= 1) &&
      cyKeys.every((k) => k.value >= 0 && k.value <= 1),
    'real Apply writes normalized 0..1 keyframes on Twirl centerX/centerY',
    { cxKeys, cyKeys },
  )

  return {
    disabledHint: disabledState.hint,
    applyReasonNoEffect: disabledState.applyReason,
    applyReasonBeforeTrack: enabledState.applyReasonBeforeTrack,
    enabledOptions: enabledState.options,
    trackedKeyCount: cxKeys.length,
    screenshots: [shotDisabled, shotEnabled],
  }
}

async function main() {
  const { outDir, wants } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-3d-parity-'))
  const dirs = Object.fromEntries(['user', 'workspace', 'cache'].map((n) => [n, path.join(scratch, n)]))
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir)
  seed(dirs.workspace, scratch)

  const report = {}
  try {
    await withElectronSession({
      userDataDir: dirs.user,
      workspaceDir: dirs.workspace,
      cacheDir: dirs.cache,
      outDir,
      run: async (cdp, liveLog) => {
        await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true })
        const me = person(cdp, outDir)
        try {
          await openProjectFromDashboard(cdp, PROJECT_ID)
          await waitForEditorReady(cdp, liveLog)
          await me.locate(testId('scene3d-nav-roll'))
          await sleep(1000)

          for (const [part, fn] of [
            ['gltf', () => checkGltf(cdp, me, scratch, outDir)],
            ['roll', () => checkRoll(cdp, me, outDir)],
            ['live', () => checkLiveReadout(cdp, me)],
            ['lights', () => checkLights(cdp, me, outDir)],
            ['particles', () => checkParticles(cdp, me, outDir)],
            ['tracker', () => checkTracker(cdp, me, outDir)],
          ]) {
            if (!wants(part)) continue
            report[part] = await fn()
            console.log(`${part}: ok`)
          }
        } catch (error) {
          await captureWindowPng(cdp, outDir, 'failure').catch(() => {})
          throw error
        }
      },
    })
    report.passed = true
  } finally {
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    cleanupScratchDir(scratch)
  }
  console.log(JSON.stringify(report, null, 2))
}

main().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
