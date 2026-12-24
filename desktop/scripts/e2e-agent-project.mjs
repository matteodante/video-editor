#!/usr/bin/env node
// Live check, in the standalone app over CDP, that a person can take over a project an agent made through the CLI.
// It opens a copy of the shipped example film (docs/examples/library) and works on it with mouse and keyboard only:
// - a title clicked before any edit shows its inspector;
// - camera: a value typed between two keyframes writes one key, moves the picture, and undo brings back every pixel;
//   a key is retimed; the camera is renamed, removed and brought back with its lanes; a number that is limited
//   shows the stored one, and undo right after typing takes back what was typed; a new light is seen and takes a name;
// - 3D layers: picked in the picture by their outline, still selected after a second click, dragged by their handle;
// - nested compositions: opened by double click down to the typed text, whose selector lane takes a value;
// - the Motion tab opens the composition of the selected clip;
// - clips: the zoomed timeline scrolls to the playhead; two quick 3D edits both stay, a cut takes the selected clip, a paste lands on the playhead, one field
//   changes two clips as one undo step, and the size of two titles leaves each its text; the clip menu duplicates,
//   copies, pastes and cuts the clip under the pointer and no other;
// - titles: a text typed in the inspector is one undo step, also when undo comes at once or another clip is picked
//   while typing, Ctrl/Cmd+S in the field saves it, nothing else changes; Escape gives up a color;
// - save, back to the projects, reopen: the document and the picture are the ones the person left;
// - discard: the changes given up are gone at the next opening, without a recovery question;
// - close: a number still being typed when the window closes is offered back at the next opening.
// Every edit must be one revision and one undo step.
// Needs `npm --prefix desktop/apps/standalone run build`.
// Usage: node desktop/scripts/e2e-agent-project.mjs [--out-dir <dir>] [--only=camera,steering,3d-layers,nesting,clips,title,discard,close]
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
import { CMD, assert, differences, person, testId } from './e2e-person.mjs'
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
  await me.click(testId('scene3d-camera-show-keyframes'))
  const keyOf = async (frame) => (await me.lane('eye', 'x')).find((k) => k.frame === frame).id
  await me.click(`[data-testid="row-keyframe-x-${await keyOf(298)}"]`)
  const selecting = await me.revision()
  await me.write('input[aria-label="Local frame"]', '29')
  await me.shortcut('Backspace', 8)
  await sleep(400)
  assert((await me.revision()) === selecting, 'Backspace in a field erases what is typed, not the selected key')
  await me.oneEdit('camera key retiming', () => me.type('input[aria-label="Local frame"]', 299))
  const frames = (await me.lane('eye', 'x')).map((k) => k.frame)
  assert(frames.includes(299) && !frames.includes(298), 'the camera key moved', frames.slice(10, 20))
  await me.oneEdit('undo of the retiming', me.undo)
  await me.click(testId('scene3d-camera-show-keyframes'))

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

  const lights = async () => (await me.timeline()).lights ?? []
  const had = (await lights()).length
  await me.oneEdit('a new light', () => me.click(testId('scene3d-add-light-btn')))
  const lit = await me.difference(before, await me.picture('light-added'))
  // Only the edges of the panels take light in this film.
  assert((await lights()).length === had + 1 && lit > SAME / 5, 'a new light is seen in the picture', lit)
  const lightName = async () => (await me.locate(testId('light-name'))).value
  const ownName = await lightName()
  assert(ownName, 'a new light has a name')
  await me.oneEdit('light name', () => me.type(testId('light-name'), 'Lamp'))
  assert((await lights()).some((light) => light.name === 'Lamp'), 'the light is renamed', await lights())
  await me.oneEdit('undo of the light name', me.undo)
  await me.undoAtOnce('a light name', () => me.write(testId('light-name'), 'Torch'))
  assert(!(await lights()).some((light) => light.name === 'Torch'), 'undo takes back the name just typed')
  await waitFor('the field to show the stored name', async () => (await lightName()) === ownName)
  await me.escape()
  await me.oneEdit('undo of the light', me.undo)

  const samples = testId('scene3d-mb-samples')
  const sceneSamples = async () => (await me.timeline()).scene3d.motionBlur.samples
  const stored = await sceneSamples()
  const showsNumber = (selector, number) =>
    waitFor(`${selector} to show ${number}`, async () => Number((await me.locate(selector)).value) === number)
  await me.oneEdit('a number above the limit', () => me.type(samples, 500))
  assert((await sceneSamples()) === 64, 'the number is limited', await sceneSamples())
  await showsNumber(samples, 64)
  await me.oneEdit('undo of the number', me.undo)
  await showsNumber(samples, stored)
  await me.type(testId('scene3d-mb-preview-samples'), 0)
  await showsNumber(testId('scene3d-mb-preview-samples'), 1)
  await me.undoAtOnce('a number', () => me.write(samples, '32'))
  assert((await sceneSamples()) === stored, 'undo takes back the number just typed', await sceneSamples())
  await showsNumber(samples, stored)
  await me.escape()
  return { keys, moved, undone, restored, lit }
}

/** The camera moved in the picture itself, and seen from outside. */
async function checkSteering(cdp, me) {
  await me.seek(300)
  const picture = await me.locate('[data-engine-preview]')
  const before = await me.picture('steer-before')
  const eye = async () => JSON.stringify((await me.timeline()).keyframes.find((k) => k.itemId === 'eye'))
  const stored = await eye()
  for (const tool of ['orbit', 'pan', 'dolly']) {
    await me.click(testId(`scene3d-nav-${tool}`))
    const start = await me.revision()
    let live
    await me.drag(picture.x, picture.y, 90, 40, async () => {
      live = await me.newPicture(`steer-${tool}-live`, before)
      await me.escape()
    })
    assert((await me.difference(before, live)) > CHANGED, `the picture follows the ${tool} drag`)
    const givenUp = await me.difference(before, await me.newPicture(`steer-${tool}-given-up`, live))
    assert((await me.revision()) === start && givenUp < SAME, `Escape gives the ${tool} up`, givenUp)
    await me.oneEdit(`a camera ${tool}`, () => me.drag(picture.x, picture.y, 90, 40))
    const kept = await me.difference(live, await me.newPicture(`steer-${tool}-kept`, before))
    assert(kept < SAME, `the ${tool} is stored as it was shown`, kept)
    await me.oneEdit(`undo of the ${tool}`, me.undo)
    assert((await eye()) === stored, `undo restores the camera after the ${tool}`)
    await me.click(testId(`scene3d-nav-${tool}`))
  }

  await me.pick(testId('scene3d-view-select'), 'top')
  await sleep(600)
  const start = await me.revision()
  await me.click(testId('scene3d-fit'))
  await sleep(400)
  assert((await me.revision()) === start, 'looking from above changes nothing in the document')
  const handle = await me.locate(testId('scene3d-camera-handle'))
  const at = async () => Promise.all(['x', 'y', 'z'].map(async (axis) => (await me.lane('eye', axis)).find((k) => k.frame === 300)?.value))
  await me.oneEdit('the camera dragged from above', () => me.drag(handle.x, handle.y, 60, 0))
  const [x, y, z] = await at()
  assert(x !== undefined || z !== undefined, 'the drag makes a key at the playhead', [x, y, z])
  await me.oneEdit('undo of the drag', me.undo)
  assert((await eye()) === stored, 'undo restores the path of the camera')
  const far = await cdp.evalValue(
    `Math.max(...[...document.querySelectorAll('${testId('scene3d-camera-path-key')}')].map((e) => Number(e.dataset.frame)))`,
  )
  await me.click(`${testId('scene3d-camera-path-key')}[data-frame="${far}"]`)
  await waitFor('the playhead on the key clicked', () => cdp.evalValue(`window.__m3Presented?.n === ${far}`))
  await me.pick(testId('scene3d-view-select'), 'activeCamera')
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
  const before = await me.picture('typed-before')
  await me.oneEdit('typed-text value', () => me.type(field, 40))
  const written = (await lane()).find((k) => k.frame === 125)
  assert(written?.value === 40, 'the typed text takes a key at the playhead', { written, keys })
  const typed = await me.newPicture('typed-after', before)
  assert((await me.difference(before, typed)) > SAME, 'the preview of the composition shows the typed text')
  await me.oneEdit('undo of the typed-text value', me.undo)
  assert((await lane()).length === keys, 'undo removes the typed-text key')
  const undone = await me.difference(before, await me.newPicture('typed-undone', typed))
  assert(undone < SAME, 'undo restores the picture of the composition', undone)

  await clickTestId(cdp, 'workspace-tab-edit')
  await sleep(1200)
  await clickTimelineItem(cdp, 'film-12')
  await clickTestId(cdp, 'workspace-tab-motion')
  await waitFor('the Motion tab on the selected clip', async () => (await me.motionLayers()).some((id) => id.startsWith('set-grade-')))
  await clickTestId(cdp, 'workspace-tab-edit')
  await sleep(1200)
  return { label }
}

/** Zoomed in, the timeline scrolls to a playhead that jumps out of view. */
async function checkFollow(cdp, me) {
  const inView = () =>
    cdp.evalValue(`(() => {
      const view = document.querySelector('[data-timeline-scroll-container]').getBoundingClientRect()
      const at = document.querySelector('[data-playhead-handle]')?.getBoundingClientRect()
      return Boolean(at) && at.x >= view.x && at.x <= view.right
    })()`)
  for (let i = 0; i < 6; i++) await me.click('[aria-label="Zoom In"]')
  for (const frame of [1000, 40, 1000]) {
    await me.seek(frame)
    await waitFor(`the playhead at ${frame} in view`, inView)
  }
  const width = await cdp.evalValue(`(() => {
    const e = document.querySelector('[data-timeline-scroll-container]')
    return e.scrollWidth / e.clientWidth
  })()`)
  assert(width > 1.5, 'the timeline is zoomed in', width)
  await me.click('[aria-label="Zoom To Fit"]')
}

async function checkClips(cdp, me) {
  const items = async () => (await me.timeline()).items
  const item = async (id) => (await items()).find((i) => i.id === id)

  await checkFollow(cdp, me)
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

  // The menu acts on the clip under the pointer, not on the one selected before.
  await clickTimelineItem(cdp, 'film-5')
  await me.menu('film-3', 'Duplicate')
  await waitFor('the duplicate', async () => (await items()).length === count + 1)
  const twin = (await items()).filter((i) => !JSON.parse(before).some((old) => old.id === i.id))
  const source = await item('film-3')
  assert(twin.length === 1 && twin[0].text === source.text, 'only the clip under the pointer is duplicated', twin.map((i) => i.text))
  await me.oneEdit('undo of the duplicate', me.undo)
  await me.menu('film-3', 'Copy')
  await me.seek(1000)
  await me.oneEdit('the paste from the menu', () => me.menu('film-3', 'Paste'))
  assert((await items()).some((i) => i.from === 1000 && i.text === source.text), 'the menu pastes at the playhead')
  await me.oneEdit('undo of that paste', me.undo)
  await me.oneEdit('the cut from the menu', () => me.menu('film-3', 'Cut'))
  assert((await item('film-3')) === undefined && (await item('film-5')), 'the menu cuts only its clip')
  await me.oneEdit('undo of that cut', me.undo)
  assert(JSON.stringify(await items()) === before, 'the menu edits are all taken back')

  // Two clips with the same rotation: what is typed for one must not show on the other, nor reach it.
  const rotation = async (id) => (await item(id)).transform.rotation
  await clickTimelineItem(cdp, 'film-3')
  await me.click(testId('clip-tab-transform'))
  await me.oneEdit('a rotation left by picking another clip', async () => {
    await me.write(await me.field('Rotation'), '25')
    await clickTimelineItem(cdp, 'film-5')
  })
  assert((await rotation('film-3')) === 25 && (await rotation('film-5')) === 0, 'the rotation stays on its clip')
  assert((await me.shown(await me.field('Rotation'))) === 0, 'the other clip shows its own rotation')
  await me.oneEdit('undo of the rotation', me.undo)
  await clickTimelineItem(cdp, 'film-3')
  const alone = await me.field('Position')
  await me.undoAtOnce('a position', () => me.write(alone, '250'))
  assert((await me.shown(alone)) === Math.round((await item('film-3')).transform.x), 'the field shows the position undo brought back')
  await me.escape()

  await clickTimelineItem(cdp, 'film-5')
  await me.withShift(() => clickTimelineItem(cdp, 'film-3'))
  const x = async () => [(await item('film-3')).transform.x, (await item('film-5')).transform.x]
  const old = await x()
  await me.click(testId('clip-tab-transform'))
  const position2d = await me.field('Position')
  await me.oneEdit('the position of two clips', () => me.type(position2d, 50))
  assert((await x()).join() === '50,50', 'both clips take the position', await x())
  await me.oneEdit('undo of the position', me.undo)
  assert((await x()).join() === old.join(), 'one undo restores both clips', { old, now: await x() })

  const sizes = async () => [(await item('film-3')).fontSize, (await item('film-5')).fontSize]
  const oldSizes = await sizes()
  await me.click(testId('clip-tab-content'))
  const size = await me.field('Size')
  await me.oneEdit('the size of two titles', () => me.type(size, 90))
  assert((await sizes()).join() === '90,90', 'both titles take the size', await sizes())
  const texts = async () => [(await item('film-3')).text, (await item('film-5')).text]
  assert((await texts()).join() === 'SMOOTH.,0.15x slow motion', 'each title keeps its text', await texts())
  await me.oneEdit('undo of the size', me.undo)
  assert((await sizes()).join() === oldSizes.join(), 'one undo restores both sizes', { oldSizes, now: await sizes() })
}

async function checkTitle(cdp, me, projectFile) {
  await me.seek(150)
  await clickTimelineItem(cdp, 'film-0')
  await me.click(testId('clip-tab-content'))
  const title = (doc) => doc.items.find((i) => i.id === 'film-0')
  const before = title(await me.timeline())
  const field = '[role=tabpanel][data-state=active] textarea'

  const stored = await me.revision()
  const plain = await me.picture('title-color')
  await me.write('[role=tabpanel][data-state=active] input[autocapitalize=characters]', '00FF00')
  const colored = await me.newPicture('title-green', plain)
  const green = await me.difference(plain, colored)
  await me.escape()
  const given = await me.difference(plain, await me.newPicture('title-color-back', colored))
  assert(green > SAME && given < SAME, 'a color is seen while it is typed, and Escape takes it back', { green, given })
  assert((await me.revision()) === stored, 'a color given up is not an edit')
  // `#00F` on the way to `#00FF00`, then the picker is closed.
  await me.click('[role=tabpanel][data-state=active] button[title="Open color picker"]')
  await me.write('[data-radix-popper-content-wrapper] input[autocapitalize=characters]', '00FF0')
  await me.click(field)
  await waitFor('the picker to close', () => cdp.evalValue(`!document.querySelector('[data-radix-popper-content-wrapper]')`))
  await sleep(400)
  assert((await me.revision()) === stored, 'half a color code is not an edit')

  await me.oneEdit('typing a title', () => me.write(field, 'LOOK, MY HANDS.'))
  assert(JSON.stringify(title(await me.timeline())).includes('LOOK, MY HANDS.'), 'the title is stored')
  await me.oneEdit('undo of the title', me.undo)
  const isBack = async () => JSON.stringify(title(await me.timeline())) === JSON.stringify(before)
  assert(await isBack(), 'one undo restores the title')
  await me.undoAtOnce('a title', () => me.write(field, 'LOOK'))
  assert(await isBack(), 'undo right after typing takes back only what was typed')
  await me.oneEdit('a title left by picking another clip', async () => {
    await me.write(field, 'LOOK')
    await clickTimelineItem(cdp, 'film-4')
  })
  const next = (await me.timeline()).items.find((i) => i.id === 'film-4')
  assert(title(await me.timeline()).text === 'LOOK' && next.text !== 'LOOK', 'the typed text stays on its own clip', next.text)
  await me.oneEdit('undo of that title', me.undo)
  assert(await isBack(), 'one undo restores the title that was left')
  await clickTimelineItem(cdp, 'film-0')
  await me.click(testId('clip-tab-content'))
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
    const session = { userDataDir: dirs.user, workspaceDir: dirs.workspace, cacheDir: dirs.cache, outDir }
    await withElectronSession({
      ...session,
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
          // The file leaves out what has a default, and nothing was edited yet: the inspector must still open.
          await clickTimelineItem(cdp, 'film-0')
          await me.click(testId('clip-tab-content'))
          await me.locate('[role=tabpanel][data-state=active] textarea')
          // An empty place of the track, beside the clip, selects nothing.
          const clip = await me.locate('[data-timeline-item][data-item-id=film-0]')
          await cdp.click(clip.x + clip.w / 2 + 40, clip.y, 1)
          await me.locate(testId('scene3d-cam-pos-x'))
          for (const [part, check] of [
            ['camera', () => checkCamera(me)],
            ['steering', () => checkSteering(cdp, me)],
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
          const doc = await me.timeline()
          const changed = async () => differences(doc, await me.timeline()).slice(0, 8)
          await saveAndWaitRevision(cdp, projectFile, await me.revision(), CMD)
          await clickBackToProjects(cdp)
          await open('[data-timeline-item][data-item-id=film-0]')
          await me.seek(150)
          assert((await changed()).length === 0, 'the reopened document is the one that was left', await changed())
          report.reopened = await me.difference(left, await me.picture('reopened'))
          assert(report.reopened < SAME, 'the reopened picture is the one that was left', report.reopened)
          console.log('save and reopen: ok')

          if (wants('discard')) {
            // Left while the wheel still turns: a camera move is a change to save like any other.
            await me.escape()
            await me.seek(300)
            await me.click(testId('scene3d-nav-dolly'))
            const { x, y } = await me.locate('[data-engine-preview]')
            await cdp.send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY: 240 })
            await clickBackToProjects(cdp)
            await me.click(testId('unsaved-discard'))
            await open('[data-timeline-item][data-item-id=film-0]')
            assert((await changed()).length === 0, 'the camera move is given up', await changed())

            await clickTimelineItem(cdp, 'film-0')
            await me.click(testId('clip-tab-content'))
            await me.oneEdit('a title to give up', () => me.write('[role=tabpanel][data-state=active] textarea', 'GIVE UP'))
            await clickBackToProjects(cdp)
            await me.click(testId('unsaved-discard'))
            await open('[data-timeline-item][data-item-id=film-0]')
            const asked = await cdp.evalValue(`Boolean(document.querySelector('[data-testid=crash-recovery-dialog]'))`)
            assert(!asked, 'changes given up are not offered again')
            assert((await changed()).length === 0, 'the document is the saved one', await changed())
            console.log('discard: ok')
          }
          if (wants('close')) {
            await clickTimelineItem(cdp, 'film-0')
            await me.click(testId('clip-tab-transform'))
            // The session closes the window while the cursor is still in the field.
            await me.write(await me.field('Position'), '321')
          }
        } catch (error) {
          await cdp.capturePng('failure.png').catch(() => {})
          throw error
        }
      },
    })
    if (wants('close')) {
      await withElectronSession({
        ...session,
        run: async (cdp) => {
          await openProjectFromDashboard(cdp, PROJECT_ID)
          const me = person(cdp, outDir)
          await me.click(testId('crash-recovery-recover'))
          await waitFor('the recovered position', async () =>
            (await me.timeline()).items.find((i) => i.id === 'film-0').transform.x === 321,
          )
          console.log('close: ok')
        },
      })
    }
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
