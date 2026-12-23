#!/usr/bin/env node
// Live check, in the standalone app over CDP, that a person can take over a project an agent made through the CLI.
// It opens a copy of the shipped example film (docs/examples/library) and works on it with mouse and keyboard only:
// - camera: a value typed between two keyframes writes one key, moves the picture, and undo brings back every pixel;
//   a key is retimed; the camera is renamed, removed and brought back with its lanes;
// - 3D layers: picked in the picture by their outline, still selected after a second click, dragged by their handle;
// - nested compositions: opened by double click down to the typed text, whose selector lane takes a value;
// - the Motion tab opens the composition of the selected clip;
// - clips: two quick 3D edits both stay, a cut takes the selected clip, a paste lands on the playhead, one field
//   changes two clips as one undo step;
// - titles: a text typed in the inspector is one undo step, Ctrl/Cmd+S in the field saves it, nothing else changes;
// - save, back to the projects, reopen: the document and the picture are the ones the person left.
// Every edit must be one revision and one undo step.
// Needs `npm --prefix desktop/apps/standalone run build`.
// Usage: node desktop/scripts/e2e-agent-project.mjs [--out-dir <dir>] [--only=camera,3d-layers,nesting,clips,title]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  captureDirectPreviewPng,
  cleanupScratchDir,
  clickBackToProjects,
  clickTestId,
  clickTimelineItem,
  comparePngFullFrame,
  expandMotionLayer,
  getLiveSessionProject,
  saveAndWaitRevision,
} from './e2e-parity-helpers.mjs'
import {
  assertBuiltArtifacts,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const LIBRARY = path.join(import.meta.dirname, '../../docs/examples/library')
const PROJECT_ID = 'example-look-no-hands'
const CMD = process.platform === 'darwin' ? 4 : 2
// Mean absolute difference, 0 to 1, of two pictures of the same state.
const SAME = 0.0005
const CHANGED = 0.003

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-agent-project-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  const only = argv.find((arg) => arg.startsWith('--only='))?.slice('--only='.length).split(',')
  return { outDir, wants: (part) => !only || only.includes(part) }
}

function assert(condition, message, detail) {
  if (condition) return
  throw new Error(detail === undefined ? message : `${message}: ${JSON.stringify(detail)}`)
}

/** Copies the shipped library into a workspace, with the media paths the app expects there. */
function seedLibrary(workspace) {
  const project = path.join(workspace, 'projects', PROJECT_ID)
  fs.cpSync(path.join(LIBRARY, 'media'), path.join(workspace, 'media'), { recursive: true })
  fs.cpSync(path.join(LIBRARY, 'projects', PROJECT_ID), project, { recursive: true })
  const file = path.join(project, 'project.json')
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  for (const [id, media] of Object.entries(doc.media)) {
    doc.media[id] = path.join(workspace, 'media', id, path.basename(media))
  }
  fs.writeFileSync(file, JSON.stringify(doc))
  fs.writeFileSync(
    path.join(workspace, 'index.json'),
    JSON.stringify({ version: '1.0', updatedAt: 1, projects: [{ id: PROJECT_ID, name: doc.name, updatedAt: 1 }] }),
  )
  return file
}

/** Mouse, keyboard and document readers for one session. */
function person(cdp, outDir) {
  const timeline = async () => (await getLiveSessionProject(cdp)).doc.timeline
  const revision = async () => (await getLiveSessionProject(cdp)).revision
  const key = async (name, code, modifiers = 0) => {
    for (const type of ['keyDown', 'keyUp']) {
      await cdp.send('Input.dispatchKeyEvent', {
        type,
        key: name,
        code: name.length === 1 ? `Key${name.toUpperCase()}` : name,
        windowsVirtualKeyCode: code,
        modifiers,
      })
    }
  }
  const mouse = (type, x, y, buttons) =>
    cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons, clickCount: 1 })
  const locate = (selector) =>
    waitFor(`visible ${selector}`, () =>
      cdp.evalValue(`(() => {
        const e = document.querySelector(${JSON.stringify(selector)})
        if (!e) return null
        e.scrollIntoView({ block: 'center', inline: 'nearest' })
        const r = e.getBoundingClientRect()
        return r.width > 0 ? { x: r.x + r.width / 2, y: r.y + r.height / 2, w: r.width, value: e.value ?? '' } : null
      })()`),
    )
  const me = {
    timeline,
    revision,
    locate,
    lane: async (itemId, property, compositionId) => {
      const root = await timeline()
      const scope = compositionId ? root.compositions.find((c) => c.id === compositionId) : root
      const entry = (scope.keyframes ?? []).find((k) => k.itemId === itemId)
      return entry?.lanes?.find((lane) => lane.property === property)?.keyframes ?? []
    },
    async click(selector, count = 1) {
      const at = await locate(selector)
      await cdp.click(at.x, at.y, count)
    },
    async type(selector, text) {
      const at = await locate(selector)
      await cdp.click(at.x, at.y, 1)
      await key('a', 65, CMD)
      await cdp.send('Input.insertText', { text: String(text) })
      await key('Enter', 13)
    },
    /** Replaces the text of a field one letter at a time, and leaves the cursor in it. */
    async write(selector, text) {
      const at = await locate(selector)
      await cdp.click(at.x, at.y, 1)
      await key('a', 65, CMD)
      for (const letter of text) {
        await cdp.send('Input.insertText', { text: letter })
        await sleep(30)
      }
    },
    async drag(x, y, dx, dy) {
      await mouse('mouseMoved', x, y, 0)
      await mouse('mousePressed', x, y, 1)
      for (let i = 1; i <= 8; i++) {
        await mouse('mouseMoved', x + (dx * i) / 8, y + (dy * i) / 8, 1)
        await sleep(20)
      }
      await mouse('mouseReleased', x + dx, y + dy, 0)
    },
    escape: () => key('Escape', 27),
    undo: () => key('z', 90, CMD),
    shortcut: key,
    /** Clicks made inside select more clips. */
    async withShift(gesture) {
      const click = cdp.click
      cdp.click = async (x, y, clickCount) => {
        for (const type of ['mousePressed', 'mouseReleased']) {
          await cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount, modifiers: 8 })
        }
      }
      try {
        await gesture()
      } finally {
        cdp.click = click
      }
    },
    /** Moves the playhead and waits for the picture and the 3D outlines of that frame. */
    async seek(frame) {
      await mouse('mouseMoved', 800, 20, 0)
      await cdp.evalValue(`window.__m3Seek(${frame})`)
      await waitFor(`frame ${frame} on screen`, () => cdp.evalValue(`window.__m3Presented?.n === ${frame}`))
      await sleep(300)
    },
    async picture(name) {
      const file = path.join(outDir, `${name}.png`)
      await captureDirectPreviewPng(cdp, file)
      return file
    },
    async difference(a, b) {
      const m = await comparePngFullFrame(cdp, fs.readFileSync(a), fs.readFileSync(b))
      return m.meanAbsDiff ?? m.mae ?? m.mean ?? m
    },
    /** Runs one gesture and requires it to be exactly one revision. */
    async oneEdit(label, gesture) {
      const before = await revision()
      await gesture()
      await waitFor(`${label} to reach the session`, async () => (await revision()) > before)
      await sleep(400)
      const steps = (await revision()) - before
      assert(steps === 1, `${label} must be one revision`, steps)
    },
    outline: (itemId) =>
      cdp.evalValue(`(() => {
        const e = document.querySelector('[data-testid=layer3d-outline][data-item-id="${itemId}"]')
        if (!e) return null
        const m = e.getScreenCTM()
        return [...e.points].map((p) => [p.x * m.a + m.e, p.y * m.d + m.f])
      })()`),
    selected3d: () =>
      cdp.evalValue(
        `[...document.querySelectorAll('[data-testid=layer3d-outline][data-selected=true]')].map((e) => e.dataset.itemId)`,
      ),
    motionLayers: () =>
      cdp.evalValue(
        `[...document.querySelectorAll('[data-testid^=motion-layer-name-cell-]')].map((e) => e.dataset.testid.slice('motion-layer-name-cell-'.length))`,
      ),
  }
  return me
}

const testId = (id) => `[data-testid=${id}]`
const round = (points) => points.map(([x, y]) => [Math.round(x), Math.round(y)])

async function checkCamera(me) {
  await me.seek(300)
  const before = await me.picture('camera-before')
  const keys = (await me.lane('eye', 'x')).length
  const shown = Number((await me.locate(testId('scene3d-cam-pos-x'))).value)

  await me.oneEdit('camera position', () => me.type(testId('scene3d-cam-pos-x'), shown + 120))
  const lane = await me.lane('eye', 'x')
  const written = lane.find((k) => k.frame === 300)
  assert(lane.length === keys + 1 && Math.abs(written?.value - shown - 120) < 0.01, 'camera key at the playhead', written)
  const moved = await me.difference(before, await me.picture('camera-moved'))
  assert(moved > CHANGED, 'the picture follows the camera', moved)

  await me.oneEdit('undo of the camera position', me.undo)
  assert((await me.lane('eye', 'x')).length === keys, 'undo removes the camera key')
  const undone = await me.difference(before, await me.picture('camera-undone'))
  assert(undone < SAME, 'undo restores the picture', undone)

  await me.seek(298)
  assert((await me.lane('eye', 'x')).some((k) => k.frame === 298), 'the film has a camera key at 298')
  await me.oneEdit('camera key retiming', () => me.type(testId('scene3d-camera-keyframe-frame'), 299))
  const frames = (await me.lane('eye', 'x')).map((k) => k.frame)
  assert(frames.includes(299) && !frames.includes(298), 'the camera key moved', frames.slice(10, 20))
  await me.oneEdit('undo of the retiming', me.undo)

  await me.oneEdit('camera name', () => me.type(testId('scene3d-camera-name'), 'Main eye'))
  assert((await me.timeline()).cameras[0].name === 'Main eye', 'the camera is renamed')
  await me.oneEdit('undo of the name', me.undo)

  await me.seek(300)
  const lanes = (await me.timeline()).keyframes.find((k) => k.itemId === 'eye').lanes.length
  await me.oneEdit('camera removal', () => me.click(testId('scene3d-remove-camera-btn')))
  const without = await me.timeline()
  assert(!without.cameras?.length && !without.keyframes.some((k) => k.itemId === 'eye'), 'the camera and its keys are gone')
  await me.oneEdit('undo of the removal', me.undo)
  const back = (await me.timeline()).keyframes.find((k) => k.itemId === 'eye')
  const restored = await me.difference(before, await me.picture('camera-restored'))
  assert(back?.lanes.length === lanes && restored < SAME, 'undo restores the camera and its keys', { lanes, restored })
  return { keys, moved, undone, restored }
}

async function checkPicking(cdp, me) {
  await me.escape()
  await me.seek(300)
  const outline = await waitFor('outline of the terminal', () => me.outline('film-10'))
  const xs = outline.map(([x]) => x)
  const ys = outline.map(([, y]) => y)
  const centre = [(Math.min(...xs) + Math.max(...xs)) / 2, (Math.min(...ys) + Math.max(...ys)) / 2]
  const picks = async (label, x, y) => {
    await cdp.click(x, y, 1)
    await sleep(500)
    assert((await me.selected3d()).join() === 'film-10', `${label} selects the layer under the pointer`, await me.selected3d())
  }
  await picks('a click', centre[0], centre[1] + 120)
  await picks('a second click', centre[0] - 150, centre[1] - 60)

  const before = await me.picture('layer-before')
  const stored = JSON.stringify((await me.timeline()).items.find((i) => i.id === 'film-10'))
  const arrow = await cdp.evalValue(`(() => {
    const r = document.querySelector('[data-testid=gizmo3d-translate-x]').getBoundingClientRect()
    return { x: r.x + r.width * 0.7, y: r.y + r.height / 2 }
  })()`)
  await me.oneEdit('dragging the X handle', () => me.drag(arrow.x, arrow.y, 80, 0))
  const after = await waitFor('moved outline', async () => {
    const now = await me.outline('film-10')
    return now && Math.abs(now[0][0] - outline[0][0]) > 5 ? now : null
  })
  const shift = after[0][0] - outline[0][0]
  assert(Math.abs(shift - 80) < 12, 'the outline follows the pointer', { shift, from: round(outline), to: round(after) })
  assert((await me.difference(before, await me.picture('layer-moved'))) > CHANGED, 'the picture follows the handle')
  await me.oneEdit('undo of the drag', me.undo)
  assert(JSON.stringify((await me.timeline()).items.find((i) => i.id === 'film-10')) === stored, 'undo restores the layer')
  return { shift }
}

async function checkNesting(cdp, me) {
  await me.seek(120)
  await clickTimelineItem(cdp, 'film-10', true)
  await waitFor('Asking in Motion', async () => (await me.motionLayers()).includes('set-terminal-0'))
  await me.click(testId('motion-layer-span-set-terminal-0'), 2)
  await waitFor('Terminal in Motion', async () => (await me.motionLayers()).includes('terminal-3'))

  await cdp.evalValue(`document.querySelector('[data-testid=motion-layer-name-cell-terminal-3]').scrollIntoView({ block: 'center' })`)
  await expandMotionLayer(cdp, 'terminal-3')
  const field = 'input[data-dopesheet-property="textSelector:typed:r:start"]'
  const label = await cdp.evalValue(`document.querySelector(${JSON.stringify(field)})?.getAttribute('aria-label')`)
  assert(label && !label.includes(':r:'), 'the typed-text lane has a readable name', label)
  const lane = () => me.lane('terminal-3', 'textSelector:typed:r:start', 'terminal')
  const keys = (await lane()).length
  await me.seek(125)
  await me.oneEdit('typed-text value', () => me.type(field, 40))
  const written = (await lane()).find((k) => k.frame === 125)
  assert(written?.value === 40, 'the typed text takes a key at the playhead', { written, keys })
  await me.oneEdit('undo of the typed-text value', me.undo)
  assert((await lane()).length === keys, 'undo removes the typed-text key')

  await clickTestId(cdp, 'workspace-tab-edit')
  await sleep(1200)
  await clickTimelineItem(cdp, 'film-12')
  await clickTestId(cdp, 'workspace-tab-motion')
  await waitFor('the Motion tab on the selected clip', async () => (await me.motionLayers()).some((id) => id.startsWith('set-grade-')))
  await clickTestId(cdp, 'workspace-tab-edit')
  await sleep(1200)
  return { label }
}

async function checkClips(cdp, me) {
  const items = async () => (await me.timeline()).items
  const item = async (id) => (await items()).find((i) => i.id === id)

  await me.seek(300)
  await clickTimelineItem(cdp, 'film-10')
  await me.click(testId('clip-tab-vfx3d'))
  const [left, top] = (await item('film-10')).transform3d.position ?? [0, 0]
  const start = await me.revision()
  // No pause between the two: the second must not bring back the stored value of the first.
  await me.type(testId('scene3d-pos-x'), Math.round(left) + 40)
  await me.type(testId('scene3d-pos-y'), Math.round(top) + 30)
  await waitFor('two quick edits', async () => (await me.revision()) >= start + 2)
  const { position } = (await item('film-10')).transform3d
  assert(position[0] === Math.round(left) + 40 && position[1] === Math.round(top) + 30, 'two quick edits both stay', position)
  await me.oneEdit('undo of the second', me.undo)
  await me.oneEdit('undo of the first', me.undo)

  await me.seek(580)
  await clickTimelineItem(cdp, 'film-1')
  const before = JSON.stringify(await items())
  const count = (await items()).length
  await me.seek(580)
  await me.oneEdit('the cut', () => me.shortcut('c', 67, 1))
  assert((await items()).length === count + 1, 'only the selected clip is cut', (await items()).length - count)
  assert((await item('film-1')).durationInFrames === 580 - 537, 'the clip is cut at the playhead')
  await me.oneEdit('undo of the cut', me.undo)
  assert(JSON.stringify(await items()) === before, 'one undo joins the clip again')

  await clickTimelineItem(cdp, 'film-2')
  await me.seek(1000)
  await me.shortcut('c', 67, CMD)
  await me.oneEdit('the paste', () => me.shortcut('v', 86, CMD))
  const pasted = (await items()).filter((i) => !JSON.parse(before).some((old) => old.id === i.id))
  assert(pasted.length === 1 && pasted[0].from === 1000, 'the copy starts at the playhead', pasted.map((i) => i.from))
  await me.oneEdit('undo of the paste', me.undo)

  await clickTimelineItem(cdp, 'film-5')
  await me.withShift(() => clickTimelineItem(cdp, 'film-3'))
  const x = async () => [(await item('film-3')).transform.x, (await item('film-5')).transform.x]
  const old = await x()
  await me.click(testId('clip-tab-transform'))
  await waitFor('the position field', () =>
    cdp.evalValue(`(() => {
      const label = [...document.querySelectorAll('[role=tabpanel][data-state=active] *')].find((e) => !e.children.length && e.textContent.trim() === 'Position')
      let row = label
      while (row && !row.querySelector('input')) row = row.parentElement
      row?.querySelector('input').setAttribute('data-e2e', 'position-x')
      return Boolean(row)
    })()`),
  )
  await me.oneEdit('the position of two clips', () => me.type('[data-e2e=position-x]', 50))
  assert((await x()).join() === '50,50', 'both clips take the position', await x())
  await me.oneEdit('undo of the position', me.undo)
  assert((await x()).join() === old.join(), 'one undo restores both clips', { old, now: await x() })
}

async function checkTitle(cdp, me, projectFile) {
  await me.seek(150)
  await clickTimelineItem(cdp, 'film-0')
  await me.click(testId('clip-tab-content'))
  const title = (doc) => doc.items.find((i) => i.id === 'film-0')
  const before = title(await me.timeline())
  const field = '[role=tabpanel][data-state=active] textarea'
  await me.oneEdit('typing a title', () => me.write(field, 'LOOK, MY HANDS.'))
  assert(JSON.stringify(title(await me.timeline())).includes('LOOK, MY HANDS.'), 'the title is stored')
  await me.oneEdit('undo of the title', me.undo)
  assert(JSON.stringify(title(await me.timeline())) === JSON.stringify(before), 'one undo restores the title')
  await me.write(field, 'LOOK, MY HANDS.')
  await saveAndWaitRevision(cdp, projectFile, (await me.revision()) + 1, CMD)
  const after = title(await me.timeline())
  assert(JSON.stringify(after).includes('LOOK, MY HANDS.'), 'saving from the text field stores what was typed', after)
  const lost = Object.keys(before).filter((k) => !['text', 'textSpans', 'label'].includes(k) && JSON.stringify(before[k]) !== JSON.stringify(after[k]))
  assert(lost.length === 0, 'typing a title changes only its text', lost)
}

async function main() {
  const { outDir, wants } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-agent-project-'))
  const dirs = Object.fromEntries(['user', 'workspace', 'cache'].map((name) => [name, path.join(scratch, name)]))
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir)
  const projectFile = seedLibrary(dirs.workspace)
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
        const open = async (ready) => {
          await openProjectFromDashboard(cdp, PROJECT_ID)
          await waitForEditorReady(cdp, liveLog)
          // The panel of the 3D scene the first time, the title left selected the second.
          await me.locate(ready)
          await sleep(1500)
        }
        try {
          await open(testId('scene3d-cam-pos-x'))
          for (const [part, check] of [
            ['camera', () => checkCamera(me)],
            ['3d-layers', () => checkPicking(cdp, me)],
            ['nesting', () => checkNesting(cdp, me)],
            ['clips', () => checkClips(cdp, me)],
            ['title', () => checkTitle(cdp, me, projectFile)],
          ]) {
            if (!wants(part)) continue
            report[part] = (await check()) ?? true
            console.log(`${part}: ok`)
          }

          await me.escape()
          await me.seek(150)
          const left = await me.picture('left')
          const doc = JSON.stringify((await me.timeline()).items)
          await clickBackToProjects(cdp)
          await open('[data-timeline-item][data-item-id=film-0]')
          await me.seek(150)
          assert(JSON.stringify((await me.timeline()).items) === doc, 'the reopened document is the one that was left')
          report.reopened = await me.difference(left, await me.picture('reopened'))
          assert(report.reopened < SAME, 'the reopened picture is the one that was left', report.reopened)
          console.log('save and reopen: ok')
        } catch (error) {
          await cdp.capturePng(path.basename('failure.png')).catch(() => {})
          throw error
        }
      },
    })
    report.passed = true
  } finally {
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    cleanupScratchDir(scratch)
  }
  console.log(JSON.stringify(report))
}

main().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
