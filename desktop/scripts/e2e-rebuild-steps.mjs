// The gestures of e2e-rebuild-by-hand.mjs, in the order a person would make them.
import { CMD, testId } from './e2e-person.mjs'
import { FRAMES } from './e2e-rebuild-reference.mjs'
import { sleep, waitFor } from './e2e-smoke.mjs'

const PANEL = '[role=tabpanel][data-state=active]'
const EASES = { 'ease-in': 'Ease In', 'ease-out': 'Ease Out', 'ease-in-out': 'Ease In/Out' }

const hex = (color) =>
  (typeof color === 'string'
    ? color.slice(1)
    : color.map((c) => Math.round(c * 255).toString(16).padStart(2, '0')).join('')
  ).toUpperCase()
const percent = (value) => Math.round(value * 1e4) / 100

/** Minutes, seconds and frames, as the timing fields show them. */
function timecode(frames, fps) {
  const two = (n) => String(n).padStart(2, '0')
  const seconds = Math.floor(frames / fps)
  return `${two(Math.floor(seconds / 60))}:${two(seconds % 60)}.${two(frames % fps)}`
}

/** Finds controls the way a person does: by the words next to them. */
export function reader(cdp, me) {
  let marks = 0
  const mark = async (what, find) => {
    const name = `rebuild-${++marks}`
    await waitFor(what, () =>
      cdp.evalValue(`(() => {
        const panel = document.querySelector('${PANEL}') ?? document.body
        const seen = (e) => e.getBoundingClientRect().width > 0
        const e = (${find})(panel, seen)
        document.querySelector('[data-e2e=${name}]')?.removeAttribute('data-e2e')
        e?.setAttribute('data-e2e', '${name}')
        return Boolean(e)
      })()`),
    )
    return `[data-e2e=${name}]`
  }
  const inRow = (label, wanted, index = 0) =>
    mark(`${wanted} of ${label}`, `(panel, seen) => {
      let row = [...panel.querySelectorAll('*')].find((e) => seen(e) &&
        ((!e.children.length && e.textContent.trim() === ${JSON.stringify(label)}) || e.getAttribute('aria-label') === ${JSON.stringify(label)}))
      while (row && !row.matches(${JSON.stringify(wanted)}) && !row.querySelector(${JSON.stringify(wanted)})) row = row.parentElement
      return row?.matches(${JSON.stringify(wanted)}) ? row : row?.querySelectorAll(${JSON.stringify(wanted)})[${index}]
    }`)
  const button = (label) =>
    mark(`the ${label} button`, `(_, seen) => [...document.querySelectorAll('[role=option], [role=menuitem], button')].filter(seen).findLast((e) =>
      [e.getAttribute('aria-label'), e.title, e.dataset.tooltip, e.textContent.trim()].includes(${JSON.stringify(label)}))`)
  const ui = {
    set: async (label, value, index) => me.type(await inRow(label, 'input, [role=slider]', index), value),
    press: async (label) => me.click(await button(label)),
    toggleKey: async (label) => me.click(await inRow(label, testId('keyframe-toggle'))),
    turnOn: async (label) => me.click(await inRow(label, 'button')),
    color: async (value, shown) =>
      me.type(await mark(`the color ${shown}`, `(panel) => [...panel.querySelectorAll('input')].find((e) => e.value === '${shown}')`), hex(value)),
    async choose(shown, wanted) {
      await ui.press(shown)
      await sleep(200)
      await ui.press(wanted)
      await waitFor(`the ${shown} menu to close`, () => cdp.evalValue(`!document.querySelector('[role=menu], [role=listbox]')`))
      await sleep(200)
    },
    tab: (name) => me.click(testId(`clip-tab-${name}`)),
    async fields(values) {
      for (const [id, value] of Object.entries(values)) await me.type(testId(id), value)
    },
    async axes(prefix, values, within = '') {
      for (const [i, axis] of ['x', 'y', 'z'].entries()) await me.type(`${within}${testId(`${prefix}-${axis}`)}`, values[i])
    },
    async tick(id, wanted, within = '') {
      const box = within + testId(id)
      await me.locate(box)
      const isOn = () => cdp.evalValue(`document.querySelector('${box}').checked`)
      if ((await isOn()) === wanted) return
      await me.click(box)
      await waitFor(`${id} to turn ${wanted ? 'on' : 'off'}`, async () => (await isOn()) === wanted)
    },
    pick: (id, value, within = '') => me.pick(within + testId(id), value),
    diamond: (selector) =>
      mark(`the diamond of ${selector}`, `() => {
        let e = document.querySelector('${selector}')
        while (e && !e.querySelector('${testId('keyframe-toggle')}')) e = e.parentElement
        return e?.querySelector('${testId('keyframe-toggle')}')
      }`),
    async write(text) {
      await me.click(await mark('the text', `(panel) => panel.querySelector('textarea')`))
      await me.shortcut('a', 65, CMD)
      await cdp.send('Input.insertText', { text })
    },
    async font(family) {
      await ui.press('Inter')
      await sleep(300)
      await cdp.send('Input.insertText', { text: family })
      await sleep(500)
      await ui.press(family)
    },
    /** Opens or closes the keyframe panel with the mark on the clip. */
    async keyframes(itemId, verb) {
      const clip = `[data-timeline-item][data-item-id="${itemId}"]`
      await me.click(`${clip} button[aria-label="${verb} keyframe panel"]`)
      await sleep(300)
    },
    /** Picks a key in the keyframe panel and gives it a curve. */
    async ease(lane, key) {
      await me.click(`[data-testid="row-keyframe-${lane}-${key.id}"]`)
      await ui.press(`Set interpolation to ${EASES[key.easing]}`)
      await sleep(250)
    },
  }
  return ui
}

export async function newProject({ cdp, me, ui, ref }) {
  await ui.press('New Project')
  await me.type('#name', 'Made by hand')
  await me.click('#fps')
  await ui.press(`${ref.metadata.fps} fps`)
  await sleep(200)
  await ui.press('Create Project')
  await waitFor('the empty editor', () => cdp.evalValue(`Boolean(document.querySelector('[data-engine-preview]'))`))
  await sleep(800)
  await ui.set('Background', hex(ref.metadata.backgroundColor))
}

async function textStyle(ui, item) {
  await ui.font(item.fontFamily)
  await ui.set('Size', item.fontSize)
  if (item.letterSpacing) await ui.set('Spacing', item.letterSpacing)
  await ui.set('Line H.', item.lineHeight)
  await ui.set('Padding', item.textPadding)
  if (item.textAlign === 'left') await ui.press('Align Left')
  if (item.color !== '#ffffff') await ui.color(item.color, 'ffffff')
}

async function box(ui, { x, y, width, height, rotation }) {
  await ui.tab('transform')
  await ui.set('Position', x, 0)
  await ui.set('Position', y, 1)
  await ui.set('Size', width, 0)
  if (height !== width) await ui.set('Size', height, 1)
  if (rotation) await ui.set('Rotation', rotation)
}

export async function title({ me, ui, ref, find }) {
  const item = ref.timeline.items.find((i) => i.type === 'text')
  const [shade] = item.layerStyles
  const [animator] = item.textAnimators
  const lanes = ref.timeline.keyframes.find((k) => k.itemId === item.id).lanes
  const { fps } = ref.metadata

  await me.click(testId('sidebar-tab-text'))
  await ui.press('TextAdd Text')
  const id = await find((i) => i.type === 'text')
  await me.type(testId('clip-start'), timecode(item.from, fps))
  await me.type(testId('clip-duration'), timecode(item.durationInFrames, fps))
  await me.seek(item.from)
  await ui.tab('content')
  await ui.write(item.text)
  await textStyle(ui, item)

  await ui.press('Add Animator')
  await ui.set('Position Y', animator.properties.position[1])
  await ui.choose('Characters', 'Words')
  await ui.choose('+ Add Property', 'Blur')
  await ui.set('Blur', animator.properties.blur)
  const [first, last] = lanes.find((lane) => lane.property.startsWith('textSelector')).keyframes
  await ui.toggleKey('Start')
  await me.seek(item.from + last.frame)
  await ui.set('Start', last.value)

  await ui.tab('effects')
  await ui.choose('Add Style', 'Drop Shadow')
  await ui.set('Opacity', percent(shade.opacity))
  await ui.set('Angle', shade.angle)
  await ui.set('Distance', shade.distance)
  await ui.set('Size', shade.size)
  await ui.color(shade.color, '000000')

  await box(ui, item.transform)
  const [start, hold, end] = lanes.find((lane) => lane.property === 'opacity').keyframes
  for (const key of [start, hold]) {
    await me.seek(item.from + key.frame)
    await ui.toggleKey('Opacity')
  }
  await me.seek(item.from + end.frame)
  await ui.set('Opacity', percent(end.value))

  await ui.keyframes(id, 'Show')
  await ui.press('Animated')
  const stored = (await me.timeline()).keyframes.find((k) => k.itemId === id).lanes
  const keyAt = ({ frame, easing }, lane) => ({ easing, id: lane.keyframes.find((k) => k.frame === frame).id })
  const selector = stored.find((lane) => lane.property.startsWith('textSelector'))
  await ui.ease(selector.property, keyAt(first, selector))
  await ui.ease('opacity', keyAt(hold, stored.find((lane) => lane.property === 'opacity')))
  await ui.keyframes(id, 'Hide')
}

export async function card({ cdp, me, ui, ref, find }) {
  const composition = ref.timeline.compositions[0]
  const [mask, word] = composition.items
  await me.click(testId('workspace-tab-motion'))
  await ui.press('New empty comp')
  await me.type('#compose-name', composition.name)
  await me.type('#compose-width', composition.width)
  await me.type('#compose-height', composition.height)
  await me.type('#compose-duration', composition.durationInFrames / composition.fps)
  await ui.press('Create')
  await waitFor('the composition', async () => (await me.timeline()).compositions.length === 1)
  await sleep(600)

  const add = async (kind, count) => {
    await ui.choose('Add Item', kind)
    await waitFor(`the new ${kind}`, async () => (await me.timeline()).compositions[0].items.length === count)
    await sleep(500)
  }
  await add('Shape', 1)
  await box(ui, mask.transform)
  await ui.tab('content')
  await ui.turnOn('Use as Mask')
  await add('Text', 2)
  await ui.tab('content')
  await ui.write(word.text)
  await textStyle(ui, word)
  await box(ui, word.transform)
  await me.click(testId('motion-insert-into-main'))
  await sleep(600)
  await me.click(testId('workspace-tab-edit'))

  const item = ref.timeline.items.find((i) => i.type === 'composition')
  const id = await find((i) => i.type === 'composition')
  await me.click(`[data-timeline-item][data-item-id="${id}"]`)
  await me.type(testId('clip-start'), timecode(item.from, ref.metadata.fps))
  await box(ui, item.transform)
  await ui.tab('vfx3d')
  await me.click(testId('scene3d-toggle-is3d'))
  await ui.axes('scene3d-pos', item.transform3d.position)
  await ui.axes('scene3d-rot', item.transform3d.rotation)
  await me.click(testId('layer-material-enabled-toggle'))
  await ui.tick('layer-material-accepts-lights', item.material3d.acceptsLights)
  await ui.tick('layer-material-casts-shadows', item.material3d.castsShadows)
  await ui.fields({
    'layer-material-shadow-strength': percent(item.material3d.shadowStrength),
    'layer-material-roughness': item.material3d.roughness,
  })
}

/** Gives keys to fields of the open inspector, frame by frame, then their curves. */
async function keys({ me, ui }, id, from, lanes, fieldOf) {
  for (const [i, { frame }] of lanes[0].keyframes.entries()) {
    await me.seek(from + frame)
    for (const { property, keyframes } of lanes) {
      const { selector, shown = (value) => value } = fieldOf(property)
      const value = shown(keyframes[i].value)
      const isSame = i > 0 && value === shown(keyframes[i - 1].value)
      if (!isSame) await me.type(selector, value)
      // The diamond makes the first key and the ones that hold a value. The others come with the value typed.
      if (i === 0 || isSame) await me.click(await ui.diamond(selector))
    }
  }
  await waitFor('every key', async () => {
    const stored = (await me.timeline()).keyframes.find((k) => k.itemId === id)?.lanes ?? []
    return stored.length === lanes.length && stored.every((lane) => lane.keyframes.length === lanes[0].keyframes.length)
  })
}

async function eases({ me, ui }, id, lanes) {
  const stored = (await me.timeline()).keyframes.find((k) => k.itemId === id).lanes
  for (const { property, keyframes } of lanes) {
    const lane = stored.find((l) => l.property === property)
    for (const { frame, easing } of keyframes) {
      if (EASES[easing]) await ui.ease(property, { easing, id: lane.keyframes.find((k) => k.frame === frame).id })
    }
  }
}

export async function guide(c) {
  const { me, ui, ref, find } = c
  const item = ref.timeline.items.find((i) => i.type === 'null')
  const { lanes } = ref.timeline.keyframes.find((k) => k.itemId === item.id)
  await me.click(testId('scene3d-add-null-btn'))
  const id = await find((i) => i.type === 'null')
  await ui.tab('vfx3d')
  await keys(c, id, item.from, lanes, (axis) => ({ selector: testId(`scene3d-pos-${axis}`) }))
  await ui.keyframes(id, 'Show')
  await ui.press('Animated')
  await eases(c, id, lanes)
  await ui.keyframes(id, 'Hide')
}

export async function lights({ cdp, me, ui, ref }) {
  for (const [i, light] of ref.timeline.lights.entries()) {
    await me.click(testId('scene3d-add-light-btn'))
    await waitFor(`light ${i + 1}`, async () => (await me.timeline()).lights?.length === i + 1)
    await sleep(300)
    const own = `[data-e2e=light-${i}] `
    await cdp.evalValue(
      `document.querySelectorAll('${testId('scene3d-light-inspector')}')[${i}].setAttribute('data-e2e', 'light-${i}')`,
    )
    await ui.pick('light-kind-select', light.kind, own)
    await me.type(own + testId('light-name'), light.name)
    await me.type(`${own}${testId('light-color-input')} label input`, hex(light.color))
    await me.type(own + testId('light-intensity-input'), light.intensity)
    if (light.kind === 'ambient') continue
    const carrier = (await me.timeline()).items.find((item) => item.type === 'null')
    await ui.pick('light-parent-select', carrier.id, own)
    await ui.axes('light-pos', light.position, own)
    await ui.axes('light-dir', light.direction, own)
    await ui.tick('light-casts-shadows', light.castsShadows, own)
    await ui.pick('light-shadow-resolution', light.shadowResolution, own)
    await me.type(own + testId('light-shadow-light-size'), light.shadowLightSize)
    await me.type(own + testId('light-shadow-darkness'), light.shadowDarkness)
    await me.type(own + testId('light-shadow-diffusion'), light.shadowDiffusion)
    await me.type(own + testId('light-shadow-bias'), light.shadowBias)
    await ui.tick('light-shadow-fit-camera', false, own)
  }
}

export async function environment({ me, ui, ref }) {
  const { linearShading, sky, fog, motionBlur } = ref.timeline.scene3d
  await ui.tick('scene3d-linear-shading-toggle', linearShading)
  await ui.tick('scene3d-sky-toggle', true)
  await ui.pick('scene3d-sky-kind', sky.kind)
  await me.type(`${testId('scene3d-sky-color')} label input`, hex(sky.color))
  await ui.fields({ 'scene3d-sky-intensity': sky.intensity })
  await ui.tick('scene3d-fog-toggle', true)
  await ui.pick('scene3d-fog-mode', fog.mode)
  await me.type(`${testId('scene3d-fog-color')} label input`, hex(fog.color))
  await ui.fields({ 'scene3d-fog-end': fog.end, 'scene3d-fog-start': fog.start })
  await ui.tick('scene3d-motion-blur-toggle', true)
  await ui.fields({
    'scene3d-mb-shutter-degrees': motionBlur.shutterDegrees,
    'scene3d-mb-shutter-phase': motionBlur.shutterPhase,
    'scene3d-mb-samples': motionBlur.samples,
    'scene3d-mb-preview-samples': motionBlur.previewSamples,
  })
  await ui.tick('scene3d-mb-accumulate-dof', motionBlur.accumulateDof)
}

const CAMERA_FIELDS = {
  x: 'scene3d-cam-pos-x',
  y: 'scene3d-cam-pos-y',
  z: 'scene3d-cam-pos-z',
  rotationX: 'scene3d-cam-rot-x',
  rotationY: 'scene3d-cam-rot-y',
  rotationZ: 'scene3d-cam-rot-z',
  cameraZoom: 'scene3d-cam-focal',
  cameraFocusDistance: 'scene3d-dof-focus',
  cameraAperture: 'scene3d-dof-aperture',
}

export async function camera(c) {
  const { me, ui, ref } = c
  const [eye] = ref.timeline.cameras
  const { lanes } = ref.timeline.keyframes.find((k) => k.itemId === eye.id)
  await me.click(testId('scene3d-add-camera-btn'))
  await waitFor('the camera', async () => (await me.timeline()).cameras?.length === 1)
  await ui.pick('scene3d-camera-mode', eye.mode)
  await ui.fields({ 'scene3d-camera-name': eye.name, 'scene3d-cam-near': eye.nearPlane, 'scene3d-cam-far': eye.farPlane })
  await ui.tick('scene3d-dof-toggle', eye.dof.enabled)
  const { id } = (await me.timeline()).cameras[0]
  await keys(c, id, eye.from, lanes, (property) => ({
    selector: testId(CAMERA_FIELDS[property]),
    ...(property === 'cameraZoom' ? { shown: (zoom) => Math.round((zoom * eye.filmSizeMm * 100) / ref.metadata.width) / 100 } : {}),
  }))
  await me.click(testId('scene3d-camera-show-keyframes'))
  await eases(c, id, lanes)
  await me.click(testId('scene3d-camera-show-keyframes'))
}

/** Everything, in the order a person would make it. */
export async function rebuildScene({ cdp, me, ref }) {
  const find = async (test) => {
    let item
    await waitFor('the new clip', async () => (item = (await me.timeline()).items.find(test)))
    return item.id
  }
  const context = { cdp, me, ref, find, ui: reader(cdp, me) }
  for (const step of [newProject, title, card, guide, lights, environment, camera]) {
    await step(context)
    console.log(`${step.name}: made`)
  }
}
