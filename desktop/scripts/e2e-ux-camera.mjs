import assert from 'node:assert/strict'
import { person, testId } from './e2e-person.mjs'
import { clickButtonByText, clickTimelineItem, seedSimpleWorkspace } from './e2e-parity-helpers.mjs'
import { sleep, waitFor } from './e2e-smoke.mjs'

// A real movie centred in a two-node camera. Both the lens and all three axes
// have known starting values, so that a gesture on the wrong target fails.
function seed(workspaceDir, fixture) {
  const track = (id, order) => ({
    id, name: id, order, kind: 'video', visible: true, muted: false, locked: false,
    solo: false, height: 48, volume: 0,
  })
  const zero = [0, 0, 0]
  const project = {
    id: 'camera-gesture', schemaVersion: '2.1', name: 'Camera gesture', description: '',
    createdAt: 1, updatedAt: 1, revision: 1, duration: 9,
    metadata: { width: 1280, height: 720, fps: 30, backgroundColor: '#db1724' },
    media: { movie: fixture },
    timeline: {
      tracks: [track('film', 0), track('camera', 1)],
      items: [{
        id: 'card', label: 'Card', trackId: 'film', from: 0, durationInFrames: 90,
        type: 'video', mediaId: 'movie', src: fixture, sourceStart: 0, sourceEnd: 90,
        sourceDuration: 90, sourceFps: 30, speed: 1,
        transform: { x: 0, y: 0, width: 840, height: 470, rotation: 0, opacity: 1 },
        transform3d: {
          is3d: true, position: zero, scale: [100, 100, 100],
          anchor: zero, rotation: zero, orientation: zero,
        },
      }],
      cameras: [{
        id: 'eye', name: 'Main', trackId: 'camera', from: 0, durationInFrames: 90,
        mode: 'twoNode', position: [0, 0, -1280], pointOfInterest: zero, orientation: zero,
        rotation: zero, focalLengthMm: 36, filmSizeMm: 36, zoomPx: 1280, nearPlane: 20,
        farPlane: 30000, enabled: true,
      }],
      markers: [], keyframes: [], transitions: [], compositions: [],
    },
  }
  project.timeline.compositions.push({
    id: 'nested', name: 'Nested', editorKind: 'sequence',
    width: 1280, height: 720, fps: 30, durationInFrames: 90,
    tracks: project.timeline.tracks,
    items: [{ ...project.timeline.items[0], id: 'inner-card' }],
    cameras: [{ ...project.timeline.cameras[0], id: 'inner-eye', position: [0, 0, -1800] }],
    transitions: [], keyframes: [],
  })
  project.timeline.items.push({
    id: 'instance', type: 'composition', compositionId: 'nested', trackId: 'film',
    label: 'Nested', from: 90, durationInFrames: 90, compositionWidth: 1280, compositionHeight: 720,
    transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
  })
  // The final shot is a tilted shape, so the side faces appear as depth increases.
  project.timeline.items.push({
    id: 'block', type: 'shape', shapeType: 'rectangle', trackId: 'film',
    label: 'Block', from: 180, durationInFrames: 90, fillColor: '#4c84d4',
    transform: { x: 0, y: 0, width: 750, height: 490, rotation: 0, opacity: 1 },
    transform3d: { ...project.timeline.items[0].transform3d, rotation: [15, 42, 0] },
  })
  project.timeline.lights = [{
    id: 'fill', name: 'Fill', trackId: 'camera', from: 180, durationInFrames: 90, kind: 'ambient',
    color: [1, 1, 1], intensity: 1, position: zero, target: zero, direction: [0, 0, 1],
    falloff: 'none', radius: 500, falloffDistance: 1000, coneAngleDeg: 55, coneFeather: 0.25,
    castsShadows: false, shadowDarkness: 0.85, shadowDiffusion: 1, shadowBias: 0.002,
    shadowResolution: 1024, shadowLightSize: 24, shadowFitCamera: true, enabled: true,
  }]
  seedSimpleWorkspace(workspaceDir, project, [{ id: 'movie', filePath: fixture }])
  return project.id
}

export async function run({ cdp, open, workspaceDir, out, fixture, shot, size }) {
  const me = person(cdp, out)
  const id = seed(workspaceDir, fixture)
  await cdp.send('Page.reload')
  await size(1600, 1000)
  await open(id)
  await me.seek(5)

  const wait = (label, condition) => waitFor(label, () => cdp.evalValue(condition), 8000)
  const visible = (id) => `document.querySelector('${testId(id)}')?.getClientRects().length > 0`
  const hint = async (text) => {
    await wait('drag hint ' + text, `(() => {
      const hint = document.querySelector('[data-testid=scene3d-drag-hint]')
      const rect = hint?.getBoundingClientRect()
      const monitor = hint?.closest('[role=region]').getBoundingClientRect()
      return hint?.textContent.includes('${text}') && rect.width && rect.left >= monitor.left &&
        rect.right <= monitor.right && rect.bottom <= monitor.bottom &&
        getComputedStyle(hint).pointerEvents === 'none'
    })()`)
  }
  const screen = (label, predicate) => wait(label, `(async () =>
    await window.__m3Grab('now') && (${predicate}))()`)
  const same = (name) => screen(name + ' restored', "window.__m3Diff('start', 'now') < 0.001")
  const live = (name) => screen(name + ' live', "window.__m3Diff('start', 'now') > 0.008")
  const finalView = () => wait('red border of pinned composition', `(async () => {
    const [r, g] = (await window.__m3Sample([[.1, .1]]))?.values?.[0] ?? []
    return r > .7 && g < .25 && window.__m3Presented.n >= 90
  })()`)
  const gesture = async (name, { x, y }, dx, dy, check, cancel = false, pinned = false) => {
    const before = await me.revision()
    const original = await me.timeline()
    await wait(name + ' baseline', "window.__m3Grab('start')")
    const drag = () => me.drag(x, y, dx, dy, async () => {
      await live(name)
      if (pinned) await finalView()
      assert.equal(await me.revision(), before, name + ' committed while dragging')
      if (cancel) await me.escape()
    })
    if (cancel) {
      await drag()
      assert.equal(await me.revision(), before, name + ' committed on Escape')
    } else {
      await me.oneEdit(name, drag)
      await live(name + ' committed')
      const changed = await me.timeline()
      if (pinned) {
        await finalView()
        assert.deepEqual(changed.cameras, original.cameras)
        const child = changed.compositions.find(c => c.id === 'nested')
        check(child.cameras[0], child.items[0].transform3d)
      } else {
        check(changed.cameras[0], changed.items[0].transform3d, changed)
      }
      await me.oneEdit('undo ' + name, me.undo)
    }
    await same(name)
    if (pinned) await finalView()
    const restored = await me.timeline()
    assert.deepEqual(restored.cameras, original.cameras)
    assert.deepEqual(restored.lights, original.lights)
    assert.deepEqual(restored.scene3d, original.scene3d)
    assert.deepEqual(restored.items.find(i => i.id === 'block').extrusion,
      original.items.find(i => i.id === 'block').extrusion)
    assert.deepEqual(restored.items[0].transform3d, original.items[0].transform3d)
    if (pinned) {
      assert.deepEqual(restored.compositions[0].cameras, original.compositions[0].cameras)
      assert.deepEqual(restored.compositions[0].items[0].transform3d, original.compositions[0].items[0].transform3d)
    }
    console.log('camera gesture verified', name)
  }
  await wait('direct camera tools', visible('scene3d-nav-look'))
  assert(!await cdp.evalValue(visible('scene3d-gizmo-rotate')))
  for (const [tool, dx, dy, check] of [
    ['look', 30, 20, camera => {
      assert.deepEqual(camera.position, [0, 0, -1280])
      assert(Math.abs(camera.pointOfInterest[0]) > 50)
    }],
    ['orbit', 65, 24, camera => {
      assert(Math.abs(camera.position[0]) > 100)
      assert(Math.abs(Math.hypot(...camera.position) - 1280) < 0.1)
    }],
    ['pan', 70, 32, camera => assert(Math.abs(camera.position[0]) > 60)],
    ['dolly', 0, -60, camera => assert(camera.position[2] > -1100)],
    ['roll', 70, 0, camera => assert(Math.abs(camera.rotation[2]) > 10)],
  ]) {
    await me.click(testId('scene3d-nav-' + tool))
    await hint('anteprima')
    await wait(tool + ' drag surface', `!!document.querySelector('[data-testid=scene3d-steer-surface][data-tool=${tool}]')`)
    const at = await me.locate(testId('scene3d-steer-surface'))
    if (tool === 'look') {
      await shot('turn-camera')
      await gesture('cancel look', at, dx, dy, null, true)
    }
    await gesture(tool, at, dx, dy, check)
    await me.escape()
    await wait('steering off', "!document.querySelector('[data-testid=scene3d-steer-surface][data-tool]')")
  }
  const disarmed = async (item) => {
    await wait('disarmed camera in ' + item, `!!document.querySelector('[data-timeline-item][data-item-id="${item}"]') &&
      !!document.querySelector('[data-testid=scene3d-nav-pan]:not([aria-disabled=true])') &&
      !!document.querySelector('[data-testid=scene3d-steer-surface]:not([data-tool])')`)
  }
  await me.pick(testId('scene3d-view-select'), 'top')
  await me.click(testId('scene3d-nav-pan'))
  await hint('anteprima')
  await me.pick(testId('scene3d-view-select'), 'activeCamera')
  await disarmed('card')
  await me.click(testId('scene3d-nav-look'))
  await hint('anteprima')
  await cdp.evalValue("window.__m3EnterComposition('nested', 'Nested')")
  await disarmed('inner-card')
  await me.click(testId('scene3d-nav-pan'))
  await hint('anteprima')
  await clickButtonByText(cdp, '^Principale$', 'main timeline')
  await disarmed('card')
  await me.seek(5)

  await clickTimelineItem(cdp, 'card')
  await me.click(testId('scene3d-gizmo-rotate'))
  await hint('anello colorato')
  await shot('rotate-layer')
  const topOfRing = () => wait('hittable top of rotation ring', `(() => {
    const circle = document.querySelector('[data-testid=gizmo3d-rotate-z]')
    const rect = circle?.getBoundingClientRect()
    if (!rect?.width) return null
    const x = rect.left + rect.width / 2, y = rect.top
    return circle.parentElement.contains(document.elementFromPoint(x, y)) ? { x, y, r: rect.width / 2 } : null
  })()`)
  const ring = await topOfRing()
  // Equal dx and dy used to cancel each other, even for this 90° turn.
  await gesture('cancel ring', ring, ring.r, ring.r, null, true)
  await gesture('quarter turn', ring, ring.r, ring.r, (_, layer) => {
    assert(Math.abs(layer.rotation[2] - 90) < 2, JSON.stringify(layer.rotation))
    assert.deepEqual(layer.position, [0, 0, 0])
  })
  await me.click(testId('clip-tab-vfx3d'))
  for (const [field, check] of [
    ['scene3d-rot-z', (_, layer) => assert.equal(layer.rotation[2], -32)],
    ['scene3d-cam-rot-z', camera => assert.equal(camera.rotation[2], -32)],
    ['scene3d-cam-orient-z', camera => assert.equal(camera.orientation[2], -32)],
  ]) {
    const target = await me.locate(testId(field))
    await gesture('cancel ' + field, target, -32, 0, null, true)
    await gesture(field, target, -32, 0, check)
  }
  // A frame change while the number is held must not write a key on a different frame.
  for (const field of ['scene3d-cam-rot-z', 'scene3d-rot-z']) {
    const { x, y } = await me.locate(testId(field))
    const revision = await me.revision()
    await wait('before seek', "window.__m3Grab('start')")
    await me.drag(x, y, -32, 0, async () => {
      await live(field)
      await me.shortcut('ArrowRight', 39)
      await wait('frame advanced while dragging', 'window.__m3Presented.n === 6')
    })
    await me.seek(5)
    assert.equal(await me.revision(), revision)
    await same('seek cancels ' + field)
    assert(await cdp.evalValue(visible(field)), 'ArrowRight also switched the active inspector tab')
    console.log('seek cancels scrub', field)
  }

  await cdp.evalValue("window.__m3EnterComposition('nested', 'Nested')")
  await disarmed('inner-card')
  await clickTimelineItem(cdp, 'inner-card')
  await me.click(testId('clip-tab-vfx3d'))
  await me.click(testId('pin-main-preview'))
  await finalView()
  for (const [field, check] of [
    ['scene3d-cam-rot-z', camera => assert.equal(camera.rotation[2], -38)],
    ['scene3d-rot-z', (_, layer) => assert.equal(layer.rotation[2], -38)],
  ]) {
    const target = await me.locate(testId(field))
    await gesture('cancel pinned ' + field, target, -38, 0, null, true, true)
    await gesture('pinned ' + field, target, -38, 0, check, false, true)
  }
  await me.click(testId('final-preview-indicator'))
  await clickButtonByText(cdp, '^Principale$', 'main timeline')
  await disarmed('card')
  await me.seek(185)
  await clickTimelineItem(cdp, 'block')
  await me.click(testId('clip-tab-vfx3d'))
  await me.oneEdit('extrude rectangle', () => me.click(testId('extrusion-enabled-toggle')))
  await wait('depth available', visible('extrusion-depth-input'))
  await me.seek(185)
  for (const [field, dx, check] of [
    ['extrusion-depth-input', 70, (_, __, timeline) =>
      assert.equal(timeline.items.find(i => i.id === 'block').extrusion.depth, 180)],
    ['light-intensity-input', -8, (_, __, timeline) =>
      assert(Math.abs(timeline.lights[0].intensity - 0.2) < 0.001)],
  ]) {
    const target = await me.locate(testId(field))
    await gesture('cancel ' + field, target, dx, 0, null, true)
    await gesture(field, target, dx, 0, check)
  }
  await me.oneEdit('add sky', () => me.click(testId('scene3d-sky-toggle')))
  await wait('sky intensity available', visible('scene3d-sky-intensity'))
  await me.seek(185)
  const sky = await me.locate(testId('scene3d-sky-intensity'))
  await gesture('cancel sky intensity', sky, -8, 0, null, true)
  await gesture('sky intensity', sky, -8, 0, (_, __, timeline) =>
    assert(Math.abs(timeline.scene3d.sky.intensity - 0.2) < 0.001))
  await me.oneEdit('remove sky', me.undo)
  await me.seek(5)
  await me.click(testId('workspace-tab-audio'))
  await sleep(350)
  await size(1280, 720)
  await clickTimelineItem(cdp, 'card')
  await me.click(testId('scene3d-gizmo-rotate'))
  await hint('anello colorato')
  const compact = await topOfRing()
  await shot('compact-layer')
  await gesture('compact quarter turn', compact, compact.r, compact.r, (_, layer) => {
    assert(Math.abs(layer.rotation[2] - 90) < 3, JSON.stringify(layer.rotation))
  })
  await me.click(testId('scene3d-more'))
  await me.click(testId('scene3d-nav-look'))
  await hint('anteprima')
  await shot('compact-camera')
  await me.escape()
  await wait('compact steering off', "!document.querySelector('[data-testid=scene3d-steer-surface][data-tool]')")
}
