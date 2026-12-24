#!/usr/bin/env node
// Live check, in the standalone app over CDP, that the picture of the preview tells the truth while a person edits.
// It opens e2e-hand-preview-project.mjs and compares pictures around each gesture:
// - above: a camera that looks straight down is orbited, moved, pushed and aimed at a layer. The picture stored is the
//   one shown during the drag, and undo brings back every pixel;
// - refusal: a camera that follows an expression cannot be moved. The preview keeps the stored picture and a message
//   says why, in words for a person;
// - titles: two titles with animators of their own take one opacity, each in its own place, and the size of the second
//   line does not reach the title that has one line;
// - wheels: a color with keys takes a key where the clip is, and says why it is disabled where the clip is not;
// - clips: two clips moved together, and a cut, which changes nothing in the picture;
// - nested: the camera of a composition, also when the person leaves while the wheel still turns;
// - playback: frames caught while it plays are the ones seen with the playhead at rest.
// Needs `npm --prefix desktop/apps/standalone run build`.
// Usage: node desktop/scripts/e2e-hand-preview.mjs [--out-dir <dir>] [--only=above,refusal,titles,wheels,clips,nested,playback]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { KEYED, RUN, STAGE, TITLES, handPreviewProject } from './e2e-hand-preview-project.mjs'
import { cleanupScratchDir, clickTimelineItem, dispatchOrThrow } from './e2e-parity-helpers.mjs'
import { assert, person, testId } from './e2e-person.mjs'
import { assertBuiltArtifacts, openProjectFromDashboard, sleep, waitFor, waitForEditorReady, withElectronSession } from './e2e-smoke.mjs'

const PROJECT_ID = 'seen-by-hand'
// Mean absolute difference, 0 to 1, of two pictures of the same state.
const SAME = 0.0005
const CHANGED = 0.002

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-hand-preview-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  const only = argv.find((arg) => arg.startsWith('--only='))?.slice('--only='.length).split(',')
  return { outDir, wants: (part) => !only || only.includes(part) }
}

function seed(workspace) {
  const project = handPreviewProject(PROJECT_ID)
  const dir = path.join(workspace, 'projects', PROJECT_ID)
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(path.join(dir, 'project.json'), JSON.stringify(project))
  const projects = [{ id: PROJECT_ID, name: project.name, updatedAt: 1 }]
  fs.writeFileSync(path.join(workspace, 'index.json'), JSON.stringify({ version: '1.0', updatedAt: 1, projects }))
}

/** Gestures of this project, and the pictures around them. */
function hands(cdp, me) {
  const own = {
    item: async (id) => (await me.timeline()).items.find((i) => i.id === id),
    /** An empty place of the picture selects nothing. */
    async selectNothing() {
      const { x, y, w } = await me.locate('[data-engine-preview]')
      await cdp.click(x - w * 0.42, y + w * 0.22, 1)
    },
    async select(...ids) {
      await clickTimelineItem(cdp, ids[0])
      for (const id of ids.slice(1)) await me.withShift(() => clickTimelineItem(cdp, id))
    },
    /** One edit that is seen, and an undo that brings back every pixel. `check` runs between the two. */
    async seenAndUndone(name, gesture, check) {
      const before = await me.picture(`${name}-before`)
      await me.oneEdit(name, gesture)
      const after = await me.newPicture(`${name}-after`, before)
      const seen = await me.difference(before, after)
      assert(seen > CHANGED, `${name} is seen in the picture`, seen)
      await check?.()
      await me.oneEdit(`undo of ${name}`, me.undo)
      const undone = await me.difference(before, await me.newPicture(`${name}-undone`, after))
      assert(undone < SAME, `undo of ${name} restores the picture`, undone)
      return seen
    },
    /** A drag of the camera: what is shown while it is held is what is stored. */
    async steer(name, tool, dx, dy, check) {
      const { x, y } = await me.locate('[data-engine-preview]')
      let live
      await me.click(testId(`scene3d-nav-${tool}`))
      const seen = await own.seenAndUndone(
        name,
        async () => {
          const before = await me.picture(`${name}-held-from`)
          await me.drag(x, y + 40, dx, dy, async () => {
            live = await me.newPicture(`${name}-live`, before)
          })
        },
        async () => {
          const kept = await me.difference(live, await me.picture(`${name}-kept`))
          assert(kept < SAME, `${name} is stored as it was shown`, kept)
          await check?.()
        },
      )
      await me.click(testId(`scene3d-nav-${tool}`))
      return seen
    },
  }
  return own
}

async function checkAbove(cdp, me, own) {
  await me.seek(STAGE + 30)
  await own.selectNothing()
  const eye = async () => (await me.timeline()).cameras[0]
  const report = {}
  report.turn = await own.steer('turning-above', 'orbit', 90, 0, async () => {
    const { position } = await eye()
    assert(Math.hypot(position[0], position[2]) < 0.01, 'a drag to the side turns the picture and leaves the camera above', position)
  })
  report.lower = await own.steer('leaving-the-top', 'orbit', 0, -60, async () => {
    const { position } = await eye()
    assert(position[1] > -1190 && Math.abs(Math.hypot(...position) - 1200) < 0.1, 'a drag up lowers the camera around its point', position)
  })
  report.pan = await own.steer('moving-above', 'pan', 90, 40)
  report.dolly = await own.steer('pushing-above', 'dolly', 90, 40)

  await own.select('mark')
  report.aim = await own.seenAndUndone(
    'aiming-above',
    () => me.click(testId('scene3d-aim')),
    async () => {
      const { position, rotation } = await eye()
      assert(position.join() === '0,-1200,0' && rotation[2] === 90, 'aiming keeps the place and the lean', { position, rotation })
      const picture = await me.locate('[data-engine-preview]')
      const outline = await me.outline('mark')
      const middle = [0, 1].map((axis) => outline.reduce((sum, point) => sum + point[axis], 0) / outline.length)
      const off = Math.hypot(middle[0] - picture.x, middle[1] - picture.y)
      assert(off < 8, 'the layer aimed at is in the middle', { off, middle, picture })
    },
  )
  return report
}

async function checkRefusal(cdp, me, own) {
  await me.seek(STAGE + 30)
  await own.selectNothing()
  const free = await me.picture('refused-free')
  await dispatchOrThrow(cdp, { op: 'setPropertyExpression', item_id: 'eye', target_property: 'x', source: '25', enabled: true })
  const before = await me.newPicture('refused-before', free)
  const start = await me.revision()
  const { x, y } = await me.locate('[data-engine-preview]')
  await me.click(testId('scene3d-nav-pan'))
  await me.drag(x, y + 40, 90, 40, () => sleep(500))
  const message = await waitFor('the reason of the refusal', () =>
    cdp.evalValue(`document.querySelector('[data-sonner-toast]')?.textContent ?? null`),
  )
  assert(message.includes('follows a link or an expression') && !/[{}]|invalid command/.test(message), 'the reason is for a person', message)
  await sleep(1000)
  const after = await me.difference(before, await me.picture('refused-after'))
  assert((await me.revision()) === start && after < SAME, 'a refused move leaves the project and the picture alone', after)
  await me.click(testId('scene3d-nav-pan'))
  await me.oneEdit('undo of the expression', me.undo)
  // Once the expression is gone the same gesture works.
  await own.steer('after-the-refusal', 'pan', 90, 40)
  return { message }
}

async function checkTitles(cdp, me, own) {
  const at = KEYED.from + 25
  await me.seek(at)
  await own.select('two-lines', 'one-line')
  await me.click(testId('clip-tab-content'))
  const opacity = async (id) => (await own.item(id)).textAnimators[0].properties.opacity
  const report = {}
  report.opacity = await own.seenAndUndone(
    'opacity-of-two-titles',
    async () => me.type(await me.field('Opacity'), 40),
    async () => {
      const key = (await me.lane('one-line', 'textAnimator:lift-b:opacity')).find((k) => k.frame === 25)
      assert(key?.value === 40 && (await opacity('one-line')) === 100, 'the title with keys takes a key', key)
      assert((await opacity('two-lines')) === 40, 'the other takes the value', await opacity('two-lines'))
      assert((await me.lane('two-lines', 'textAnimator:lift-a:opacity')).length === 0, 'and no key')
    },
  )
  const sizes = JSON.stringify(await me.lane('one-line', 'fontSize'))
  report.size = await own.seenAndUndone(
    'size-of-the-second-line',
    async () => me.type(await me.field('Size', 1), 60),
    async () => {
      const spans = (await own.item('two-lines')).textSpans
      assert(spans[1].fontSize === 60 && spans[0].fontSize !== 60, 'only the second line changes', spans)
      assert(JSON.stringify(await me.lane('one-line', 'fontSize')) === sizes, 'the title with one line takes no key')
    },
  )
  return report
}

async function checkWheels(cdp, me, own) {
  const lane = () => me.lane('graded', 'effect:gpu-color-wheels:grade:temperature')
  const field = 'input[name=dock-temperature]'
  // The panel shows 40 for each stored 1.
  const SHOWN = 80 * 40
  const at = KEYED.from + 25
  const keyAt = async () => (await lane()).find((k) => k.frame === 25)
  const reason = () =>
    cdp.evalValue(`document.querySelector('${field}').closest('[data-keyed-block]')?.dataset.tooltip ?? null`)
  await me.seek(at)
  const grade = async (...ids) => {
    await own.select(...ids)
    await me.click(testId('workspace-tab-color'))
    // The preview takes another size there.
    await sleep(1500)
  }
  await grade('graded')
  const report = {}
  report.alone = await own.seenAndUndone(
    'color-with-keys',
    () => me.type(field, SHOWN),
    async () => assert((await keyAt())?.value === 80, 'the color takes a key at the playhead', await lane()),
  )
  // One clip alone gives way to the clip under the playhead, two stay selected.
  await me.click(testId('workspace-tab-edit'))
  await sleep(800)
  await grade('plain', 'graded')
  await me.seek(TITLES + 5)
  assert(/clip/.test(await reason()), 'off the clip with keys the control says why it is disabled', await reason())
  const start = await me.revision()
  const { x, y, value: shown } = await me.locate(field)
  await cdp.click(x, y, 2)
  await cdp.send('Input.insertText', { text: '55' })
  // Leaving a field stores it. Enter outside a field renders the preview instead.
  await me.shortcut('Tab', 9)
  await sleep(600)
  const typed = (await me.locate(field)).value
  assert((await me.revision()) === start && typed === shown, 'a disabled color takes nothing', { typed, shown })
  // Only the hue of the lift has keys: what writes it is disabled, its level and the other wheels are not.
  const off = (selector) => cdp.evalValue(`document.querySelector(${JSON.stringify(selector)}).matches(':disabled')`)
  for (const selector of ['[aria-label="Adjust Lift wheel"]', '[aria-label="Reset Lift"]', 'input[name=dock-lift-red]']) {
    assert(await off(selector), `${selector} is disabled off the clip`)
  }
  for (const selector of ['input[name=dock-lift]', '[aria-label="Adjust Gain wheel"]', 'input[name=dock-gain-red]']) {
    assert(!(await off(selector)), `${selector} still works`)
  }
  await me.seek(at)
  assert((await reason()) === null, 'over the clip it works again', await reason())
  report.both = await own.seenAndUndone(
    'color-of-two-clips',
    () => me.type(field, SHOWN),
    async () => assert((await keyAt())?.value === 80, 'the clip with keys takes a key', await lane()),
  )
  await me.click(testId('workspace-tab-edit'))
  await sleep(800)
  return report
}

async function checkClips(cdp, me, own) {
  await me.seek(KEYED.from + 25)
  await own.select('plain', 'graded')
  await me.click(testId('clip-tab-transform'))
  const position = await me.field('Position')
  const moved = await own.seenAndUndone(
    'two-clips-moved',
    () => me.type(position, 250),
    async () => {
      const xs = [(await own.item('plain')).transform.x, (await own.item('graded')).transform.x]
      assert(xs.join() === '250,250', 'both clips take the position', xs)
    },
  )
  await own.select('plain')
  const whole = await me.picture('cut-before')
  await me.oneEdit('the cut', () => me.shortcut('c', 67, 1))
  await sleep(1000)
  const cut = await me.difference(whole, await me.picture('cut-after'))
  assert(cut < SAME, 'a cut changes nothing in the picture', cut)
  await me.oneEdit('undo of the cut', me.undo)
  return { moved, cut }
}

async function checkNested(cdp, me, own) {
  await me.seek(STAGE + 30)
  await own.selectNothing()
  const main = await me.picture('nested-main')
  const enter = async () => {
    await clickTimelineItem(cdp, 'nest', true)
    await waitFor('the composition in Motion', async () => (await me.motionLayers()).includes('inner-card'))
    await me.locate(testId('scene3d-nav-pan'))
    await sleep(1000)
  }
  const inner = async () => (await me.timeline()).compositions[0].cameras[0].position
  await enter()
  const report = {}
  report.pan = await own.steer('nested-pan', 'pan', 90, 40, async () => {
    assert((await me.timeline()).cameras[0].position.join() === '0,-1200,0', 'the camera of the main timeline stays')
  })

  const inside = await me.picture('nested-inside')
  const { x, y } = await me.locate('[data-engine-preview]')
  const start = await me.revision()
  await me.click(testId('scene3d-nav-dolly'))
  // Found first: the wheel rests after 0.3 s, and the person must be gone by then.
  const editTab = await me.locate(testId('workspace-tab-edit'))
  for (let i = 0; i < 3; i++) await cdp.send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY: -120 })
  await cdp.click(editTab.x, editTab.y, 1)
  await waitFor('the move left while the wheel turned', async () => (await me.revision()) === start + 1)
  assert((await inner())[1] > -1190, 'the move of the wheel is stored in the composition', await inner())
  const back = await me.newPicture('nested-back-in-main', inside)
  const from = { main: await me.difference(main, back), inside: await me.difference(inside, back) }
  // The nested clip is larger now, and it is the only thing that changed.
  assert(from.main > SAME && from.main < from.inside / 5, 'the preview shows the main timeline, with the new nested picture', from)
  await me.click(testId('scene3d-nav-dolly'))
  // Each timeline has a history of its own, so the step is taken back where it was made.
  await enter()
  await me.oneEdit('undo of the wheel', me.undo)
  assert((await inner())[1] === -1200, 'undo restores the camera of the composition', await inner())
  await me.click(testId('workspace-tab-edit'))
  const undone = await me.difference(main, await me.newPicture('nested-undone', inside))
  assert(undone < SAME, 'and the main timeline shows it', undone)
  return { ...report, ...from }
}

async function checkPlayback(cdp, me, outDir) {
  await me.seek(RUN + 5)
  const presented = () => cdp.evalValue('window.__m3Presented.n')
  const area = await cdp.evalValue(`(() => {
    const r = document.querySelector('[data-engine-preview] canvas').getBoundingClientRect()
    return { x: r.x, y: r.y, width: r.width, height: r.height, scale: 1 }
  })()`)
  const caught = new Map()
  await me.shortcut('Space', 32)
  await waitFor('playback', async () => (await presented()) > RUN + 8)
  const until = Date.now() + 6000
  while (caught.size < 5 && Date.now() < until) {
    const n = await presented()
    if (caught.has(n)) {
      await sleep(15)
      continue
    }
    const shot = await cdp.send('Page.captureScreenshot', { format: 'png', clip: area })
    // Kept only when no other frame came while the screen was read.
    if ((await presented()) !== n) continue
    const file = path.join(outDir, `playing-${n}.png`)
    fs.writeFileSync(file, Buffer.from(shot.data, 'base64'))
    caught.set(n, file)
  }
  await me.shortcut('Space', 32)
  await sleep(500)
  const stopped = await presented()
  await sleep(500)
  assert((await presented()) === stopped, 'playback stops')
  assert(caught.size >= 3, 'some frames are caught while it plays', [...caught.keys()])
  const report = {}
  for (const [n, file] of caught) {
    await me.seek(n)
    const still = await me.picture(`still-${n}`)
    const places = [await runnerPlace(cdp, file), await runnerPlace(cdp, still)]
    // The screenshot of the window rounds colors, so the pictures are not equal to the last digit.
    report[n] = { frames: places.map((place) => RUN + place * 99), difference: await me.difference(file, still) }
    assert(report[n].frames.every((frame) => Math.abs(frame - n) < 0.25), `frame ${n} shows its own moment`, report[n])
    assert(report[n].difference < CHANGED * 2, `frame ${n} plays as it stands still`, report[n])
  }
  return report
}

/** How far the yellow square is on its way, 0 to 1. A frame moves it by ten pixels of the project. */
async function runnerPlace(cdp, file) {
  const middle = await cdp.evalValue(`(async () => {
    const blob = await (await fetch('data:image/png;base64,${fs.readFileSync(file).toString('base64')}')).blob()
    const picture = await createImageBitmap(blob)
    const context = new OffscreenCanvas(picture.width, 1).getContext('2d')
    context.drawImage(picture, 0, -Math.floor(picture.height / 2))
    const { data } = context.getImageData(0, 0, picture.width, 1)
    const found = []
    for (let x = 0; x < picture.width; x++) if (data[x * 4] > 180 && data[x * 4 + 2] < 90) found.push(x + 0.5)
    return found.length ? found.reduce((sum, x) => sum + x, 0) / found.length / picture.width : null
  })()`)
  assert(middle !== null, 'the moving square is in the picture', file)
  return (middle * 1280 - 640 + 500) / 1000
}

async function main() {
  const { outDir, wants } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-hand-preview-'))
  const dirs = Object.fromEntries(['user', 'workspace', 'cache'].map((name) => [name, path.join(scratch, name)]))
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir)
  seed(dirs.workspace)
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
        const own = hands(cdp, me)
        try {
          await openProjectFromDashboard(cdp, PROJECT_ID)
          await waitForEditorReady(cdp, liveLog)
          await me.locate(testId('scene3d-cam-pos-x'))
          await sleep(1500)
          const untouched = JSON.stringify(await me.timeline())
          for (const [part, check] of [
            ['above', () => checkAbove(cdp, me, own)],
            ['refusal', () => checkRefusal(cdp, me, own)],
            ['titles', () => checkTitles(cdp, me, own)],
            ['wheels', () => checkWheels(cdp, me, own)],
            ['clips', () => checkClips(cdp, me, own)],
            ['nested', () => checkNested(cdp, me, own)],
            ['playback', () => checkPlayback(cdp, me, outDir)],
          ]) {
            if (!wants(part)) continue
            report[part] = await check()
            assert(JSON.stringify(await me.timeline()) === untouched, `${part} leaves the project as it was`)
            console.log(`${part}: ok`)
          }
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
  console.log(JSON.stringify(report))
}

main().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
