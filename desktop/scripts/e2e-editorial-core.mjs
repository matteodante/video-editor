#!/usr/bin/env node
// Hidden CDP E2E for Slice 2A editorial core features:
//   1. Disable / enable a clip via context menu + hotkey D: dimmed timeline clip, preview removes clip,
//      single undo restores exact picture.
//   2. Open a nested composition, change its FPS via Composition Settings select: clips, duration,
//      keyframes and parent wrapper rescale in seconds, preview updates, single undo restores exact frames.
//   3. Inside a nested composition with local edits, modify project.json on disk via `editor apply`
//      (patching a text clip's text without `label`), click "Reload from disk" on the conflict banner:
//      the app stays inside the nested composition AND the text clip's auto-label updates.
// Usage: node desktop/scripts/e2e-editorial-core.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  captureDirectPreviewPng,
  cleanupScratchDir,
  clickTimelineItem,
  comparePngFullFrame,
  getLiveSessionProject,
  saveAndWaitRevision,
} from './e2e-parity-helpers.mjs'
import { CMD, assert, person, testId } from './e2e-person.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const PROJECT_ID = 'e2e-editorial-core'
const SAME = 0.001
const CHANGED = 0.03

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-editorial-core-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function makeVideoItem({
  id,
  trackId,
  from,
  durationInFrames,
  label,
  sourceStart = 0,
  sourceEnd = Math.min(90, durationInFrames),
}) {
  return {
    id,
    type: 'video',
    trackId,
    from,
    durationInFrames,
    label,
    mediaId: 'clip0',
    sourceWidth: 256,
    sourceHeight: 144,
    sourceFps: 30,
    sourceStart,
    sourceEnd,
    sourceDuration: 90,
    embeddedAudioMuted: true,
    volume: -60,
    effects: [],
    transform: {
      x: 0,
      y: 0,
      width: 640,
      height: 360,
      rotation: 0,
      opacity: 1,
      aspectRatioLocked: true,
    },
  }
}

function seedWorkspace(workspaceDir, fixtureCopy) {
  const now = Date.now()
  const mediaDir = path.join(workspaceDir, 'media', 'clip0')
  fs.mkdirSync(mediaDir, { recursive: true })
  const stat = fs.statSync(fixtureCopy)
  fs.writeFileSync(
    path.join(mediaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'clip0',
        storageType: 'path',
        filePath: fixtureCopy,
        fileName: path.basename(fixtureCopy),
        fileSize: stat.size,
        mimeType: 'video/mp4',
        duration: 3,
        width: 256,
        height: 144,
        fps: 30,
        frameRateIsConstant: true,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

  const project = {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Editorial Core',
    createdAt: now,
    updatedAt: now,
    duration: 6,
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#101820' },
    media: { clip0: fixtureCopy },
    timeline: {
      tracks: [
        { id: 'v1', name: 'V1', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: 0 },
        { id: 'v2', name: 'V2', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: -1 },
      ],
      items: [
        makeVideoItem({
          id: 'clip-a',
          trackId: 'v1',
          from: 0,
          durationInFrames: 90,
          label: 'Shot Alpha',
          sourceStart: 0,
          sourceEnd: 90,
        }),
        {
          id: 'comp-wrap',
          type: 'composition',
          trackId: 'v2',
          from: 100,
          durationInFrames: 60,
          label: 'Nested Title',
          compositionId: 'comp-nested',
          compositionWidth: 640,
          compositionHeight: 360,
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 60,
          sourceFps: 30,
          speed: 1,
          transform: {
            x: 0,
            y: 0,
            width: 640,
            height: 360,
            rotation: 0,
            opacity: 1,
            aspectRatioLocked: true,
          },
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [
        {
          id: 'comp-nested',
          name: 'Nested Title',
          editorKind: 'composite-2d',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 60,
          backgroundColor: '#142030',
          tracks: [
            { id: 'c-v1', name: 'V1', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: 0 },
            { id: 'c-v2', name: 'V2', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: -1 },
            { id: 'c-v3', name: 'V3', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: -2 },
          ],
          items: [
            makeVideoItem({
              id: 'inner-vid',
              trackId: 'c-v1',
              from: 0,
              durationInFrames: 60,
              label: 'Inner Clip',
              sourceStart: 0,
              sourceEnd: 60,
            }),
            {
              id: 'inner-txt',
              type: 'text',
              trackId: 'c-v2',
              from: 10,
              durationInFrames: 40,
              label: 'Old Headline',
              text: 'Old Headline',
              fontSize: 42,
              fontFamily: 'Space Grotesk',
              color: '#ffffff',
              transform: {
                x: 0,
                y: 0,
                width: 480,
                height: 90,
                rotation: 0,
                opacity: 1,
                aspectRatioLocked: false,
              },
            },
            {
              id: 'inner-custom-txt',
              type: 'text',
              trackId: 'c-v3',
              from: 10,
              durationInFrames: 40,
              label: 'Custom Banner',
              text: 'Original Sub',
              fontSize: 22,
              fontFamily: 'Space Grotesk',
              color: '#cbd5e1',
              transform: {
                x: 0,
                y: 110,
                width: 480,
                height: 50,
                rotation: 0,
                opacity: 1,
                aspectRatioLocked: false,
              },
            },
          ],
          transitions: [],
          keyframes: [
            {
              itemId: 'inner-vid',
              lanes: [
                {
                  property: 'opacity',
                  keyframes: [
                    { id: 'kf-op-1', frame: 10, value: 0.5, easing: 'linear' },
                    { id: 'kf-op-2', frame: 40, value: 1.0, easing: 'linear' },
                  ],
                },
              ],
            },
          ],
        },
      ],
    },
  }

  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify(
      {
        version: '1.0',
        updatedAt: now,
        projects: [{ id: PROJECT_ID, name: project.name, updatedAt: now }],
      },
      null,
      2,
    ),
  )
  const projDir = path.join(workspaceDir, 'projects', PROJECT_ID)
  fs.mkdirSync(projDir, { recursive: true })
  fs.writeFileSync(
    path.join(projDir, 'media-links.json'),
    JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }] }, null, 2),
  )
  const projectFile = path.join(projDir, 'project.json')
  fs.writeFileSync(projectFile, JSON.stringify(project, null, 2))
  return projectFile
}

async function openContextMenuOnItem(cdp, me, itemId) {
  const at = await me.locate(`[data-timeline-item][data-item-id="${itemId}"]`)
  for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
    await cdp.send('Input.dispatchMouseEvent', {
      type,
      x: at.x,
      y: at.y,
      button: 'right',
      buttons: type === 'mousePressed' ? 2 : 0,
      clickCount: 1,
    })
  }
  await me.locate(testId('clip-menu-toggle-enabled'))
}

async function runDisableClipScenario(cdp, me) {
  await me.seek(30)
  await sleep(600)
  const enabledPreview = await me.picture('01-clip-enabled-preview')
  await cdp.capturePng('01-clip-enabled-ui.png')

  // Open context menu on clip-a, screenshot it, then click Disable clip.
  await openContextMenuOnItem(cdp, me, 'clip-a')
  const menuText = await cdp.evalValue(
    `document.querySelector('[data-testid="clip-menu-toggle-enabled"]')?.textContent?.trim() ?? ''`,
  )
  assert(menuText.toLowerCase().includes('disable'), 'context menu offers Disable clip', menuText)
  await cdp.capturePng('02-clip-context-menu.png')

  await me.oneEdit('disable clip via context menu', () => me.click(testId('clip-menu-toggle-enabled')))
  await waitFor('clip-a marked disabled in DOM', () =>
    cdp.evalValue(`document.querySelector('[data-timeline-item][data-item-id="clip-a"]')?.getAttribute('data-disabled') === 'true'`),
  )
  const clipStyle = await cdp.evalValue(`(() => {
    const el = document.querySelector('[data-timeline-item][data-item-id="clip-a"]')
    const cs = el ? getComputedStyle(el) : null
    return cs ? { opacity: parseFloat(cs.opacity), filter: cs.filter } : null
  })()`)
  assert(clipStyle && clipStyle.opacity < 0.7, 'disabled clip is dimmed on timeline', clipStyle)

  const docDisabled = await me.timeline()
  const clipADisabled = docDisabled.items.find((i) => i.id === 'clip-a')
  assert(clipADisabled?.enabled === false, 'clip-a enabled=false in session', clipADisabled)

  const disabledPreview = await me.newPicture('03-clip-disabled-preview', enabledPreview)
  const disableDiff = await me.difference(enabledPreview, disabledPreview)
  assert(disableDiff > CHANGED, 'disabling clip removes it from preview', disableDiff)
  const gizmoVisibleWhenDisabled = await cdp.evalValue(
    `Boolean(document.querySelector('[data-gizmo="border"]'))`,
  )
  assert(!gizmoVisibleWhenDisabled, 'disabled clip must not render a transform gizmo over empty viewport')
  await cdp.capturePng('03-clip-disabled-ui.png')

  // Undo restores exact picture and clears disabled state in one step.
  await me.oneEdit('undo disable clip', me.undo)
  await waitFor('clip-a enabled again in DOM', () =>
    cdp.evalValue(`document.querySelector('[data-timeline-item][data-item-id="clip-a"]')?.getAttribute('data-disabled') === null`),
  )
  const restoredPreview = await me.newPicture('04-clip-restored-preview', disabledPreview)
  const restoreDiff = await me.difference(enabledPreview, restoredPreview)
  assert(restoreDiff < SAME, 'undo restores exact clip picture', restoreDiff)

  // Hotkey D toggles disable and enable cleanly.
  await clickTimelineItem(cdp, 'clip-a')
  await me.oneEdit('disable clip via hotkey D', () => me.shortcut('d', 68))
  assert(
    (await me.timeline()).items.find((i) => i.id === 'clip-a')?.enabled === false,
    'hotkey D disables clip',
  )
  await me.oneEdit('enable clip via hotkey D', () => me.shortcut('d', 68))
  assert(
    (await me.timeline()).items.find((i) => i.id === 'clip-a')?.enabled !== false,
    'second hotkey D re-enables clip',
  )
  return { menuText, clipStyle, disableDiff, restoreDiff }
}

async function runCompositionFpsScenario(cdp, me) {
  await clickTimelineItem(cdp, 'comp-wrap', true)
  await waitFor('nested composition layers visible', () =>
    cdp.evalValue(`Boolean(document.querySelector('[data-testid="motion-layer-name-cell-inner-txt"]'))`),
  )
  // Clear item selection so Composition Settings panel is shown.
  await me.escape()
  await me.locate(testId('composition-fps-select'))
  await me.seek(20)
  await sleep(600)
  await cdp.capturePng('05-comp-30fps-ui.png')
  const beforeFpsPreview = await me.picture('05-comp-30fps-preview')

  const compBefore = (await me.timeline()).compositions.find((c) => c.id === 'comp-nested')
  assert(compBefore?.fps === 30 && compBefore?.durationInFrames === 60, 'initial nested comp is 30fps/60fr', compBefore)

  // Open FPS select dropdown, screenshot it, pick 60 fps.
  await me.click(testId('composition-fps-select'))
  await waitFor('FPS dropdown options visible', () =>
    cdp.evalValue(`[...document.querySelectorAll('[role="option"]')].some((o) => o.textContent?.includes('60 fps'))`),
  )
  await cdp.capturePng('06-comp-fps-dropdown.png')
  await me.oneEdit('change nested composition fps to 60', async () => {
    const optRect = await cdp.evalValue(`(() => {
      const opt = [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent?.trim() === '60 fps')
      if (!opt) return null
      const r = opt.getBoundingClientRect()
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
    })()`)
    assert(optRect, '60 fps option found')
    await cdp.click(optRect.x, optRect.y, 1)
  })

  const rootAfter = await me.timeline()
  const comp60 = rootAfter.compositions.find((c) => c.id === 'comp-nested')
  assert(comp60?.fps === 60, 'composition fps changed to 60', comp60?.fps)
  assert(comp60?.durationInFrames === 120, 'composition duration doubled to 120 frames', comp60?.durationInFrames)
  const innerVid = comp60.items.find((i) => i.id === 'inner-vid')
  const innerTxt = comp60.items.find((i) => i.id === 'inner-txt')
  assert(innerVid?.durationInFrames === 120, 'inner video rescaled to 120 frames', innerVid)
  assert(innerTxt?.from === 20 && innerTxt?.durationInFrames === 80, 'inner text rescaled to [20, +80]', innerTxt)
  const kfFrames = (await me.lane('inner-vid', 'opacity', 'comp-nested')).map((k) => k.frame)
  assert(kfFrames[0] === 20 && kfFrames[1] === 80, 'inner video keyframes rescaled to [20, 80]', kfFrames)
  const wrapAfter = rootAfter.items.find((i) => i.id === 'comp-wrap')
  assert(wrapAfter?.sourceFps === 60, 'parent wrapper sourceFps updated to 60', wrapAfter)

  await me.seek(40)
  await sleep(500)
  const toolbarSpecs60 = await cdp.evalValue(
    `document.querySelector('[data-testid="toolbar-project-specs"]')?.textContent ?? ''`,
  )
  assert(
    toolbarSpecs60.includes('60fps') && toolbarSpecs60.includes('2s'),
    'toolbar header reflects active composition 60fps / 2s',
    toolbarSpecs60,
  )
  await cdp.capturePng('07-comp-60fps-ui.png')
  const afterFpsPreview = await me.picture('07-comp-60fps-preview')
  const fpsPreviewDiff = await me.difference(beforeFpsPreview, afterFpsPreview)
  assert(
    fpsPreviewDiff < 0.005,
    'frame 40 at 60fps matches frame 20 at 30fps (same real-time moment)',
    fpsPreviewDiff,
  )

  // Undo restores exact 30 fps frames atomically.
  await me.oneEdit('undo composition fps rescale', me.undo)
  const compRestored = (await me.timeline()).compositions.find((c) => c.id === 'comp-nested')
  assert(compRestored?.fps === 30 && compRestored?.durationInFrames === 60, 'undo restored 30fps/60fr', compRestored)
  const txtRestored = compRestored.items.find((i) => i.id === 'inner-txt')
  assert(txtRestored?.from === 10 && txtRestored?.durationInFrames === 40, 'undo restored text frames', txtRestored)
  const kfRestored = (await me.lane('inner-vid', 'opacity', 'comp-nested')).map((k) => k.frame)
  assert(kfRestored[0] === 10 && kfRestored[1] === 40, 'undo restored keyframe frames', kfRestored)

  return {
    beforeFpsPreview,
    rescaledDuration: comp60.durationInFrames,
    rescaledTextSpan: [innerTxt.from, innerTxt.durationInFrames],
    rescaledKeyframes: kfFrames,
    restoredKeyframes: kfRestored,
  }
}

async function runReloadInCompAndAutoLabelScenario(cdp, me, projectFile, compOldTextPreview) {
  const editorCli = findEditorCli()
  assert(editorCli, 'editor CLI binary must be built for disk patch test')

  // Ensure disk is synced at current revision, then make one unsaved local edit inside comp-nested
  // so an external disk edit surfaces the "Reload from disk" conflict banner.
  await saveAndWaitRevision(cdp, projectFile, await me.revision(), CMD)
  await me.click(testId('motion-layer-name-cell-inner-vid'))
  await me.oneEdit('local unsaved edit inside nested comp', () => me.shortcut('d', 68))
  const motionDisabledUi = await cdp.evalValue(`(() => {
    const cell = document.querySelector('[data-testid="motion-layer-name-cell-inner-vid"]')
    const span = document.querySelector('[data-testid="motion-layer-span-inner-vid"]')
    return {
      cellDisabled: cell?.getAttribute('data-disabled') ?? null,
      spanDisabled: span?.getAttribute('data-disabled') ?? null,
      cellOpacity: cell ? parseFloat(getComputedStyle(cell).opacity) : 1,
      spanOpacity: span ? parseFloat(getComputedStyle(span).opacity) : 1,
    }
  })()`)
  assert(
    motionDisabledUi.cellDisabled === 'true' &&
      motionDisabledUi.spanDisabled === 'true' &&
      motionDisabledUi.cellOpacity < 0.7 &&
      motionDisabledUi.spanOpacity < 0.7,
    'Motion workspace dims and marks disabled layers',
    motionDisabledUi,
  )

  // Apply an external edit on disk via Rust `editor apply` changing both inner-txt (auto-labeled)
  // and inner-custom-txt (custom user label "Custom Banner") without passing `label`.
  const patchCmd = JSON.stringify({
    op: 'patchItems',
    compositionId: 'comp-nested',
    patchesJson: JSON.stringify([
      { id: 'inner-txt', text: 'Updated From Disk' },
      { id: 'inner-custom-txt', text: 'Updated Sub' },
    ]),
    repairTransitions: false,
  })
  const cliEnv = { ...process.env }
  if (process.platform === 'win32') {
    const roots = [path.resolve(import.meta.dirname, '../..'), path.resolve(import.meta.dirname, '../../..')]
    const dllDirs = roots.flatMap((root) =>
      [
        path.join(root, 'vendor', 'ffmpeg', 'windows-x86_64', 'bin'),
        path.join(root, 'vendor', 'dxc', 'windows-x86_64'),
        path.join(root, 'vendor', 'onnxruntime', 'windows-x64'),
      ].filter((dir) => fs.existsSync(dir)),
    )
    if (dllDirs.length > 0) cliEnv.PATH = `${dllDirs.join(path.delimiter)}${path.delimiter}${cliEnv.PATH ?? ''}`
  }
  execFileSync(editorCli, ['apply', projectFile, '--in-place', '--command', patchCmd], {
    stdio: 'pipe',
    encoding: 'utf8',
    env: cliEnv,
  })

  // Verify Rust auto-updated `inner-txt` label while preserving `inner-custom-txt`'s custom name.
  const diskDoc = JSON.parse(fs.readFileSync(projectFile, 'utf8'))
  const diskCompItems = diskDoc.timeline.compositions.find((c) => c.id === 'comp-nested')?.items ?? []
  const diskTxt = diskCompItems.find((i) => i.id === 'inner-txt')
  const diskCustomTxt = diskCompItems.find((i) => i.id === 'inner-custom-txt')
  assert(
    diskTxt?.text === 'Updated From Disk' && diskTxt?.label === 'Updated From Disk',
    'editor apply auto-updated text clip label on disk',
    diskTxt,
  )
  assert(
    diskCustomTxt?.text === 'Updated Sub' && diskCustomTxt?.label === 'Custom Banner',
    'editor apply preserved custom text clip label on disk',
    diskCustomTxt,
  )

  // Wait for conflict banner inside the nested composition, screenshot it, then click "Reload from disk".
  await waitFor('external project conflict banner', () =>
    cdp.evalValue(`Boolean(document.querySelector('[data-testid="external-project-conflict-reload"]'))`),
    15_000,
  )
  await cdp.capturePng('08-conflict-banner-in-comp.png')
  await me.click(testId('external-project-conflict-reload'))

  // Wait for banner to dismiss and verify we STAYED inside comp-nested with the updated text label.
  await waitFor('conflict banner gone after reload', () =>
    cdp.evalValue(`!document.querySelector('[data-testid="external-project-conflict-notice"]')`),
    15_000,
  )
  await waitFor('reloaded text clip shows Updated From Disk inside nested comp', () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector('[data-testid="motion-layer-name-cell-inner-txt"]')
      return el && el.textContent?.includes('Updated From Disk') ? el.textContent.trim() : null
    })()`),
    15_000,
  )

  const reloadedDoc = await me.timeline()
  const reloadedCompItems = reloadedDoc.compositions.find((c) => c.id === 'comp-nested')?.items ?? []
  const reloadedTxt = reloadedCompItems.find((i) => i.id === 'inner-txt')
  const reloadedCustomTxt = reloadedCompItems.find((i) => i.id === 'inner-custom-txt')
  assert(
    reloadedTxt?.label === 'Updated From Disk' && reloadedTxt?.text === 'Updated From Disk',
    'reloaded session has updated text and auto-label',
    reloadedTxt,
  )
  assert(
    reloadedCustomTxt?.label === 'Custom Banner' && reloadedCustomTxt?.text === 'Updated Sub',
    'reloaded session preserved custom label while updating text',
    reloadedCustomTxt,
  )
  const stillInComp = await cdp.evalValue(
    `Boolean(document.querySelector('[data-testid="motion-layer-name-cell-inner-vid"]'))`,
  )
  assert(stillInComp, 'app stayed inside nested composition after Reload from disk')

  await me.escape()
  await me.seek(20)
  await sleep(600)
  await cdp.capturePng('09-reloaded-in-comp-ui.png')
  const reloadedPreview = await me.picture('09-reloaded-in-comp-preview')
  const textChangeDiff = await me.difference(compOldTextPreview, reloadedPreview)
  assert(
    textChangeDiff > 0.004,
    'reloaded nested composition preview reflects updated text',
    textChangeDiff,
  )
  // Verify the GPU engine stayed on comp-nested (rendering white "Updated From Disk" text over
  // testsrc2 bars) rather than falling back to Main (which has no text overlay at frame 20).
  const whiteTextPixels = await cdp.evalValue(`(async () => {
    const dataUrl = await window.__DEBUG__?.capturePreviewPng?.()
    if (typeof dataUrl !== 'string' || !dataUrl.startsWith('data:image/png;base64,')) return -1
    const img = new Image()
    img.src = dataUrl
    await img.decode()
    const c = document.createElement('canvas')
    c.width = img.naturalWidth
    c.height = img.naturalHeight
    const ctx = c.getContext('2d')
    ctx.drawImage(img, 0, 0)
    const y0 = Math.floor(c.height * 0.42)
    const h = Math.floor(c.height * 0.16)
    const { data } = ctx.getImageData(0, y0, c.width, h)
    let white = 0
    for (let i = 0; i < data.length; i += 4) {
      if (data[i] > 240 && data[i + 1] > 240 && data[i + 2] > 240) white++
    }
    return white
  })()`)
  assert(
    whiteTextPixels > 500,
    'GPU preview stayed on nested composition showing white text after Reload from disk',
    whiteTextPixels,
  )

  return {
    diskLabel: diskTxt.label,
    reloadedLabel: reloadedTxt.label,
    stillInComp,
    textChangeDiff,
    whiteTextPixels,
  }
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()

  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-editorial-core-'))
  const dirs = Object.fromEntries(['user', 'workspace', 'cache'].map((name) => [name, path.join(scratch, name)]))
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir)
  const fixtureCopy = path.join(dirs.workspace, 'media', 'clip0', path.basename(FIXTURE))
  fs.mkdirSync(path.dirname(fixtureCopy), { recursive: true })
  fs.copyFileSync(FIXTURE, fixtureCopy)
  const projectFile = seedWorkspace(dirs.workspace, fixtureCopy)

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
          await me.locate('[data-timeline-item][data-item-id="clip-a"]')
          await sleep(1000)

          report.disableClip = await runDisableClipScenario(cdp, me)
          console.log('disableClip: ok')

          report.compositionFps = await runCompositionFpsScenario(cdp, me)
          console.log('compositionFps: ok')

          report.reloadInComp = await runReloadInCompAndAutoLabelScenario(
            cdp,
            me,
            projectFile,
            report.compositionFps.beforeFpsPreview,
          )
          console.log('reloadInComp: ok')
        } catch (error) {
          await cdp.capturePng('failure.png').catch(() => {})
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
