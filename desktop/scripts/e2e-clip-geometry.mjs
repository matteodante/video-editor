// Compare visible video bounds with the handle while the pointer is still down.
// The clip has an existing crop lane so replaying the old keyframe is observable.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts, findEditorCli, openProjectFromDashboard, sleep,
  waitFor, waitForEditorReady, withElectronSession,
} from './e2e-smoke.mjs'
import {
  assertFullFrameParity, captureDirectPreviewPng, cleanupScratchDir, clickBackToProjects, clickTestId,
  compareFrameParity, comparePngFullFrame, exportAndExtractFrames, EXPORT_PARITY_LIMITS,
  findFfmpeg, getLiveSessionProject, LIVE_PARITY_LIMITS, saveAndWaitRevision,
  seedSimpleWorkspace, verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const id = 'clip-geometry'
const cmd = process.platform === 'darwin' ? 4 : 2
const arg = process.argv.indexOf('--out-dir')
const outDir = path.resolve(arg < 0 ? path.join(os.tmpdir(), id + '-' + Date.now()) : process.argv[arg + 1])
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-geometry-'))
const workspaceDir = path.join(scratch, 'workspace')
const projectSavePath = path.join(workspaceDir, 'projects', id, 'project.json')
const fixture = path.join(scratch, 'orange.mp4')
const mediaArgs = ['media=' + fixture]

function seed() {
  const child = { x: 0, y: 0, width: 100, height: 50, rotation: 0 }
  const parent = { x: 0, y: 0, width: 200, height: 100, rotation: 0 }
  execFileSync(findFfmpeg(), ['-f', 'lavfi', '-i', 'color=c=0xff8020:s=640x360:r=30:d=2',
    '-pix_fmt', 'yuv420p', '-c:v', 'libx264', fixture], { stdio: 'pipe' })
  seedSimpleWorkspace(workspaceDir, {
    schemaVersion: '2.1', id, name: 'Clip geometry', createdAt: Date.now(), updatedAt: Date.now(),
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#000000' },
    timeline: {
      tracks: [
        { id: 'v', name: 'V1', order: 0, kind: 'video', height: 64, visible: true, items: [] },
        { id: 'p', name: 'V2', order: 1, kind: 'video', height: 64, visible: true, items: [] },
      ],
      items: [{
        id: 'video', type: 'video', trackId: 'v', mediaId: 'media', label: 'Orange',
        from: 0, durationInFrames: 60, sourceStart: 0, sourceEnd: 60, sourceFps: 30,
        sourceWidth: 640, sourceHeight: 360, sourceDuration: 60, embeddedAudioMuted: true,
        transform: { x: 0, y: 0, width: 320, height: 180, rotation: 0, opacity: 1, aspectRatioLocked: true },
      }, {
        id: 'child', type: 'shape', shapeType: 'rectangle', trackId: 'v', fillColor: '#ff8020',
        label: 'Reflected child', from: 60, durationInFrames: 30, transform: child,
        transformParent: { parentItemId: 'parent', parentReference: parent,
          childLocalReference: child, childWorldReference: child },
      }, {
        id: 'parent', type: 'null', trackId: 'p', label: 'Mirror', from: 60, durationInFrames: 30,
        transform: { ...parent, flipHorizontal: true },
      }],
      transitions: [],
      keyframes: [{ itemId: 'video', properties: [
        { property: 'cropLeft', keyframes: [
          { id: 'left0', frame: 0, value: 64, easing: 'linear' },
          { id: 'left30', frame: 30, value: 0, easing: 'linear' },
        ] },
        { property: 'rotation', keyframes: [
          { id: 'spin0', frame: 0, value: 720, easing: 'linear' },
          { id: 'spin30', frame: 30, value: 1440, easing: 'linear' },
        ] },
      ] }],
    },
  }, [{ id: 'media', fileName: 'orange.mp4', filePath: fixture }])
}

async function capture(cdp, tag) {
  const png = await captureDirectPreviewPng(cdp, path.join(outDir, tag + '.png'))
  const bounds = await cdp.evalValue(`(async () => {
    const image = new Image()
    image.src = 'data:image/png;base64,${png.toString('base64')}'
    await image.decode()
    const canvas = document.createElement('canvas')
    canvas.width = 640
    canvas.height = 360
    const ctx = canvas.getContext('2d')
    ctx.drawImage(image, 0, 0, 640, 360)
    const data = ctx.getImageData(0, 0, 640, 360).data
    let left = 640, right = 0, top = 360, bottom = 0
    for (let y = 0; y < 360; y++) for (let x = 0; x < 640; x++) {
      if (data[(y * 640 + x) * 4] < 128) continue
      left = Math.min(left, x)
      right = Math.max(right, x + 1)
      top = Math.min(top, y)
      bottom = Math.max(bottom, y + 1)
    }
    return { left, right, top, bottom }
  })()`)
  console.log(tag, bounds)
  return { png, bounds }
}

const readHandle = (cdp, handle) => waitFor(handle, () => cdp.evalValue(`(() => {
  const el = document.querySelector(${JSON.stringify(handle === 'anchor'
    ? '[data-testid="anchor-point-handle"]' : `[data-gizmo="${handle}"]`)})
  const canvas = document.querySelector('[data-engine-preview] canvas')
  if (!el || !canvas) return null
  const box = el.getBoundingClientRect(), viewport = canvas.getBoundingClientRect()
  const x = box.x + box.width * (el.dataset.gizmo === 'border' ? 0.6 : 0.5), y = box.y + box.height / 2
  if (!el.contains(document.elementFromPoint(x, y))) return null
  return { x, y, scale: viewport.width / 640, canvasX: (x - viewport.x) * 640 / viewport.width }
})()`), 6000)

const near = (a, b, label) => assert.ok(Math.abs(a - b) <= 1.5, label + ': got ' + a + ', expected ' + b)

async function checkReflectedHandles(cdp, bounds) {
  const left = await readHandle(cdp, 'scale-w')
  const right = await readHandle(cdp, 'scale-e')
  const pivot = await readHandle(cdp, 'anchor')
  near(left.canvasX, bounds.left, 'reflected left resize handle')
  near(right.canvasX, bounds.right, 'reflected right resize handle')
  near(pivot.canvasX, 340, 'reflected pivot handle')
  return { left: left.canvasX, right: right.canvasX, pivot: pivot.canvasX }
}

async function gesture(cdp, handle, dx, dy, cancel = false) {
  const start = await readHandle(cdp, handle)
  const before = await getLiveSessionProject(cdp)
  const tag = cancel ? handle + '-cancel' : handle
  const original = cancel ? await capture(cdp, tag + '-before') : null
  // Chromium dispatches integral CSS coordinates. Predict the source inset
  // from that actual movement, including fractional canvas zoom.
  const deltaX = Math.round(start.scale * dx)
  const pointer = (type, fraction) => cdp.send('Input.dispatchMouseEvent', {
    type, x: Math.round(start.x) + Math.round(deltaX * fraction), y: start.y + start.scale * dy * fraction,
    button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
  })
  await pointer('mousePressed', 0)
  for (let i = 1; i <= 6; i++) {
    await pointer('mouseMoved', i / 6)
    await sleep(20)
  }
  await sleep(300)
  const during = await capture(cdp, tag + '-held')
  if (handle === 'anchor') await checkReflectedHandles(cdp, during.bounds)
  const held = await getLiveSessionProject(cdp)
  if (cancel) await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
  await pointer('mouseReleased', 1)
  assert.equal(held.revision, before.revision, handle + ' changed history before release')
  if (cancel) {
    await sleep(350)
    const restored = await capture(cdp, tag + '-restored')
    const final = await getLiveSessionProject(cdp)
    assert.equal(final.revision, before.revision)
    assert.deepEqual(final.doc.timeline, before.doc.timeline)
    assert.notDeepEqual(during.bounds, original.bounds)
    assert.deepEqual(restored.bounds, original.bounds)
    const parity = await comparePngFullFrame(cdp, restored.png, original.png)
    assertFullFrameParity(parity, handle + ' cancelled')
    return { parity }
  }
  const after = await waitFor(handle + ' commit', async () => {
    const next = await getLiveSessionProject(cdp)
    return next.revision > before.revision ? next : null
  }, 6000)
  await sleep(350)
  const released = await capture(cdp, handle + '-released')
  assert.equal(after.revision, before.revision + 1)
  const parity = await comparePngFullFrame(cdp, during.png, released.png)
  console.log(handle, 'held vs released', parity.meanAbsDiff)
  assertFullFrameParity(parity, handle + ' changed on release')
  return { before: before.doc.timeline, after: after.doc.timeline, bounds: released.bounds,
    canvasDeltaX: deltaX / start.scale, parity }
}

async function run(cdp, log) {
  const editorCli = findEditorCli()
  const open = async () => {
    await openProjectFromDashboard(cdp, id)
    await waitForEditorReady(cdp, log)
    await cdp.evalValue('window.__m3Snap(false); window.__m3Seek(0); window.__m3Select(["video"])')
    await sleep(400)
  }
  await open()
  const baseline = await capture(cdp, 'baseline')
  near(baseline.bounds.left, 192, 'initial crop')
  near((await readHandle(cdp, 'crop-left')).canvasX, 192, 'crop handle')
  const crop = await gesture(cdp, 'crop-left', 48, 0)
  near(crop.bounds.left, 240, 'crop after 48 canvas pixels')
  const leftKeys = timeline => timeline.keyframes[0].lanes.find(l => l.property === 'cropLeft').keyframes
  const inset = Math.round(64 + crop.canvasDeltaX * 640 / 320)
  assert.deepEqual(leftKeys(crop.after).map(k => [k.frame, k.value]), [[0, inset], [30, 0]])
  const scale = await gesture(cdp, 'scale-se', 40, 22.5)
  const size = scale.after.items[0].transform
  near(size.width, 400, 'resized width')
  near(size.height, 225, 'resized height')
  near(scale.bounds.left, 320 + size.x - size.width / 4, 'quarter crop retained on resize')
  near(scale.bounds.right, 320 + size.x + size.width / 2, 'right edge on resize')
  assert.deepEqual(leftKeys(scale.after), leftKeys(crop.after))
  const history = async (redo, expected) => {
    await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: cmd | (redo ? 8 : 0) })
    await waitFor(redo ? 'redo' : 'undo', async () => {
      const timeline = (await getLiveSessionProject(cdp)).doc.timeline
      assert.deepEqual(timeline.items, expected.items)
      assert.deepEqual(timeline.keyframes, expected.keyframes)
      return true
    }, 5000)
  }
  await history(false, crop.after)
  await history(false, crop.before)
  await history(true, crop.after)
  await history(true, scale.after)
  // Moving the layer between two full rotations must not replace its spin
  // with a normalized angle or add a new key to an unrelated property.
  await cdp.evalValue('window.__m3Snap(true); window.__m3Seek(15); window.__m3Select(["video"])')
  await waitFor('presented midpoint', () => cdp.evalValue('window.__m3Presented?.n === 15'))
  const move = await gesture(cdp, 'border', 28, 0)
  near(move.bounds.left, 320 + size.x - size.width * 3 / 8 + 28, 'translated edge')
  assert.deepEqual(move.after.keyframes, scale.after.keyframes)
  assert.deepEqual(leftKeys(move.after), leftKeys(crop.after))
  assert.deepEqual(move.after.keyframes[0].lanes.find(l => l.property === 'rotation').keyframes
    .map(k => [k.frame, k.value]), [[0, 720], [30, 1440]])
  await history(false, scale.after)
  await cdp.evalValue('window.__m3Select([])')
  const { revision } = await getLiveSessionProject(cdp)
  await saveAndWaitRevision(cdp, projectSavePath, revision, cmd)
  await verifyProjectCoherence(cdp, projectSavePath)
  await clickBackToProjects(cdp)
  await open()
  await cdp.evalValue('window.__m3Select([])')
  const reloaded = await getLiveSessionProject(cdp)
  assert.deepEqual(reloaded.doc.timeline.items, scale.after.items)
  assert.deepEqual(reloaded.doc.timeline.keyframes, scale.after.keyframes)
  const frames = [0, 15, 30]
  const { framePngs } = exportAndExtractFrames({
    editorCli, projectSavePath, outDir, mediaArgs, fromFrame: 0, toFrame: 32, framesToExtract: frames,
  })
  const results = []
  for (const frame of frames) {
    const { fullFrame } = await compareFrameParity({
      cdp, editorCli, projectSavePath, outDir, mediaArgs, frame, exportedFramePng: framePngs[frame],
    })
    assertFullFrameParity(fullFrame.directVsOffline, 'preview ' + frame)
    assertFullFrameParity(fullFrame.liveVsOffline, 'viewport ' + frame, LIVE_PARITY_LIMITS)
    assertFullFrameParity(fullFrame.exportVsOffline, 'export ' + frame, EXPORT_PARITY_LIMITS)
    const sample = await capture(cdp, 'reloaded-' + frame)
    near(sample.bounds.left, 320 + size.x - size.width / 2 + size.width / 4 * (1 - frame / 30), 'reloaded edge ' + frame)
    results.push({ frame, bounds: sample.bounds, fullFrame })
  }
  // A mirrored source-left inset is controlled from the visible right edge.
  await cdp.evalValue('window.__m3Seek(0); window.__m3Select(["video"])')
  await clickTestId(cdp, 'clip-tab-transform')
  await clickTestId(cdp, 'flip-horizontal-button')
  await waitFor('flip persisted', async () =>
    (await getLiveSessionProject(cdp)).doc.timeline.items[0].transform.flipHorizontal)
  await sleep(350)
  const flipped = await capture(cdp, 'flipped')
  near(flipped.bounds.right, 320 + size.x + size.width / 4, 'mirrored crop')
  near((await readHandle(cdp, 'crop-right')).canvasX, flipped.bounds.right, 'mirrored right handle')
  const mirrored = await gesture(cdp, 'crop-right', -25, 0)
  near(mirrored.bounds.right, flipped.bounds.right - 25, 'mirrored edge after drag')
  near(mirrored.bounds.left, flipped.bounds.left, 'opposite mirrored edge')
  const mirroredInset = Math.round(inset - mirrored.canvasDeltaX * 640 / size.width)
  assert.deepEqual(leftKeys(mirrored.after).map(k => [k.frame, k.value]), [[0, mirroredInset], [30, 0]])
  const cancelled = await gesture(cdp, 'crop-right', -35, 0, true)
  // A pivot moves in reflected local coordinates. The child pixels must stay put.
  await cdp.evalValue('window.__m3Seek(65); window.__m3Select(["child"])')
  await waitFor('presented child', () => cdp.evalValue('window.__m3Presented?.n === 65'))
  await sleep(350)
  const initialChild = await capture(cdp, 'anchor-initial')
  const evaluated = await cdp.evalValue('window.editorHost.session.evaluateItemAtFrame("child", 65)')
  assert.equal(evaluated.local.flipHorizontal, false)
  assert.equal(evaluated.world.flipHorizontal, true)
  near(initialChild.bounds.left, 270, 'child left')
  const pivot = await gesture(cdp, 'anchor', 20, 0)
  const local = pivot.after.items.find(item => item.id === 'child').transform
  assert.deepEqual(pivot.bounds, initialChild.bounds)
  near(local.anchorX, 50 - pivot.canvasDeltaX, 'inherited reflection on pivot')
  near(local.x, 0, 'child local X')
  const handles = await checkReflectedHandles(cdp, pivot.bounds)
  await history(false, pivot.before)
  return { revision, crop: crop.bounds, scale: scale.bounds, move: move.bounds, mirrored: mirrored.bounds,
    reflectedPivot: { before: initialChild.bounds, after: pivot.bounds, anchorX: local.anchorX, handles, parity: pivot.parity },
    cropParity: crop.parity, scaleParity: scale.parity, moveParity: move.parity,
    mirroredParity: mirrored.parity, cancelParity: cancelled.parity, results }
}

try {
  assertBuiltArtifacts()
  fs.mkdirSync(outDir, { recursive: true })
  seed()
  const session = await withElectronSession({
    userDataDir: path.join(scratch, 'user'), workspaceDir, cacheDir: path.join(scratch, 'cache'), outDir,
    run: async (cdp, log) => {
      try { return await run(cdp, log) }
      catch (err) { await cdp.capturePng('failure.png').catch(() => {}); throw err }
    },
  })
  assert.equal(session.windowErrorsCount, 0)
  assert.equal(session.leaked, false)
  assert.ok(session.closedReports.length && session.closedReports.every(r => !r.failure))
  fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(session.result, null, 2))
} finally {
  cleanupScratchDir(scratch)
}
