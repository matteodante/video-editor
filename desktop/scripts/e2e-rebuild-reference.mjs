// The scene e2e-rebuild-by-hand.mjs makes again by hand: pieces of the shipped example film, as an agent wrote them.
import fs from 'node:fs'
import path from 'node:path'

const FILM = path.join(
  import.meta.dirname,
  '../../docs/examples/library/projects/example-look-no-hands/project.json',
)
export const FRAMES = 210
export const CAMERA_FRAMES = [0, 60, 120]

/** A person types two decimals. Smaller numbers are defaults nobody types. */
const typed = (value) =>
  JSON.parse(JSON.stringify(value), (_, v) => (typeof v === 'number' && Math.abs(v) >= 0.01 ? Math.round(v * 100) / 100 : v))

/** The value of a lane between its keys, read as a straight line. */
function valueAt(keys, frame) {
  const next = keys.findIndex((k) => k.frame >= frame)
  if (next <= 0) return keys[next === 0 ? 0 : keys.length - 1].value
  const [a, b] = [keys[next - 1], keys[next]]
  return a.value + ((b.value - a.value) * (frame - a.frame)) / (b.frame - a.frame)
}

const only = (entry, properties) => ({
  itemId: entry.itemId,
  links: [],
  expressions: [],
  lanes: entry.lanes
    .filter((lane) => !properties || properties.includes(lane.property))
    .map(({ property, keyframes }) => ({
      property,
      keyframes: CAMERA_FRAMES.map((frame, i) => ({
        frame,
        value: valueAt(keyframes, frame),
        easing: ['ease-out', 'ease-in-out', 'linear'][i],
      })),
    })),
})

/** The title, the painted card, the null with its sun, the sky, the scene and the camera of the film. */
export function referenceProject(id) {
  const film = JSON.parse(fs.readFileSync(FILM, 'utf8'))
  const { timeline } = film
  const compositions = timeline.compositions.filter((c) => c.id === 'cut-top')
  const card = timeline.compositions.find((c) => c.id === 'painted').items.find((i) => i.compositionId === 'cut-top')
  const lanes = (itemId) => timeline.keyframes.find((k) => k.itemId === itemId)
  const whole = { from: 0, durationInFrames: FRAMES }
  for (const composition of compositions) {
    composition.durationInFrames = FRAMES
    for (const item of composition.items) Object.assign(item, whole)
  }
  const items = [
    timeline.items.find((i) => i.id === 'film-0'),
    { ...card, ...whole, trackId: 'film-t1', sourceDuration: FRAMES },
    { ...timeline.items.find((i) => i.id === 'film-18'), ...whole, trackId: 'film-t2' },
  ]
  const lights = timeline.lights.filter((l) => l.id !== 'front').map((l) => ({ ...l, ...whole, trackId: 'film-t2' }))
  // The inspector shows the lens in millimetres, and the film says it in pixels.
  const [eye] = timeline.cameras
  const focalLengthMm = Math.round((eye.zoomPx * eye.filmSizeMm * 100) / film.metadata.width) / 100
  const zoom = (focalLengthMm * film.metadata.width) / eye.filmSizeMm
  const camera = { ...eye, ...whole, trackId: 'film-t2', focalLengthMm, zoomPx: zoom }
  const eyeLanes = only(lanes('eye'))
  for (const key of eyeLanes.lanes.find((lane) => lane.property === 'cameraZoom').keyframes) key.value = zoom
  return typed({
    ...film,
    id,
    name: 'Made by an agent',
    description: '',
    duration: FRAMES / film.metadata.fps,
    media: {},
    timeline: {
      ...timeline,
      tracks: timeline.tracks.slice(0, 3),
      items,
      compositions,
      lights,
      cameras: [camera],
      keyframes: [lanes('film-0'), only(lanes('film-18'), ['x', 'y', 'z']), eyeLanes],
    },
  })
}

/** What a clip, a light or a camera is when nobody said otherwise. */
const DEFAULTS = {
  fontStyle: 'normal',
  letterSpacing: 0,
  backgroundRadius: 0,
  underline: false,
  spanLayout: 'stack',
  speed: 1,
  maskMode: 'add',
  maskExpansion: 0,
  maskInvert: false,
  maskOpacity: 100,
  maskFeather: 0,
  cornerRadius: 0,
  // Of a range selector, a sky and the motion blur.
  mode: 'add',
  units: 'percent',
  offset: 0,
  shape: 'square',
  easeHigh: 0,
  easeLow: 0,
  randomizeOrder: false,
  randomSeed: 0,
  amount: 100,
  accumulateDof: true,
}
/** Names, places in the lists, and values that this kind of thing does not use. */
const LEFT_OUT = {
  every: ['id', 'trackId', 'label', 'aspectRatioLocked'],
  text: [],
  shape: ['fillColor'],
  composition: ['compositionId'],
  null: [],
  directional: ['falloff', 'radius', 'falloffDistance', 'coneAngleDeg', 'coneFeather', 'target', 'shadowFitCamera'],
  ambient: [
    ...['falloff', 'radius', 'falloffDistance', 'coneAngleDeg', 'coneFeather', 'target', 'shadowFitCamera'],
    ...['position', 'direction', 'castsShadows', 'shadowDarkness', 'shadowDiffusion', 'shadowBias'],
  ],
  // The lens in pixels follows from the one in millimetres, and a one-node camera looks at no point.
  camera: ['zoomPx', 'pointOfInterest'],
}
// The value under a lane is not shown: the keys are compared.
const LANE_OF = { x: ['position', 0], y: ['position', 1], z: ['position', 2], rotationX: ['rotation', 0], rotationY: ['rotation', 1], rotationZ: ['rotation', 2] }

/** One document in the terms of the other: a colour is typed in 256 steps, a single line carries its own style. */
function plain(value, key) {
  if (Array.isArray(value)) {
    return /colou?r/i.test(key) ? value.map((c) => Math.round(c * 255)) : value.map((v) => plain(v, key))
  }
  if (typeof value === 'number') {
    const steps = Math.abs(value) < 0.01 ? 1e5 : 100
    // A turn to the left is stored as the rest of the circle once the project is reopened.
    const turned = key === 'rotation' ? (value + 360) % 360 : value
    return Math.round(turned * steps) / steps
  }
  if (value === null || typeof value !== 'object') return value
  return Object.fromEntries(
    Object.entries(value)
      .filter(([name, v]) => v !== undefined && v !== DEFAULTS[name] && !['id', 'name'].includes(name))
      .map(([name, v]) => [name, plain(v, name)]),
  )
}

/** The scene of a document, for a comparison with one made in another way. */
export function sameTerms({ items, compositions, lights, cameras, scene3d, keyframes }) {
  const order = ['text', 'shape', 'composition', 'null']
  const lanesOf = (id) => keyframes.find((k) => k.itemId === id)?.lanes ?? []
  const one = (kind, { textSpans, ...rest }) => {
    const thing = structuredClone({ ...rest, ...(textSpans?.length === 1 ? textSpans[0] : {}) })
    for (const { property } of lanesOf(thing.id)) {
      const [vector, axis] = LANE_OF[property] ?? []
      const holder = thing.transform3d ?? thing
      if (vector && holder[vector]) holder[vector][axis] = 'keys'
    }
    if (thing.parentId) thing.parentId = 'the null'
    if (thing.layerStyles) for (const style of thing.layerStyles) delete style.secondaryColor
    for (const name of [...LEFT_OUT.every, ...LEFT_OUT[kind]]) {
      delete thing[name]
      if (thing.transform) delete thing.transform[name]
    }
    const lanes = lanesOf(rest.id).map(({ property, keyframes: keys }) => [
      property.replace(/:.*:/, ':'),
      keys.map((k) => [k.frame, plain(k.value), k.easing]),
    ])
    return { kind, name: rest.name, ...plain(thing), lanes: Object.fromEntries(lanes) }
  }
  const all = (list) =>
    list.toSorted((a, b) => order.indexOf(a.type) - order.indexOf(b.type)).map((item) => one(item.type, item))
  const { sky, ...air } = scene3d
  return {
    items: all(items),
    compositions: compositions.map(({ name, width, height, fps, durationInFrames, items: inside }) => ({
      ...{ name, width, height, fps, durationInFrames },
      items: all(inside),
    })),
    lights: lights.map((light) => one(light.kind, light)),
    camera: one('camera', cameras[0]),
    // The two ends of a gradient are of no use to a sky of one colour.
    scene: plain({ ...air, sky: { kind: sky.kind, color: sky.color, intensity: sky.intensity } }),
  }
}
