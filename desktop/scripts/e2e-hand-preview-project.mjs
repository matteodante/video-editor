// The project of e2e-hand-preview.mjs, as an agent would write it: one stretch of the timeline for each check.
const FPS = 10
const FRAMES = 300
/** First frame of each stretch. */
export const STAGE = 0
export const TITLES = 100
export const RUN = 200
/** The stretch of the graded clips inside the one of the titles, and the frames of their keys. */
export const KEYED = { from: TITLES + 20, frames: 60 }

const RED = '#e5342b'
const BLUE = '#2b59e5'
const YELLOW = '#f0c419'

const track = (id, order) => ({
  ...{ id, name: id, order, kind: 'video', visible: true, muted: false, locked: false, solo: false, height: 44, volume: 0 },
})
const box = (x, y, width, height) => ({ x, y, width, height, rotation: 0, opacity: 1 })
const shape = (id, trackId, from, durationInFrames, fillColor, transform, more = {}) => ({
  ...{ id, trackId, from, durationInFrames, label: id, type: 'shape', shapeType: 'rectangle', fillColor, transform },
  ...more,
})
/** Lies flat on the ground, so it is seen from above. */
const onGround = (position) => ({
  transform3d: { position, scale: [100, 100, 100], anchor: [0, 0, 0], rotation: [-90, 0, 0], orientation: [0, 0, 0], is3d: true },
})
const title = (id, trackId, text, y, animator, from, durationInFrames) => ({
  ...{ id, trackId, from, durationInFrames, label: id, type: 'text', text, textSpans: text.split('\n').map((line) => ({ text: line })), color: '#ffffff', fontSize: 90, fontFamily: 'Anton' },
  ...{ fontWeight: 'normal', textAlign: 'left', verticalAlign: 'middle', lineHeight: 1, textPadding: 0 },
  transform: box(-250, y, 700, 260),
  textAnimators: [
    {
      ...{ id: animator, name: 'Lift', enabled: true, properties: { opacity: 100 } },
      selectors: [{ type: 'range', id: `range-${animator}`, basedOn: 'characters', start: 0, end: 100, smoothness: 100 }],
    },
  ],
})
const lane = (property, values) => ({
  property,
  keyframes: values.map(([frame, value], i) => ({ id: `${property}-${i}`, frame, value, easing: 'linear' })),
})
const lanes = (itemId, ...all) => ({ itemId, lanes: all, links: [], expressions: [] })
/** Straight above its point of interest, turned by a quarter. */
const fromAbove = (trackId, durationInFrames) => ({
  ...{ id: 'eye', name: 'Camera', trackId, from: 0, durationInFrames, mode: 'twoNode' },
  ...{ position: [0, -1200, 0], pointOfInterest: [0, 0, 0], orientation: [0, 0, 0], rotation: [0, 0, 90] },
  ...{ focalLengthMm: 36, filmSizeMm: 36, zoomPx: 1280, nearPlane: 20, farPlane: 30000 },
})
const wheels = (id, params) => ({ id, enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-color-wheels', params } })

export function handPreviewProject(id) {
  const [{ from }, { frames }] = [KEYED, KEYED]
  return {
    ...{ schemaVersion: '2.1', id, name: 'Seen by hand', description: '', createdAt: 1, updatedAt: 1, revision: 1 },
    metadata: { width: 1280, height: 720, fps: FPS, backgroundColor: '#20242c' },
    media: {},
    duration: FRAMES / FPS,
    timeline: {
      tracks: ['a', 'b', 'c', 'd'].map(track),
      items: [
        shape('card', 'a', STAGE, 100, RED, box(0, 0, 420, 240), onGround([60, 0, 0])),
        shape('mark', 'b', STAGE, 100, YELLOW, box(0, 0, 90, 90), onGround([-260, 0, 170])),
        title('two-lines', 'a', 'FIRST\nSECOND', -200, 'lift-a', TITLES, 100),
        title('one-line', 'b', 'MOVING', 150, 'lift-b', from, frames),
        shape('plain', 'c', TITLES, 100, BLUE, box(420, -180, 300, 240)),
        shape('graded', 'd', from, frames, '#8a7f70', box(420, 180, 300, 240), { effects: [wheels('grade', { temperature: 0 })] }),
        shape('runner', 'a', RUN, 100, YELLOW, box(-500, 0, 160, 160)),
        {
          ...{ id: 'nest', trackId: 'c', from: STAGE, durationInFrames: 100, label: 'Inner', type: 'composition' },
          ...{ compositionId: 'inner', compositionWidth: 1280, compositionHeight: 720 },
          ...{ sourceStart: 0, sourceDuration: 100, sourceFps: FPS, transform: box(440, -220, 320, 180) },
        },
      ],
      transitions: [],
      markers: [],
      keyframes: [
        lanes('one-line', lane('fontSize', [[0, 90], [50, 120]]), lane('textAnimator:lift-b:opacity', [[0, 100], [50, 100]])),
        lanes('graded', lane('effect:gpu-color-wheels:grade:temperature', [[0, 0], [50, 40]]), lane('effect:gpu-color-wheels:grade:shadowsHue', [[0, 0], [50, 0]])),
        lanes('runner', lane('x', [[0, -500], [99, 500]])),
      ],
      compositions: [
        {
          ...{ id: 'inner', name: 'Inner', editorKind: 'composite-2d', fps: FPS, width: 1280, height: 720, durationInFrames: 100 },
          tracks: [track('inner-a', 0)],
          items: [shape('inner-card', 'inner-a', 0, 100, BLUE, box(0, 0, 500, 300), onGround([0, 0, 0]))],
          transitions: [],
          keyframes: [],
          cameras: [fromAbove('inner-a', 100)],
        },
      ],
      cameras: [fromAbove('d', FRAMES)],
      lights: [],
    },
  }
}
