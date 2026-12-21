#!/usr/bin/env node
// Real-mouse, full-UI end-to-end torture workflow:
// 2D canvas gizmo translate/resize/rotate (Edit & Motion), Entrance+Exit animation presets,
// timeline mouse drag & edge trim, Color workspace real grade edits, Motion aspect swap,
// workspace tab round-trips, full-frame Live/Offline/Export coherence, and reload verification.
// Usage: node desktop/scripts/e2e-full-ui-workflow.mjs [--out-dir <dir>]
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
  DIRECT_PARITY_LIMITS,
  EXPORT_PARITY_LIMITS,
  assertColorExpectations,
  assertFullFrameParity,
  assertWorkspaceTab,
  bt709Source,
  captureDirectPreviewPng,
  captureLiveViewportPng,
  cleanupScratchDir,
  clickBackToProjects,
  clickButtonByText,
  clickTestId,
  clickTimelineItem,
  gizmoMovePoint,
  compareFrameParity,
  comparePngFullFrame,
  exportAndExtractFrames,
  findFfmpeg,
  getLiveSessionProject,
  samplePngRegions,
  saveAndWaitRevision,
  seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const PROJECT_ID = 'e2e-full-ui-workflow'
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-ui-workflow-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function generateQuadrantsClip(scratchDir) {
  const ffmpeg = findFfmpeg()
  if (!ffmpeg) {
    throw new Error('Missing ffmpeg binary required for full UI workflow E2E')
  }
  const quadPath = path.join(scratchDir, 'quadrants.mp4')
  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f', 'lavfi', '-i', bt709Source('color=c=0xe62020:s=320x180:r=30:d=5'),
      '-f', 'lavfi', '-i', bt709Source('color=c=0x20c820:s=320x180:r=30:d=5'),
      '-f', 'lavfi', '-i', bt709Source('color=c=0x2040e6:s=320x180:r=30:d=5'),
      '-f', 'lavfi', '-i', bt709Source('color=c=0xe6d020:s=320x180:r=30:d=5'),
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
  return quadPath
}

function buildWorkflowProject(quadPath) {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Full UI Workflow Torture',
    createdAt: now,
    updatedAt: now,
    duration: 5,
    revision: 1,
    metadata: {
      width: 640,
      height: 360,
      fps: 30,
      backgroundColor: '#101828',
    },
    media: { quad: quadPath },
    timeline: {
      tracks: [
        { id: 'v-comp', name: 'V6 Comp', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
        { id: 'v-3d', name: 'V5 3D', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 1, items: [] },
        { id: 'v-trim', name: 'V4 Trim', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 2, items: [] },
        { id: 'v-anim', name: 'V3 Anim', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 3, items: [] },
        { id: 'v-pip', name: 'V2 Gizmo', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 4, items: [] },
        { id: 'v-base', name: 'V1 Base', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 5, items: [] },
      ],
      items: [
        {
          id: 'clip-base',
          type: 'video',
          trackId: 'v-base',
          from: 0,
          durationInFrames: 120,
          label: 'Base Video',
          mediaId: 'quad',
          sourceWidth: 640,
          sourceHeight: 360,
          sourceStart: 0,
          sourceEnd: 120,
          sourceDuration: 150,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'clip-pip',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-pip',
          from: 0,
          durationInFrames: 120,
          label: 'Gizmo Box',
          fillColor: '#ff00aa',
          transform: { x: 0, y: 0, width: 160, height: 100, rotation: 0, opacity: 1, aspectRatioLocked: false },
        },
        {
          id: 'clip-anim',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-anim',
          from: 0,
          durationInFrames: 90,
          label: 'Anim Badge',
          fillColor: '#10e070',
          transform: { x: 0, y: 0, width: 140, height: 90, rotation: 0, opacity: 1 },
        },
        {
          id: 'clip-trim',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-trim',
          from: 30,
          durationInFrames: 60,
          label: 'Trim Bar',
          fillColor: '#ffaa00',
          transform: { x: 0, y: -135, width: 220, height: 34, rotation: 0, opacity: 1 },
        },
        {
          id: 'clip-3d',
          type: 'shape',
          shapeType: 'rectangle',
          trackId: 'v-3d',
          from: 93,
          durationInFrames: 10,
          label: '3D Card',
          fillColor: '#38bdf8',
          transform: { x: 40, y: 20, width: 140, height: 90, rotation: 0, opacity: 1 },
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
          from: 95,
          durationInFrames: 55,
          label: 'Motion Comp',
          compositionId: 'comp-motion',
          compositionWidth: 640,
          compositionHeight: 360,
          sourceStart: 0,
          sourceEnd: 55,
          sourceDuration: 55,
          sourceFps: 30,
          speed: 1,
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [
        {
          id: 'comp-motion',
          name: 'Motion Comp',
          editorKind: 'composite-2d',
          fps: 30,
          width: 640,
          height: 360,
          durationInFrames: 55,
          backgroundColor: '#12304a',
          tracks: [
            { id: 'cm-v0', name: 'BG', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
            { id: 'cm-v1', name: 'FG Box', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
          ],
          items: [
            {
              id: 'cm-bg',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cm-v0',
              from: 0,
              durationInFrames: 55,
              label: 'Motion BG',
              fillColor: '#12304a',
              transform: { x: 0, y: 0, width: 1200, height: 1200, rotation: 0, opacity: 1 },
            },
            {
              id: 'cm-box',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cm-v1',
              from: 0,
              durationInFrames: 55,
              label: 'Motion Box',
              fillColor: '#ff3322',
              transform: { x: 0, y: 0, width: 160, height: 120, rotation: 0, opacity: 1, aspectRatioLocked: false },
            },
          ],
          transitions: [],
          keyframes: [],
        },
      ],
    },
  }
}

async function mouseDrag(cdp, x1, y1, x2, y2, steps = 10) {
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x1, y: y1, buttons: 0 })
  await sleep(30)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mousePressed',
    x: x1,
    y: y1,
    button: 'left',
    clickCount: 1,
    buttons: 1,
  })
  await sleep(40)
  for (let i = 1; i <= steps; i++) {
    const t = i / steps
    await cdp.send('Input.dispatchMouseEvent', {
      type: 'mouseMoved',
      x: x1 + (x2 - x1) * t,
      y: y1 + (y2 - y1) * t,
      button: 'left',
      buttons: 1,
    })
    await sleep(16)
  }
  await sleep(30)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mouseReleased',
    x: x2,
    y: y2,
    button: 'left',
    clickCount: 1,
    buttons: 0,
  })
  await sleep(160)
}

async function getElementRect(cdp, selector, label) {
  return waitFor(label, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return null;
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height, x: r.left + r.width / 2, y: r.top + r.height / 2 };
    })()`),
  )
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

async function readPropertySlider(cdp, rowLabelPattern) {
  return waitFor(`PropertyRow slider ${rowLabelPattern}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      for (const span of document.querySelectorAll('span')) {
        if (!re.test((span.textContent || '').trim())) continue;
        const slider = span.parentElement?.querySelector('[role="slider"]');
        if (!slider) continue;
        const r = slider.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) continue;
        const ariaNow = slider.getAttribute('aria-valuenow');
        const txt = (slider.textContent || '').trim();
        const num = ariaNow !== null ? Number(ariaNow) : Number(txt.replace(/[^0-9.+-]/g, ''));
        return { num: Number.isFinite(num) ? num : null, text: txt };
      }
      return null;
    })()`),
  )
}

async function getItemFromSession(cdp, itemId, compositionId = null) {
  const { doc } = await getLiveSessionProject(cdp)
  if (compositionId) {
    const comp = (doc.timeline?.compositions ?? []).find((c) => c.id === compositionId)
    return (comp?.items ?? []).find((i) => i.id === itemId) ?? null
  }
  return (doc.timeline?.items ?? []).find((i) => i.id === itemId) ?? null
}

function assertFullFrameClose(metrics, label, limits = DIRECT_PARITY_LIMITS) {
  return assertFullFrameParity(metrics, label, limits)
}

async function getPreviewCanvasScale(cdp, projectWidth = 640) {
  const rect = await getElementRect(cdp, '[data-engine-preview] canvas', 'preview canvas rect')
  return rect.width / projectWidth
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  if (!editorCli) {
    throw new Error('Missing editor CLI binary (run `cargo build -p editor-cli` first)')
  }

  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-ui-wf-'))
  try {
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(cacheDir, { recursive: true })

    const quadPath = generateQuadrantsClip(scratchDir)
    seedSimpleWorkspace(workspaceDir, buildWorkflowProject(quadPath), [
      { id: 'quad', filePath: quadPath, fileName: 'quadrants.mp4', width: 640, height: 360, duration: 5, fps: 30 },
    ])
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')
    const mediaArgs = [`quad=${quadPath}`]

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        await assertWorkspaceTab(cdp, 'edit', 'initial Edit load')

        // STAGE 1: Real Mouse 2D Gizmo Translate + Resize + Rotate + Esc-cancel on `clip-pip` in Edit
        await cdp.evalValue(`window.__m3Snap?.(false)`)
        await cdp.evalValue(`window.__m3Seek?.(91)`)
        await sleep(260)
        const beforeGizmoPng = await captureDirectPreviewPng(cdp)

        await clickTimelineItem(cdp, 'clip-pip')
        await clickTestId(cdp, 'clip-tab-transform')
        await sleep(160)
        const editCanvasScale = await getPreviewCanvasScale(cdp, 640)

        // 1a. Drag gizmo body ([data-gizmo="border"]) by (+120px, -60px) -> assert EXACT canvas delta!
        const gizmoBody = await gizmoMovePoint(cdp, 'Edit gizmo border')
        await mouseDrag(cdp, gizmoBody.x, gizmoBody.y, gizmoBody.x + 120, gizmoBody.y - 60, 10)
        const expectedMoveX = 120 / editCanvasScale
        const expectedMoveY = -60 / editCanvasScale
        const pipAfterMove = await waitFor('clip-pip translated by gizmo drag', async () => {
          const item = await getItemFromSession(cdp, 'clip-pip')
          return item && Math.abs(item.transform.x - expectedMoveX) < 10 ? item.transform : null
        })
        if (
          Math.abs(pipAfterMove.x - expectedMoveX) > 6 ||
          Math.abs(pipAfterMove.y - expectedMoveY) > 6
        ) {
          throw new Error(
            `Edit Gizmo move delta mismatch: got=(${pipAfterMove.x},${pipAfterMove.y}) expected=(${expectedMoveX.toFixed(1)},${expectedMoveY.toFixed(1)}) scale=${editCanvasScale.toFixed(3)}`,
          )
        }
        const uiPosX = (await readPropertyInput(cdp, '^Position$', 0)).num
        const uiPosY = (await readPropertyInput(cdp, '^Position$', 1)).num
        if (Math.abs(uiPosX - pipAfterMove.x) > 2.5 || Math.abs(uiPosY - pipAfterMove.y) > 2.5) {
          throw new Error(
            `Edit Gizmo move UI desync: ui=(${uiPosX},${uiPosY}) rust=(${pipAfterMove.x},${pipAfterMove.y})`,
          )
        }

        // 1b. Drag bottom-right scale handle ([data-gizmo="scale-se"]) by (+70px, +50px) -> assert EXACT scale delta!
        const gizmoBodyForScale = await getElementRect(cdp, '[data-gizmo="border"]', 'Edit gizmo border pre-scale')
        const scaleSe = await getElementRect(cdp, '[data-gizmo="scale-se"]', 'Edit gizmo scale-se')
        const distBefore = Math.hypot(scaleSe.x - gizmoBodyForScale.x, scaleSe.y - gizmoBodyForScale.y)
        const distAfter = Math.hypot(scaleSe.x + 70 - gizmoBodyForScale.x, scaleSe.y + 50 - gizmoBodyForScale.y)
        const expectedScaleFactor = distAfter / distBefore
        const expectedW = pipAfterMove.width * expectedScaleFactor
        const expectedH = pipAfterMove.height * expectedScaleFactor
        await mouseDrag(cdp, scaleSe.x, scaleSe.y, scaleSe.x + 70, scaleSe.y + 50, 10)
        const pipAfterScale = await waitFor('clip-pip resized by gizmo scale-se', async () => {
          const item = await getItemFromSession(cdp, 'clip-pip')
          return item && Math.abs(item.transform.width - expectedW) < 12 ? item.transform : null
        })
        if (
          Math.abs(pipAfterScale.width - expectedW) > 8 ||
          Math.abs(pipAfterScale.height - expectedH) > 8
        ) {
          throw new Error(
            `Edit Gizmo scale delta mismatch: got=(${pipAfterScale.width}x${pipAfterScale.height}) expected=(${expectedW.toFixed(1)}x${expectedH.toFixed(1)})`,
          )
        }
        const uiW = (await readPropertyInput(cdp, '^Size$', 0)).num
        const uiH = (await readPropertyInput(cdp, '^Size$', 1)).num
        if (Math.abs(uiW - pipAfterScale.width) > 3 || Math.abs(uiH - pipAfterScale.height) > 3) {
          throw new Error(
            `Edit Gizmo scale UI desync: ui=(${uiW}x${uiH}) rust=(${pipAfterScale.width}x${pipAfterScale.height})`,
          )
        }

        // 1c. Drag rotation handle ([data-gizmo="rotate"]) -> assert EXACT angle delta!
        const gizmoBodyForRot = await getElementRect(cdp, '[data-gizmo="border"]', 'Edit gizmo border pre-rot')
        const rotHandle = await getElementRect(cdp, '[data-gizmo="rotate"]', 'Edit gizmo rotate')
        const angleStart = Math.atan2(rotHandle.y - gizmoBodyForRot.y, rotHandle.x - gizmoBodyForRot.x)
        const angleEnd = Math.atan2(rotHandle.y + 35 - gizmoBodyForRot.y, rotHandle.x + 85 - gizmoBodyForRot.x)
        const expectedRotDeg = ((angleEnd - angleStart) * 180) / Math.PI
        await mouseDrag(cdp, rotHandle.x, rotHandle.y, rotHandle.x + 85, rotHandle.y + 35, 10)
        const pipAfterRot = await waitFor('clip-pip rotated by gizmo rotate', async () => {
          const item = await getItemFromSession(cdp, 'clip-pip')
          return item && Math.abs(item.transform.rotation - expectedRotDeg) < 8 ? item.transform : null
        })
        if (Math.abs(pipAfterRot.rotation - expectedRotDeg) > 5) {
          throw new Error(
            `Edit Gizmo rotate delta mismatch: got=${pipAfterRot.rotation} expected=${expectedRotDeg.toFixed(1)}`,
          )
        }
        const uiRot = (await readPropertySlider(cdp, '^Rotation$')).num
        if (Math.abs(uiRot - pipAfterRot.rotation) > 2) {
          throw new Error(`Edit Gizmo rotate UI desync: ui=${uiRot} rust=${pipAfterRot.rotation}`)
        }

        // 1c-esc. Esc-cancelled 2D gizmo drag while mouse button is STILL DOWN must revert AND keep selection!
        const gizmoBeforeEsc = await gizmoMovePoint(cdp, 'Edit gizmo border pre-esc')
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: gizmoBeforeEsc.x, y: gizmoBeforeEsc.y, buttons: 0 })
        await sleep(30)
        await cdp.send('Input.dispatchMouseEvent', {
          type: 'mousePressed',
          x: gizmoBeforeEsc.x,
          y: gizmoBeforeEsc.y,
          button: 'left',
          clickCount: 1,
          buttons: 1,
        })
        await sleep(40)
        await cdp.send('Input.dispatchMouseEvent', {
          type: 'mouseMoved',
          x: gizmoBeforeEsc.x + 75,
          y: gizmoBeforeEsc.y + 40,
          button: 'left',
          buttons: 1,
        })
        await sleep(60)
        await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
        await sleep(220)
        await cdp.send('Input.dispatchMouseEvent', {
          type: 'mouseReleased',
          x: gizmoBeforeEsc.x + 75,
          y: gizmoBeforeEsc.y + 40,
          button: 'left',
          clickCount: 1,
          buttons: 0,
        })
        await sleep(200)
        const pipAfterEsc = await getItemFromSession(cdp, 'clip-pip')
        const stillSelectedAfterEsc = await cdp.evalValue(`Boolean(document.querySelector('[data-gizmo="border"]'))`)
        if (!stillSelectedAfterEsc) {
          throw new Error('Esc-cancelled 2D gizmo drag cleared clip selection on mouse release!')
        }
        if (Math.abs(pipAfterEsc.transform.x - pipAfterRot.x) > 0.5) {
          throw new Error(
            `Esc-cancelled 2D gizmo drag mutated x: before=${pipAfterRot.x} after=${pipAfterEsc.transform.x}`,
          )
        }
        await sleep(220)
        const afterGizmoPng = await captureDirectPreviewPng(cdp)
        const gizmoPixelDiff = (await comparePngFullFrame(cdp, afterGizmoPng, beforeGizmoPng)).meanAbsDiff
        if (gizmoPixelDiff < 0.01) {
          throw new Error(`Gizmo translate+scale+rotate produced negligible preview change: ${gizmoPixelDiff}`)
        }

        // 1d. Undo 3x restores (0, 0, 160x100, 0deg), Redo 3x restores exact gizmo transform
        for (let i = 0; i < 3; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
          await sleep(140)
        }
        await waitFor('3x undo restored clip-pip original transform', async () => {
          const item = await getItemFromSession(cdp, 'clip-pip')
          return item && Math.abs(item.transform.x) < 1 && Math.abs(item.transform.rotation) < 1 ? item.transform : null
        })
        for (let i = 0; i < 3; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD | 8 })
          await sleep(140)
        }
        await waitFor('3x redo restored clip-pip gizmo transform', async () => {
          const item = await getItemFromSession(cdp, 'clip-pip')
          return item &&
            Math.abs(item.transform.x - pipAfterRot.x) < 1 &&
            Math.abs(item.transform.width - pipAfterRot.width) < 1 &&
            Math.abs(item.transform.rotation - pipAfterRot.rotation) < 1
            ? item.transform
            : null
        })

        // STAGE 1e: Real 3D Gizmo regression tests on `clip-3d` (with non-zero 2D offset x=40, y=20):
        // - Mask editor active hides 3D gizmo (B2)
        // - 3D rotate does NOT bake 2D (40,20) into transform3d.position (B1)
        // - 3D translate Esc-cancel keeps selection & leaves revision unchanged
        // - 3D X-axis drag moves only position[0] (~40 + 90/scale) keeping position[1] === 0 & 2D x === 40, 1x undo/redo
        await cdp.evalValue(`window.__m3Seek?.(94)`)
        await sleep(240)
        await clickTimelineItem(cdp, 'clip-3d')
        await sleep(200)

        // B2: Entering mask editing hides 3D gizmo so mask vertices are unobstructed
        await cdp.evalValue(`window.__m3StartMaskEdit?.('clip-3d')`)
        await waitFor('3D gizmo hidden while mask editor is active', () =>
          cdp.evalValue(`!document.querySelector('[data-testid="viewport-gizmo-3d"]')`),
        )
        await cdp.evalValue(`window.__m3StopMaskEdit?.()`)
        await waitFor('3D gizmo restored after exiting mask editor', () =>
          cdp.evalValue(`Boolean(document.querySelector('[data-testid="viewport-gizmo-3d"]'))`),
        )

        // B1: Rotate 3D ring on layer with 2D (40,20) & position [0,0,0] -> position MUST stay [0,0,0]!
        await clickTestId(cdp, 'scene3d-gizmo-rotate')
        await sleep(120)
        const rotRing3d = await waitFor('3D rotate Z ring hittable', () =>
          cdp.evalValue(`(() => {
            const p = document.querySelector('[data-testid="gizmo3d-rotate-z"]');
            if (!p) return null;
            const r = p.getBoundingClientRect();
            if (r.width <= 4 || r.height <= 4) return null;
            return { x: r.left + r.width / 2, y: r.top + 2 };
          })()`),
        )
        await mouseDrag(cdp, rotRing3d.x, rotRing3d.y, rotRing3d.x + 50, rotRing3d.y, 6)
        const clip3dAfterRotate = await waitFor('clip-3d rotation[2] updated without baking 2D offset', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs(item.transform3d?.rotation?.[2] ?? 0) > 5 ? item : null
        })
        if (
          Math.abs(clip3dAfterRotate.transform3d?.position?.[0] ?? 999) > 0.01 ||
          Math.abs(clip3dAfterRotate.transform3d?.position?.[1] ?? 999) > 0.01
        ) {
          throw new Error(
            `3D rotate baked 2D offset into transform3d.position: ${JSON.stringify(clip3dAfterRotate.transform3d?.position)}`,
          )
        }
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('Undo 3D rotate restored rotation[2] to 0', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs(item.transform3d?.rotation?.[2] ?? 999) < 0.5 ? item : null
        })
        await clickTestId(cdp, 'scene3d-gizmo-translate')
        await sleep(120)

        const xAxis3d = await waitFor('3D gizmo X axis handle visible & hittable above 2D gizmo', () =>
          cdp.evalValue(`(() => {
            const g = document.querySelector('[data-testid="gizmo3d-translate-x"]');
            if (!g) return null;
            const r = g.getBoundingClientRect();
            if (r.width <= 4 || r.height <= 2) return null;
            const px = r.left + r.width * 0.65;
            const py = r.top + r.height / 2;
            const top = document.elementFromPoint(px, py);
            const inside3d = Boolean(top && top.closest('[data-testid="viewport-gizmo-3d"]'));
            return { x: px, y: py, inside3d, topTag: top?.tagName ?? null, topTestId: top?.getAttribute?.('data-testid') ?? null };
          })()`),
        )
        if (!xAxis3d.inside3d) {
          throw new Error(`3D gizmo X handle is buried under another element: ${JSON.stringify(xAxis3d)}`)
        }

        // 3D Esc-cancel keeps selection & leaves revision unchanged
        const revBefore3dEsc = await cdp.evalValue(`window.editorHost.session.revision()`)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: xAxis3d.x, y: xAxis3d.y, buttons: 0 })
        await sleep(20)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: xAxis3d.x, y: xAxis3d.y, button: 'left', clickCount: 1, buttons: 1 })
        await sleep(30)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: xAxis3d.x + 70, y: xAxis3d.y, button: 'left', buttons: 1 })
        await sleep(40)
        await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
        await sleep(180)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: xAxis3d.x + 70, y: xAxis3d.y, button: 'left', clickCount: 1, buttons: 0 })
        await sleep(180)
        const revAfter3dEsc = await cdp.evalValue(`window.editorHost.session.revision()`)
        const still3dAfterEsc = await cdp.evalValue(`Boolean(document.querySelector('[data-testid="viewport-gizmo-3d"]'))`)
        if (!still3dAfterEsc || revAfter3dEsc !== revBefore3dEsc) {
          throw new Error(`3D Esc-cancel failed: selected=${still3dAfterEsc} rev=${revBefore3dEsc}->${revAfter3dEsc}`)
        }

        // 3D Space-mid-drag unmount cleanup with concurrent external edit (B1/R1): external edit arriving mid-drag must survive Space and Esc aborts
        const originBeforeMidDragExt = await getElementRect(cdp, '[data-testid="gizmo3d-origin"]', '3D gizmo origin pre-mid-drag-ext')
        const revBefore3dSpace = await cdp.evalValue(`window.editorHost.session.revision()`)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: xAxis3d.x, y: xAxis3d.y, buttons: 0 })
        await sleep(20)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: xAxis3d.x, y: xAxis3d.y, button: 'left', clickCount: 1, buttons: 1 })
        await sleep(30)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: xAxis3d.x + 65, y: xAxis3d.y, button: 'left', buttons: 1 })
        await sleep(40)
        await cdp.evalValue(`window.__m3Dispatch({ op: 'setTransform3d', item_id: 'clip-3d', patch: { position: [-100, 0, 0] } })`)
        await sleep(60)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(160)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: xAxis3d.x + 65, y: xAxis3d.y, button: 'left', clickCount: 1, buttons: 0 })
        await sleep(80)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(180)
        await cdp.evalValue(`window.__m3Seek?.(94)`)
        await sleep(200)
        const revAfter3dSpace = await cdp.evalValue(`window.editorHost.session.revision()`)
        if (revAfter3dSpace !== revBefore3dSpace + 1) {
          throw new Error(`3D Space-mid-drag committed extra revision ${revBefore3dSpace} -> ${revAfter3dSpace}`)
        }
        await waitFor('3D gizmo origin immediately synced to mid-drag external position -100 after Space', async () => {
          const r = await getElementRect(cdp, '[data-testid="gizmo3d-origin"]', '3D gizmo origin post-mid-drag-space')
          return r.x < originBeforeMidDragExt.x - 40 ? r : null
        })
        const yAxisAfterSpace = await waitFor('3D gizmo Y after Space', () =>
          cdp.evalValue(`(() => {
            const ln = document.querySelector('[data-testid="gizmo3d-translate-y"] line');
            const svg = ln?.closest('svg')?.getBoundingClientRect();
            if (!ln || !svg) return null;
            const x = svg.left + (Number(ln.getAttribute('x1')) + Number(ln.getAttribute('x2'))) / 2;
            const y = svg.top + (Number(ln.getAttribute('y1')) + Number(ln.getAttribute('y2'))) / 2;
            return Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
          })()`),
        )
        await mouseDrag(cdp, yAxisAfterSpace.x, yAxisAfterSpace.y, yAxisAfterSpace.x, yAxisAfterSpace.y + 55, 6)
        await waitFor('Y-only drag after Space preserved mid-drag external X=-100', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs((item.transform3d?.position?.[0] ?? 0) + 100) < 0.5 && Math.abs(item.transform3d?.position?.[1] ?? 0) > 25
            ? item
            : null
        })
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(120)
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('Undo restored [0,0,0] before Esc mid-drag external edit check', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs(item.transform3d?.position?.[0] ?? 999) < 0.5 ? item : null
        })
        await sleep(140)
        const xAxisForEscExt = await waitFor('3D gizmo X for Esc mid-drag ext', () =>
          cdp.evalValue(`(() => {
            const ln = document.querySelector('[data-testid="gizmo3d-translate-x"] line');
            const svg = ln?.closest('svg')?.getBoundingClientRect();
            if (!ln || !svg) return null;
            const x = svg.left + (Number(ln.getAttribute('x1')) + Number(ln.getAttribute('x2'))) / 2;
            const y = svg.top + (Number(ln.getAttribute('y1')) + Number(ln.getAttribute('y2'))) / 2;
            return Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
          })()`),
        )
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: xAxisForEscExt.x, y: xAxisForEscExt.y, buttons: 0 })
        await sleep(20)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: xAxisForEscExt.x, y: xAxisForEscExt.y, button: 'left', clickCount: 1, buttons: 1 })
        await sleep(30)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: xAxisForEscExt.x + 55, y: xAxisForEscExt.y, button: 'left', buttons: 1 })
        await sleep(40)
        await cdp.evalValue(`window.__m3Dispatch({ op: 'setTransform3d', item_id: 'clip-3d', patch: { position: [-100, 0, 0] } })`)
        await sleep(60)
        await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
        await sleep(60)
        await cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: xAxisForEscExt.x + 55, y: xAxisForEscExt.y, button: 'left', clickCount: 1, buttons: 0 })
        await waitFor('3D gizmo origin immediately synced to mid-drag external position -100 after Esc', async () => {
          const r = await getElementRect(cdp, '[data-testid="gizmo3d-origin"]', '3D gizmo origin post-mid-drag-esc')
          return r.x < originBeforeMidDragExt.x - 40 ? r : null
        })
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('Undo external 3D position restored [0,0,0]', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs(item.transform3d?.position?.[0] ?? 999) < 0.5 ? item : null
        })
        await sleep(160)

        const before3dPng = await captureDirectPreviewPng(cdp)
        await mouseDrag(cdp, xAxis3d.x, xAxis3d.y, xAxis3d.x + 90, xAxis3d.y, 8)
        const expected3dX = 40 + 90 / editCanvasScale
        const clip3dAfterDrag = await waitFor('clip-3d transform3d.position[0] updated by 3D gizmo drag', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs((item.transform3d?.position?.[0] ?? 0) - expected3dX) < 18 ? item : null
        })
        if (Math.abs((clip3dAfterDrag.transform?.x ?? 0) - 40) > 0.5) {
          throw new Error(
            `3D gizmo X drag leaked into 2D transform.x: 2d.x=${clip3dAfterDrag.transform?.x} 3d.pos=${JSON.stringify(clip3dAfterDrag.transform3d?.position)}`,
          )
        }
        if (Math.abs(clip3dAfterDrag.transform3d?.position?.[1] ?? 999) > 0.01) {
          throw new Error(
            `3D gizmo X drag baked 2D y into transform3d.position[1]: ${JSON.stringify(clip3dAfterDrag.transform3d?.position)}`,
          )
        }
        const still3dSelected = await cdp.evalValue(`Boolean(document.querySelector('[data-testid="viewport-gizmo-3d"]'))`)
        if (!still3dSelected) {
          throw new Error('3D gizmo drag cleared selection on mouse release!')
        }
        await sleep(220)
        const after3dPng = await captureDirectPreviewPng(cdp)
        const diff3d = (await comparePngFullFrame(cdp, after3dPng, before3dPng)).meanAbsDiff
        if (diff3d < 0.005) {
          throw new Error(`3D gizmo X drag produced negligible preview change: ${diff3d}`)
        }
        // Single Cmd+Z must undo the entire 3D drag back to position[0] === 0, then Redo restores it!
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('1x undo restored clip-3d position[0] to 0', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item && Math.abs(item.transform3d?.position?.[0] ?? 999) < 1 ? item : null
        })
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD | 8 })
        await waitFor('1x redo restored clip-3d position[0]', async () => {
          const item = await getItemFromSession(cdp, 'clip-3d')
          return item &&
            Math.abs((item.transform3d?.position?.[0] ?? 0) - clip3dAfterDrag.transform3d.position[0]) < 1
            ? item
            : null
        })

        // STAGE 2: Real Entrance ("Fade In") + Exit ("Fade Out") Animation Presets via Clip Motion Tab
        await clickTimelineItem(cdp, 'clip-anim')
        await clickTestId(cdp, 'clip-tab-motion')
        await getElementRect(cdp, '[data-testid="edit-animation-panel"]', 'Edit animation panel')
        await clickButtonByText(cdp, '^Fade In$', 'Entrance preset Fade In')
        await sleep(220)
        await clickButtonByText(cdp, '^Fade Out$', 'Exit preset Fade Out')
        await sleep(260)

        const animKeyframes = await waitFor('clip-anim entrance+exit opacity keyframes in Rust', async () => {
          const { doc } = await getLiveSessionProject(cdp)
          const entry = (doc.timeline?.keyframes ?? []).find((k) => k.itemId === 'clip-anim')
          const opLane = (entry?.lanes ?? entry?.properties ?? []).find((l) => l.property === 'opacity')
          const kfs = opLane?.keyframes ?? []
          return kfs.length >= 4 ? kfs : null
        })
        // Verify exact visual + UI opacity across Entrance (f0=0%) -> Hold (f45=100% green) -> Exit (f89=0%)
        await clickTestId(cdp, 'clip-tab-transform')
        await sleep(140)

        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(240)
        const animUiF0 = (await readPropertySlider(cdp, '^Opacity$')).num
        await cdp.evalValue(`window.__m3Seek?.(45)`)
        await sleep(240)
        const animUiF45 = (await readPropertySlider(cdp, '^Opacity$')).num
        const directAnimF45 = await captureDirectPreviewPng(cdp)
        assertColorExpectations(
          await samplePngRegions(cdp, directAnimF45, [{ name: 'center-anim-green', u: 0.5, v: 0.5 }]),
          [{ name: 'center-anim-green', u: 0.5, v: 0.5, rgb: [0x10 / 255, 0xe0 / 255, 0x70 / 255], tol: 0.04 }],
          'clip-anim f45 hold 100% green',
        )
        await cdp.evalValue(`window.__m3Seek?.(89)`)
        await sleep(240)
        const animUiF89 = (await readPropertySlider(cdp, '^Opacity$')).num
        const directAnimF89 = await captureDirectPreviewPng(cdp)
        const sampleF89 = await samplePngRegions(cdp, directAnimF89, [{ name: 'center', u: 0.5, v: 0.5 }])
        if (animUiF0 > 5 || animUiF45 < 95 || animUiF89 > 5) {
          throw new Error(`Entrance/Exit animation UI opacity mismatch: f0=${animUiF0} f45=${animUiF45} f89=${animUiF89}`)
        }
        // At f89 (exit complete), center must NOT be green badge (#10e070)!
        const [r89, g89, b89] = sampleF89.regions.center.rgb
        if (Math.abs(r89 - 0x10 / 255) < 0.08 && Math.abs(g89 - 0xe0 / 255) < 0.08 && Math.abs(b89 - 0x70 / 255) < 0.08) {
          throw new Error(`clip-anim failed to fade out at f89: center still green [${r89},${g89},${b89}]`)
        }

        // STAGE 3: Real Timeline Mouse Trim (right edge) + Timeline Mouse Drag (move `from`) on `clip-trim`
        const trimRect = await clickTimelineItem(cdp, 'clip-trim')
        const pxPerFrame = trimRect.width / 60
        const expectedTrimDur = Math.round(60 - 55 / pxPerFrame)
        await mouseDrag(cdp, trimRect.right - 3, trimRect.y, trimRect.right - 58, trimRect.y, 8)
        const trimAfterShrink = await waitFor('clip-trim shortened by right-edge mouse trim', async () => {
          const item = await getItemFromSession(cdp, 'clip-trim')
          return item && Math.abs(item.durationInFrames - expectedTrimDur) <= 3 ? item : null
        })
        const trimRect2 = await clickTimelineItem(cdp, 'clip-trim')
        const expectedMovedFrom = Math.round(30 + 50 / pxPerFrame)
        await mouseDrag(cdp, trimRect2.x, trimRect2.y, trimRect2.x + 50, trimRect2.y, 8)
        const trimAfterMove = await waitFor('clip-trim moved right by mouse drag', async () => {
          const item = await getItemFromSession(cdp, 'clip-trim')
          return item && Math.abs(item.from - expectedMovedFrom) <= 3 ? item : null
        })

        // STAGE 4: Real Grade Edits in Color Workspace (Alt+2) on `clip-base`
        await clickTimelineItem(cdp, 'clip-base')
        await cdp.evalValue(`window.__m3Seek?.(10)`)
        await sleep(220)
        const beforeColorPng = await captureDirectPreviewPng(cdp)
        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'Alt+2 to Color workspace')
        await waitFor('Color workspace preview painted', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp && vp.width > 100 && vp.nonBlackPct >= 40 ? vp : null
        })
        const satInput = await getElementRect(cdp, 'input[name="dock-saturation"]', 'Color dock saturation input')
        await cdp.click(satInput.x, satInput.y, 1)
        await sleep(60)
        await cdp.evalValue(`document.activeElement?.select?.()`)
        await cdp.send('Input.insertText', { text: '0' })
        await sleep(60)
        await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
        await sleep(300)

        const baseAfterColor = await waitFor('Color dock committed gpu-color-wheels saturation=0 on clip-base', async () => {
          const item = await getItemFromSession(cdp, 'clip-base')
          const wheels = (item?.effects ?? []).find((e) => e.effect?.gpuEffectType === 'gpu-color-wheels')
          return wheels ? wheels.effect.params : null
        })
        const afterColorPng = await captureDirectPreviewPng(cdp)
        const colorGradePixelDiff = (await comparePngFullFrame(cdp, afterColorPng, beforeColorPng)).meanAbsDiff
        // Outer corners of quadrants video must now be grayscale (saturation=0 -> chroma <= 0.05)!
        assertColorExpectations(
          await samplePngRegions(cdp, afterColorPng, [
            { name: 'tl', u: 0.15, v: 0.18 },
            { name: 'bl', u: 0.15, v: 0.82 },
            { name: 'br', u: 0.85, v: 0.82 },
          ]),
          [
            { name: 'tl', u: 0.15, v: 0.18, grayscale: true, maxChroma: 0.05 },
            { name: 'bl', u: 0.15, v: 0.82, grayscale: true, maxChroma: 0.05 },
            { name: 'br', u: 0.85, v: 0.82, grayscale: true, maxChroma: 0.05 },
          ],
          'Color workspace saturation=0 grayscale verification',
        )

        // The comparison is an on-screen overlay. Inspect the composited window,
        // including both sides of Split, and prove no project edit was submitted.
        const graded = await getLiveSessionProject(cdp)
        const corners = [{ name: 'left', u: 0.15, v: 0.18 }, { name: 'right', u: 0.85, v: 0.82 }]
        for (const mode of ['before', 'split', 'after']) {
          await clickTestId(cdp, `grade-compare-${mode}`)
          await waitFor(`grade comparison ${mode}`, () => cdp.evalValue(`(() => {
            const img = document.querySelector('[data-testid="grade-comparison-frame"]')
            return ${mode === 'after'} ? !img : img?.complete && img.naturalWidth > 0
          })()`))
          const { pngBuffer } = await captureLiveViewportPng(cdp, path.join(outDir, `grade-${mode}.png`))
          const { regions } = await samplePngRegions(cdp, pngBuffer, corners)
          for (const { name } of corners) {
            const rgb = regions[name].rgb
            const chroma = Math.max(...rgb) - Math.min(...rgb)
            const color = mode === 'before' || (mode === 'split' && name === 'left')
            if (color ? chroma < 0.4 : chroma > 0.05) {
              throw new Error(`Grade ${mode} ${name} expected ${color ? 'original colors' : 'grayscale'}, got ${rgb}`)
            }
          }
        }
        if (JSON.stringify(await getLiveSessionProject(cdp)) !== JSON.stringify(graded)) {
          throw new Error('Viewing the original grade changed the session')
        }

        // STAGE 5: Return to Edit -> Enter Motion via Double-Click -> Real Gizmo Drag+Scale in Motion -> Swap 9:16 -> Match Project -> Return to Edit
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'Alt+1 from Color back to Edit')
        await clickTimelineItem(cdp, 'comp-wrap', true)
        await assertWorkspaceTab(cdp, 'motion', 'double-click comp-wrap into Motion')
        await sleep(240)
        await cdp.evalValue(`window.__m3Seek?.(10)`)
        await sleep(220)

        // Select `cm-box` in Motion and drag + resize it with real mouse gizmo inside Motion!
        await cdp.evalValue(`window.__m3Select?.(['cm-box'])`)
        await sleep(180)
        const mGizmoBody = await gizmoMovePoint(cdp, 'Motion gizmo border')
        await mouseDrag(cdp, mGizmoBody.x, mGizmoBody.y, mGizmoBody.x - 90, mGizmoBody.y + 45, 10)
        const cmAfterMove = await waitFor('cm-box translated by Motion gizmo', async () => {
          const item = await getItemFromSession(cdp, 'cm-box', 'comp-motion')
          return item && item.transform.x < -25 && item.transform.y > 12 ? item.transform : null
        })
        const mScaleSe = await getElementRect(cdp, '[data-gizmo="scale-se"]', 'Motion gizmo scale-se')
        await mouseDrag(cdp, mScaleSe.x, mScaleSe.y, mScaleSe.x + 65, mScaleSe.y + 40, 10)
        const cmAfterScale = await waitFor('cm-box resized by Motion gizmo', async () => {
          const item = await getItemFromSession(cdp, 'cm-box', 'comp-motion')
          return item && item.transform.width > 180 && item.transform.height > 135 ? item.transform : null
        })

        // Swap Motion aspect ratio to 9:16 portrait and verify FULL-FRAME parity inside Motion!
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(150)
        await clickButtonByText(cdp, '^Swap$', 'Motion Swap 640x360 -> 360x640')
        await waitFor('comp-motion + wrapper synced to 360x640', async () => {
          try {
            await verifyProjectCoherence(cdp, null, {
              metaWidth: 640,
              metaHeight: 360,
              compositionSizes: { 'comp-motion': [360, 640] },
            })
            return true
          } catch {
            return null
          }
        })
        const motionPortraitParity = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          compositionId: 'comp-motion',
          frame: 10,
          outDir,
          mediaArgs,
          tag: 'wf-motion-9x16-f10',
        })
        if (motionPortraitParity.viewportRect.height <= motionPortraitParity.viewportRect.width) {
          throw new Error(`Motion 9:16 viewport not portrait: ${JSON.stringify(motionPortraitParity.viewportRect)}`)
        }
        assertFullFrameClose(motionPortraitParity.fullFrame.directVsOffline, 'wf-motion-9x16-f10 directVsOffline')

        // Match Project back to 640x360 and return to Edit via Reveal in Main
        await clickButtonByText(cdp, '^Match Project$', 'Motion Match Project -> 640x360')
        await waitFor('comp-motion matched back to 640x360', async () => {
          try {
            await verifyProjectCoherence(cdp, null, {
              metaWidth: 640,
              metaHeight: 360,
              compositionSizes: { 'comp-motion': [640, 360] },
            })
            return true
          } catch {
            return null
          }
        })
        await clickTestId(cdp, 'motion-in-main-badge')
        await assertWorkspaceTab(cdp, 'edit', 'Reveal in Main back to Edit')

        // STAGE 6: Save -> Real MP4 Export -> 4-Way Full-Frame Parity -> Reload Verification
        await cdp.evalValue(`window.__m3Select?.([])`)
        const finalRev = await cdp.evalValue(`window.editorHost.session.revision()`)
        await saveAndWaitRevision(cdp, projectSavePath, finalRev, CMD_MOD)
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-motion': [640, 360] },
        })

        const checkFrames = [0, 45, 89, 94, 105]
        const { framePngs } = exportAndExtractFrames({
          editorCli,
          projectSavePath,
          mediaArgs,
          fromFrame: 0,
          toFrame: 112,
          framesToExtract: checkFrames,
          outDir,
          tag: 'wf-export',
        })

        const parityByFrame = {}
        for (const frame of checkFrames) {
          const res = await compareFrameParity({
            cdp,
            editorCli,
            projectSavePath,
            frame,
            outDir,
            mediaArgs,
            tag: `wf-f${frame}`,
            exportedFramePng: framePngs[frame],
          })
          assertFullFrameClose(res.fullFrame.directVsOffline, `wf-f${frame} directVsOffline`, DIRECT_PARITY_LIMITS)
          assertFullFrameClose(res.fullFrame.exportVsOffline, `wf-f${frame} exportVsOffline`, EXPORT_PARITY_LIMITS)
          assertFullFrameClose(res.fullFrame.exportVsDirect, `wf-f${frame} exportVsDirect`, EXPORT_PARITY_LIMITS)
          parityByFrame[`f${frame}`] = {
            directVsOffline: res.fullFrame.directVsOffline,
            exportVsDirect: res.fullFrame.exportVsDirect,
          }
        }

        // Reload from disk and verify gizmo transform UI + full-frame parity survive reload
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, finalRev)
        await verifyProjectCoherence(cdp, projectSavePath, {
          metaWidth: 640,
          metaHeight: 360,
          compositionSizes: { 'comp-motion': [640, 360] },
        })
        await clickTimelineItem(cdp, 'clip-pip')
        await clickTestId(cdp, 'clip-tab-transform')
        await sleep(160)
        const reloadedPipX = (await readPropertyInput(cdp, '^Position$', 0)).num
        const reloadedPipW = (await readPropertyInput(cdp, '^Size$', 0)).num
        const reloadedPipRot = (await readPropertySlider(cdp, '^Rotation$')).num
        if (
          Math.abs(reloadedPipX - pipAfterRot.x) > 2.5 ||
          Math.abs(reloadedPipW - pipAfterRot.width) > 3 ||
          Math.abs(reloadedPipRot - pipAfterRot.rotation) > 2
        ) {
          throw new Error(
            `Post-reload gizmo UI mismatch: reloaded=(x=${reloadedPipX},w=${reloadedPipW},rot=${reloadedPipRot}) expected=(x=${pipAfterRot.x},w=${pipAfterRot.width},rot=${pipAfterRot.rotation})`,
          )
        }
        await cdp.evalValue(`window.__m3Select?.([])`)
        const postReloadF105 = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 105,
          outDir,
          mediaArgs,
          tag: 'wf-post-reload-f105',
          exportedFramePng: framePngs[105],
        })
        assertFullFrameClose(postReloadF105.fullFrame.directVsOffline, 'wf-post-reload-f105 directVsOffline', DIRECT_PARITY_LIMITS)
        assertFullFrameClose(postReloadF105.fullFrame.exportVsDirect, 'wf-post-reload-f105 exportVsDirect', EXPORT_PARITY_LIMITS)

        return {
          editGizmo: { pipAfterMove, pipAfterScale, pipAfterRot, gizmoPixelDiff, stillSelectedAfterEsc },
          gizmo3d: {
            position: clip3dAfterDrag.transform3d.position,
            expected3dX: Number(expected3dX.toFixed(1)),
            diff3d,
          },
          entranceExit: { keyframeCount: animKeyframes.length, animUiF0, animUiF45, animUiF89 },
          timelineMouseEdit: {
            shrunkDuration: trimAfterShrink.durationInFrames,
            expectedTrimDur,
            movedFrom: trimAfterMove.from,
            expectedMovedFrom,
          },
          colorGrade: { params: baseAfterColor, colorGradePixelDiff },
          motionGizmo: { cmAfterMove, cmAfterScale },
          motionPortraitParity: motionPortraitParity.fullFrame.directVsOffline,
          parityByFrame,
          postReloadF105: postReloadF105.fullFrame.directVsOffline,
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
      console.error('--- live.jsonl tail ---\n' + fs.readFileSync(liveLogPath, 'utf8').slice(-3000))
    }
    throw err
  } finally {
    cleanupScratchDir(scratchDir)
  }
}

await main()
