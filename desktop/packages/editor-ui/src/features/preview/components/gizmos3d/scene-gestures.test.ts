import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, LightLayout3d, Scene3dLayout } from '@editor/host-bridge'
import { useAutoKeyframeStore } from '@/features/keyframes/stores/auto-keyframe-store'
import { useSessionStore } from '@/features/preview/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useSelectionStore } from '@/shared/state/selection'
import {
  dollyView,
  orbitView,
  panView,
  type CameraViewPreset,
  type CustomCameraOrbit,
  type Vec3,
} from './math3d'
import { changedAxes, moveLightEdit, steerEdit, steerMove } from './scene-commands'
import {
  createWheelRun,
  dropEdit,
  editGesture,
  isGestureRunning,
  showEdit,
  startGesture,
  storeEdit,
  type Gesture,
} from './scene-edit'
import { createLatestRunner } from './scene-layout'
import { useScene3DViewportStore, viewIdOf } from './scene3d-viewport-store'
import { showsSceneBar } from './scene3d-viewport'
import { heldTool, wheelDragPx } from './steer-surface'

const real = useSessionStore.getState()
const EYE = { cameraId: 'eye', frame: 12, compositionId: null }

const previewCommand = vi.fn()
const clearPreviewPatch = vi.fn()
let sent: EditorCommand[] = []
/** What the engine does with a command that was sent. */
let engine: () => void = () => {}
/** The step of a refused command leaves the history. */
const refuse = () => useSessionStore.setState((s) => ({ undoEntries: s.undoEntries.slice(0, -1) }))

const fakeWindow = (document: object) =>
  vi.stubGlobal(
    'window',
    Object.assign(new EventTarget(), { setTimeout, clearTimeout, editorHost: { document } }),
  )

beforeEach(() => {
  sent = []
  engine = () => useSessionStore.setState((s) => ({ revision: s.revision + 1 }))
  previewCommand.mockClear()
  clearPreviewPatch.mockClear()
  fakeWindow({ previewCommand, clearPreviewPatch })
  useSessionStore.setState({
    revision: 1,
    flush: async () => engine(),
    undoEntries: [],
    submitTypedCommand: ((command: EditorCommand) => {
      sent.push(command)
      const step = { command: { type: 'STEER_CAMERA' }, timestamp: sent.length }
      useSessionStore.setState((s) => ({ undoEntries: [...s.undoEntries, step] }))
    }) as never,
  })
  useScene3DViewportStore.setState({
    orbits: {},
    liveEdit: null,
    viewTool: null,
    viewPreset: 'activeCamera',
  })
  useSelectionStore.getState().clearSelection()
})
afterEach(() => {
  usePreviewBridgeStore.setState({ mainPreview: null })
  vi.unstubAllGlobals()
  vi.useRealTimers()
  useAutoKeyframeStore.getState().reset()
  useSessionStore.setState({
    flush: real.flush,
    undoEntries: real.undoEntries,
    submitTypedCommand: real.submitTypedCommand,
    activeContextKey: real.activeContextKey,
    sessionOpen: real.sessionOpen,
  })
})

const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
const cross = (a: Vec3, b: Vec3): Vec3 => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
]
const unit = (v: Vec3): Vec3 => {
  const length = Math.hypot(...v)
  return [v[0] / length, v[1] / length, v[2] / length]
}

const WIDTH = 1920
/** Where the engine draws a point, in canvas pixels from the middle of the picture. */
function drawn(orbit: CustomCameraOrbit, point: Vec3): [number, number] {
  const yaw = (orbit.yawDeg * Math.PI) / 180
  const pitch = (orbit.pitchDeg * Math.PI) / 180
  const back: Vec3 = [
    Math.cos(pitch) * Math.sin(yaw),
    -Math.sin(pitch),
    -Math.cos(pitch) * Math.cos(yaw),
  ]
  const forward: Vec3 = [-back[0], -back[1], -back[2]]
  const right = unit(cross(forward, [0, -1, 0]))
  const up = cross(right, forward)
  const from: Vec3 = [
    point[0] - orbit.target[0] - back[0] * orbit.distance,
    point[1] - orbit.target[1] - back[1] * orbit.distance,
    point[2] - orbit.target[2] - back[2] * orbit.distance,
  ]
  const zoom = (WIDTH * 50) / 36
  return [(dot(from, right) / dot(from, forward)) * zoom, (-dot(from, up) / dot(from, forward)) * zoom]
}

const ORBIT: CustomCameraOrbit = { yawDeg: -35, pitchDeg: 25, distance: 3000, target: [40, -10, 200] }

describe('inspection views', () => {
  it('takes the scene along with the pointer', () => {
    const [x, y] = drawn(panView('customView1', ORBIT, 120, -45, WIDTH), ORBIT.target)
    expect(x).toBeCloseTo(120)
    expect(y).toBeCloseTo(-45)
  })

  it.each<[CameraViewPreset, Vec3]>([
    ['front', [-3, -2, 0]],
    ['back', [3, -2, 0]],
    ['top', [-3, 0, 2]],
    ['bottom', [-3, 0, -2]],
    ['left', [0, -2, 3]],
    ['right', [0, -2, -3]],
  ])('slides the %s view along its own picture', (preset, shift) => {
    const orbit = { ...ORBIT, target: [0, 0, 0] as const, distance: (WIDTH * 50) / 36 }
    panView(preset, orbit, 3, 2, WIDTH).target.forEach((value, axis) =>
      expect(value).toBeCloseTo(shift[axis]!),
    )
  })

  it('turns so that what is in front follows the pointer', () => {
    const front: Vec3 = [
      ORBIT.target[0] - 100 * Math.sin((35 * Math.PI) / 180),
      ORBIT.target[1],
      ORBIT.target[2] - 100 * Math.cos((35 * Math.PI) / 180),
    ]
    const [x, y] = drawn(ORBIT, front)
    const [turnedX] = drawn(orbitView(ORBIT, 30, 0), front)
    const [, tiltedY] = drawn(orbitView(ORBIT, 0, 30), front)
    expect(turnedX).toBeGreaterThan(x)
    expect(tiltedY).toBeGreaterThan(y)
    expect(orbitView(ORBIT, 0, 4000).pitchDeg).toBe(85)
  })

  it('comes closer to what is under the pointer', () => {
    const under = panView('customView1', ORBIT, -300, -150, WIDTH).target
    const at = drawn(ORBIT, under)
    expect(at[0]).toBeCloseTo(300)
    const nearer = dollyView('customView1', ORBIT, 0.5, WIDTH, [300, 150])
    expect(nearer.distance).toBe(1500)
    expect(drawn(nearer, under)[0]).toBeCloseTo(300)
    expect(drawn(nearer, under)[1]).toBeCloseTo(150)
  })

  it('moves without a tool with Alt, the middle button and the wheel, but not the camera', () => {
    const alt = { button: 0, altKey: true }
    expect(heldTool(alt, 'customView1')).toBe('orbit')
    expect(heldTool(alt, 'top')).toBe('pan')
    expect(heldTool({ button: 1, altKey: false }, 'customView1')).toBe('pan')
    expect(heldTool({ button: 0, altKey: false }, 'customView1')).toBeNull()
    expect(heldTool(alt, 'activeCamera')).toBeNull()
    expect(wheelDragPx({ deltaY: 100, deltaMode: 0, ctrlKey: false })).toBeGreaterThan(0)
  })

  it('remembers each view, shows the whole scene in a new one and again when asked', () => {
    const { setLayout, setOrbit, fitView } = useScene3DViewportStore.getState()
    const orbits = () => useScene3DViewportStore.getState().orbits
    const top = viewIdOf(null, 'top')
    const answer = (viewPreset: CameraViewPreset, distance: number) =>
      setLayout(
        {
          layers: [],
          cameras: [],
          lights: [],
          activeCameraId: null,
          fit: { yawDeg: 0, pitchDeg: 0, distance, target: [1, 2, 3] },
        } satisfies Scene3dLayout,
        { compositionId: null, viewPreset, revision: 1, edit: null },
      )
    answer('top', 5000)
    expect(orbits()[top]?.distance).toBe(5000)
    setOrbit(top, ORBIT)
    answer('customView1', 7000)
    answer('top', 5000)
    expect(orbits()[top]).toEqual(ORBIT)
    expect(orbits()[viewIdOf(null, 'customView1')]?.distance).toBe(7000)
    expect(orbits()[viewIdOf('precomp', 'top')]).toBeUndefined()
    fitView()
    expect(orbits()[top]?.distance).toBe(5000)
  })

  it('puts a tool away with a second press, a gizmo mode, or a view it cannot move', () => {
    const { toggleViewTool, setGizmoMode, setViewPreset } = useScene3DViewportStore.getState()
    const tool = () => useScene3DViewportStore.getState().viewTool
    toggleViewTool('pan')
    expect(tool()).toBe('pan')
    toggleViewTool('pan')
    expect(tool()).toBeNull()
    toggleViewTool('dolly')
    setGizmoMode('rotate')
    expect(tool()).toBeNull()
    toggleViewTool('orbit')
    setViewPreset('top')
    expect(tool()).toBeNull()
    toggleViewTool('pan')
    setViewPreset('activeCamera')
    expect(tool()).toBeNull()
    toggleViewTool('look')
    setViewPreset('front')
    expect(tool()).toBeNull()
    setViewPreset('activeCamera')
    toggleViewTool('roll')
    expect(tool()).toBe('roll')
    setViewPreset('customView1')
    expect(tool()).toBeNull()
  })

  it('disarms steering when changing composition but remembers the inspection angle', () => {
    const { toggleViewTool, setOrbit } = useScene3DViewportStore.getState()
    const view = viewIdOf(null, 'customView1')
    setOrbit(view, ORBIT)
    toggleViewTool('look')
    useSessionStore.setState({ activeContextKey: 'inside' })
    expect(useScene3DViewportStore.getState().viewTool).toBeNull()
    toggleViewTool('pan')
    useSessionStore.setState({ activeContextKey: real.activeContextKey })
    expect(useScene3DViewportStore.getState().viewTool).toBeNull()
    expect(useScene3DViewportStore.getState().orbits[view]).toEqual(ORBIT)
  })

  it('has the bar over a scene, not over a flat clip or while it plays', () => {
    const shown = { hasScene: true, isBusy: false, viewPreset: 'activeCamera', hasFlatSelection: false } as const
    expect(showsSceneBar(shown)).toBe(true)
    expect(showsSceneBar({ ...shown, hasFlatSelection: true })).toBe(false)
    expect(showsSceneBar({ ...shown, hasFlatSelection: true, viewPreset: 'top' })).toBe(true)
    expect(showsSceneBar({ ...shown, isBusy: true })).toBe(false)
    expect(showsSceneBar({ ...shown, hasScene: false })).toBe(false)
  })
})

describe('commands for the scene', () => {
  it('steers the camera with a drag, around the selected layer', () => {
    expect(steerMove('orbit', 20, 10, 0.5, [1, 2, 3])).toEqual({
      type: 'orbit',
      yawDeg: -7,
      pitchDeg: 3.5,
      pivot: [1, 2, 3],
    })
    expect(steerMove('look', 20, 10, 0.5, [1, 2, 3])).toEqual({
      type: 'look', yawDeg: -7, pitchDeg: 3.5, rollDeg: 0,
    })
    expect(steerMove('pan', 20, -10, 0.5, null)).toEqual({ type: 'pan', x: 40, y: -20 })
    const away = steerMove('dolly', 0, 50, 0.5, null)
    expect(away.type === 'dolly' && away.factor).toBeGreaterThan(1)
    expect(steerMove('roll', 100, 40, 2, [1, 2, 3])).toEqual({
      type: 'look',
      yawDeg: 0,
      pitchDeg: 0,
      rollDeg: 35,
    })
  })

  it('names the values the person wants keyed', () => {
    useAutoKeyframeStore.getState().toggleAutoKeyframeEnabled('eye', 'z')
    useAutoKeyframeStore.getState().toggleAutoKeyframeEnabled('eye', 'opacity')
    const edit = steerEdit({ ...EYE, compositionId: 'c' }, { type: 'aim', itemId: 'card' })
    expect(edit.commands).toEqual([
      {
        op: 'steerCamera',
        composition_id: 'c',
        camera_id: 'eye',
        frame: 12,
        move: { type: 'aim', itemId: 'card' },
        keyed: ['z'],
      },
    ])
  })

  it('leaves the axes nobody moved', () => {
    expect(changedAxes([1, 5.00049, 3], [1, 2, 3])).toEqual([null, 5, null])
  })

  it('turns a directional light and moves the others', () => {
    const light = {
      id: 'sun',
      position: [0, -100, 0],
      target: [0, 0, 0],
    } as unknown as LightLayout3d
    const patch = (kind: LightLayout3d['kind'], moved: Parameters<typeof moveLightEdit>[2]) =>
      (moveLightEdit({ ...light, kind }, null, moved).commands[0] as { patch: unknown }).patch
    expect(patch('directional', { position: [-100, -100, 0] })).toEqual({
      direction: [0.707, 0.707, 0],
    })
    expect(patch('directional', { target: [0, -100, 50] })).toEqual({ direction: [0, 0, 1] })
    expect(patch('spot', { target: [0, 10, 0] })).toEqual({ target: [0, 10, 0] })
    expect(patch('point', { position: [5, 6, 7] })).toEqual({ position: [5, 6, 7] })

    const framed = moveLightEdit({ ...light, kind: 'point' }, 'comp-1', { position: [5, 6, 7] }, 42)
      .commands[0]
    expect(framed).toMatchObject({
      op: 'updateLight3d',
      composition_id: 'comp-1',
      light_id: 'sun',
      frame: 42,
      patch: { position: [5, 6, 7] },
    })
  })
})

describe('gesture', () => {
  const orbit = () =>
    editGesture((dx, dy) => steerEdit(EYE, steerMove('orbit', dx, dy, 1, null)), null)
  const pointer = (type: string, x: number, y: number, pointerId = 1) =>
    window.dispatchEvent(
      Object.assign(new Event(type), { pointerId, clientX: x, clientY: y }) as PointerEvent,
    )
  const press = { pointerId: 1, clientX: 100, clientY: 100, target: null }
  const live = () => useScene3DViewportStore.getState().liveEdit

  it('shows what it stores, and stores the last of it once', async () => {
    startGesture(press, orbit())
    pointer('pointermove', 101, 101)
    expect(previewCommand).not.toHaveBeenCalled()
    pointer('pointermove', 150, 100)
    pointer('pointermove', 500, 500, 2)
    pointer('pointermove', 160, 120)
    expect(previewCommand).toHaveBeenCalledTimes(2)
    expect(live()?.revision).toBe(1)
    expect(sent).toEqual([])
    pointer('pointerup', 160, 120)
    expect(sent).toEqual([previewCommand.mock.lastCall![0]])
    pointer('pointermove', 200, 200)
    expect(previewCommand).toHaveBeenCalledTimes(2)
    await vi.waitFor(() => expect(live()).toBeNull())
    // The commit has ended the preview.
    expect(clearPreviewPatch).not.toHaveBeenCalled()
  })

  it('takes the picture back when the engine refuses', async () => {
    engine = refuse
    startGesture(press, orbit())
    pointer('pointermove', 150, 100)
    pointer('pointerup', 150, 100)
    await vi.waitFor(() => expect(clearPreviewPatch).toHaveBeenCalledTimes(1))
    expect(live()).toBeNull()
  })

  it('takes the picture back when the engine refuses it after storing something else', async () => {
    engine = () => {
      refuse()
      useSessionStore.setState((s) => ({ revision: s.revision + 1 }))
    }
    startGesture(press, orbit())
    pointer('pointermove', 150, 100)
    pointer('pointerup', 150, 100)
    await vi.waitFor(() => expect(clearPreviewPatch).toHaveBeenCalledTimes(1))
    expect(live()).toBeNull()
  })

  it('leaves the picture to the composition opened while the edit is stored', async () => {
    startGesture(press, orbit())
    pointer('pointermove', 150, 100)
    pointer('pointerup', 150, 100)
    useSessionStore.setState({ activeContextKey: 'other', undoEntries: [] })
    await vi.waitFor(() => expect(live()).toBeNull())
    expect(clearPreviewPatch).not.toHaveBeenCalled()
  })

  it('previews and cancels a nested edit on the pinned main monitor only', () => {
    const compositionId = 'nested'
    useSessionStore.setState({ activeContextKey: compositionId })
    const edit = steerEdit({ ...EYE, compositionId }, steerMove('roll', 40, 0, 1, null))
    showEdit(edit, compositionId)
    expect(previewCommand).toHaveBeenLastCalledWith(edit.commands[0], compositionId)
    dropEdit()
    expect(clearPreviewPatch).toHaveBeenLastCalledWith(compositionId)
    usePreviewBridgeStore.setState({
      mainPreview: { id: compositionId, first: 0, end: 50, toMain: n => n, toLocal: n => n },
    })
    showEdit(edit, compositionId)
    expect(previewCommand).toHaveBeenLastCalledWith(edit.commands[0], undefined)
    expect(live()?.compositionId).toBe(compositionId)
    dropEdit()
    expect(clearPreviewPatch).toHaveBeenLastCalledWith(undefined)
  })

  it('stores nothing after Escape', () => {
    startGesture(press, orbit())
    pointer('pointermove', 150, 100)
    window.dispatchEvent(Object.assign(new Event('keydown'), { key: 'Escape' }))
    pointer('pointerup', 150, 100)
    expect(clearPreviewPatch).toHaveBeenCalledTimes(1)
    expect(live()).toBeNull()
    expect(sent).toEqual([])
  })

  it.each<[string, () => void]>([
    ['the window loses the focus', () => window.dispatchEvent(new Event('blur'))],
    [
      'the button came up outside the window',
      () =>
        window.dispatchEvent(
          Object.assign(new Event('pointermove'), {
            pointerId: 1,
            pointerType: 'mouse',
            buttons: 0,
            clientX: 170,
            clientY: 100,
          }),
        ),
    ],
    ['the playhead moves', () => usePlaybackStore.setState((s) => ({ currentFrame: s.currentFrame + 1 }))],
    ['something else is selected', () => useSelectionStore.setState({ selectedItemIds: ['other'] })],
    ['another view opens', () => useScene3DViewportStore.setState({ viewPreset: 'top' })],
    ['another timeline opens', () => useSessionStore.setState({ activeContextKey: 'other' })],
  ])('gives the edit up when %s', (_, happen) => {
    startGesture(press, orbit())
    pointer('pointermove', 150, 100)
    expect(live()).not.toBeNull()
    happen()
    expect(isGestureRunning()).toBe(false)
    expect(live()).toBeNull()
    pointer('pointerup', 150, 100)
    expect(sent).toEqual([])
  })

  it('keeps a turn of the view while the playhead moves', () => {
    const gesture: Gesture = { move: vi.fn(), finish: vi.fn(), cancel: vi.fn() }
    const giveUp = startGesture(press, gesture)
    usePlaybackStore.setState((s) => ({ currentFrame: s.currentFrame + 1 }))
    expect(isGestureRunning()).toBe(true)
    giveUp()
  })

  it('shows the stored scene again when the drag is back where it began', () => {
    showEdit(steerEdit(EYE, { type: 'frame', itemId: 'card' }), null)
    expect(live()).not.toBeNull()
    showEdit({ commands: [], store: () => {} }, null)
    expect(live()).toBeNull()
    expect(clearPreviewPatch).toHaveBeenCalledTimes(1)
  })

  it('forgets the edit and the views of a project that closes', () => {
    useSessionStore.setState({ sessionOpen: true })
    showEdit(steerEdit(EYE, { type: 'frame', itemId: 'card' }), null)
    useScene3DViewportStore.setState({ orbits: { top: ORBIT }, viewPreset: 'top', viewTool: 'pan' })
    useSessionStore.setState({ sessionOpen: false })
    expect(useScene3DViewportStore.getState()).toMatchObject({
      liveEdit: null, orbits: {}, viewPreset: 'activeCamera', viewTool: null,
    })
  })

  it('tells a click from a drag', () => {
    const finish = vi.fn()
    const gesture: Gesture = { move: vi.fn(), finish, cancel: vi.fn() }
    startGesture(press, gesture)
    pointer('pointermove', 101, 99)
    pointer('pointerup', 101, 99)
    expect(gesture.move).not.toHaveBeenCalled()
    expect(finish).toHaveBeenCalledWith(false)
  })

  it('stores without showing where the host cannot show', () => {
    fakeWindow({})
    startGesture(press, orbit())
    pointer('pointermove', 150, 100)
    expect(live()).toBeNull()
    pointer('pointerup', 150, 100)
    expect(sent).toHaveLength(1)
  })

  it('stores a button at once', () => {
    storeEdit(steerEdit(EYE, { type: 'frame', itemId: 'card' }))
    expect(sent).toHaveLength(1)
    expect(previewCommand).not.toHaveBeenCalled()
  })

  it('makes one step of a run of the wheel', () => {
    vi.useFakeTimers()
    const wheel = createWheelRun(300)
    const dolly = () =>
      editGesture((dx, dy) => steerEdit(EYE, steerMove('dolly', dx, dy, 1, null)), null)
    wheel.turn(30, dolly)
    vi.advanceTimersByTime(200)
    wheel.turn(30, dolly)
    vi.advanceTimersByTime(299)
    expect(sent).toEqual([])
    vi.advanceTimersByTime(1)
    expect(sent).toEqual(steerEdit(EYE, steerMove('dolly', 0, 60, 1, null)).commands)

    wheel.turn(30, dolly)
    expect(wheel.cancel()).toBe(true)
    expect(wheel.cancel()).toBe(false)
    vi.advanceTimersByTime(1000)
    expect(sent).toHaveLength(1)

    wheel.turn(10, dolly)
    wheel.finish()
    expect(sent.at(-1)).toEqual(steerEdit(EYE, steerMove('dolly', 0, 10, 1, null)).commands[0])
  })
})

describe('layout queries', () => {
  it('answers during a drag: one at a time, and then the newest', async () => {
    const run = createLatestRunner()
    const ran: number[] = []
    let answer = () => {}
    const job = (n: number) => () => {
      ran.push(n)
      return new Promise<void>((resolve) => (answer = resolve))
    }
    for (const n of [1, 2, 3]) run(job(n))
    expect(ran).toEqual([1])
    answer()
    await vi.waitFor(() => expect(ran).toEqual([1, 3]))
    answer()
    await Promise.resolve()
    expect(ran).toEqual([1, 3])
  })
})
