import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { TFunction } from 'i18next'
import { toast } from 'sonner'
import { getSourceDimensions, resolveTransform } from '@/features/timeline/deps/composition-runtime'
import type { ItemKeyframes } from '@/types/keyframe'
import { easeKeyframes, removeKeyframes } from '../stores/actions/keyframe-actions'
import { useItemsStore } from '../stores/items-store'
import { useKeyframeSelectionStore } from '../stores/keyframe-selection-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useSessionStore } from '../stores/session-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
  setTimelineState,
} from '../test-helpers'
import { buildEditorKeyframesByProperty, buildVectorControlRows } from './keyframe-graph-panel-model'
import {
  clipOf,
  createCameraOwner,
  createLightOwner,
  getOwnerBaseValue,
  getOwnerProperties,
  type KeyframeOwner,
} from './keyframe-owner'
import { pasteKeyframes, type KeyframePasteAnchor } from './paste-keyframes'

vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn(), warning: vi.fn() } }))

const canvas = { width: 1920, height: 1080, fps: 30 }
const eye = {
  id: 'eye',
  name: 'Eye',
  from: 100,
  durationInFrames: 60,
  mode: 'oneNode',
  position: [1, 2, 3],
  rotation: [0, 0, 7],
  focalLengthMm: 36,
  filmSizeMm: 36,
  dof: { focusDistance: 900, aperture: 20, blurLevel: 1 },
}

function lane(property: string, ...keys: Array<[frame: number, value: number]>) {
  return {
    property: property as never,
    keyframes: keys.map(([frame, value]) => ({
      id: `${property}-${frame}`,
      frame,
      value,
      easing: 'linear' as const,
    })),
  }
}

const keysOf = (itemId: string) =>
  Object.fromEntries(
    (useKeyframesStore.getState().keyframesByItemId[itemId]?.properties ?? []).map((entry) => [
      entry.property,
      entry.keyframes.map((key) => [key.frame, key.value]),
    ]),
  )

const flush = () => useSessionStore.getState().flush()

function load(keyframes: ItemKeyframes[]) {
  setTimelineState({
    tracks: [
      makeTimelineTrack({ id: 'track-v1', name: 'V1', order: 0, kind: 'video' }),
      makeTimelineTrack({ id: 'track-a1', name: 'A1', order: 1, kind: 'audio' }),
    ],
    items: [
      makeTimelineVideoItem({ id: 'source' }),
      makeTimelineVideoItem({ id: 'near', from: 60 }),
      makeTimelineVideoItem({ id: 'far', from: 120 }),
      makeTimelineAudioItem({ id: 'sound', from: 60 }),
    ],
    keyframes,
  })
  useTimelineSettingsStore.setState({ rootCameras: [eye] as never })
  installTestSessionBridge()
  return vi.spyOn(window.editorHost!.session!, 'applyCommand')
}

beforeEach(() => {
  useSessionStore.getState().resetSession()
  resetTimelineCompositionTestState()
  useKeyframeSelectionStore.getState().clearSelection()
  useKeyframeSelectionStore.getState().clearClipboard()
  vi.clearAllMocks()
})

describe('a camera in the keyframe panel', () => {
  it('has its own span, lanes and stored values', () => {
    const owner = createCameraOwner(eye, undefined, 1920)
    expect(owner).toMatchObject({ type: 'camera', label: 'Eye', from: 100, durationInFrames: 60 })
    expect(clipOf(owner)).toBeNull()
    expect(getOwnerProperties(owner, undefined)).toEqual([
      'x', 'y', 'z', 'rotationX', 'rotationY', 'rotationZ',
      'cameraZoom', 'cameraFocusDistance', 'cameraAperture', 'cameraBlurLevel',
    ])
    expect(getOwnerBaseValue(owner, 'rotationZ', canvas)).toBe(7)
    expect(getOwnerBaseValue(owner, 'cameraZoom', canvas)).toBe(1920)
  })

  it('shows the point of interest where the camera looks at one, or still has keys for it', () => {
    const lanes = (mode: string, keyframes?: ItemKeyframes) =>
      createCameraOwner({ ...eye, mode }, keyframes, 1920).properties
    expect(lanes('twoNode')).toContain('pointOfInterestX')
    const left = lanes('oneNode', { itemId: 'eye', properties: [lane('pointOfInterestY', [0, 5])] })
    expect(left).toContain('pointOfInterestY')
    expect(left).not.toContain('pointOfInterestX')
  })

  it('shows x and y as the plain lanes they are', () => {
    const itemKeyframes = { itemId: 'eye', properties: [lane('x', [0, -523], [50, 5457])] }
    const rows = buildEditorKeyframesByProperty({
      properties: ['x', 'y'],
      owner: createCameraOwner(eye, itemKeyframes, 1920),
      itemKeyframes,
      canvas,
      trimToItemBounds: true,
    })
    expect(rows.x?.map((key) => [key.id, key.value])).toEqual([['x-0', -523], ['x-50', 5457]])
    expect(rows.y ?? []).toHaveLength(0)
  })

  it('eases, copies, pastes and deletes keys as one command each', async () => {
    const applyCommand = load([{ itemId: 'eye', properties: [lane('z', [0, 10], [20, 40])] }])
    const selection = useKeyframeSelectionStore.getState()
    selection.selectAllForProperty('eye', 'z')
    easeKeyframes(useKeyframeSelectionStore.getState().selectedKeyframes, 'ease-out')
    await flush()
    expect(applyCommand).toHaveBeenCalledTimes(1)
    const z = () => useKeyframesStore.getState().keyframesByItemId.eye?.properties[0]?.keyframes
    expect(z()?.map((key) => key.easing)).toEqual(['ease-out', 'ease-out'])

    selection.copySelectedKeyframes('eye')
    await pasteKeyframes({
      owners: [createCameraOwner(eye, undefined, 1920)],
      anchor: 'playhead',
      currentFrame: 130,
      canvas,
      t: ((key: string) => key) as TFunction,
    })
    await flush()
    expect(keysOf('eye')).toEqual({ z: [[0, 10], [20, 40], [30, 10], [50, 40]] })

    removeKeyframes([{ itemId: 'eye', property: 'z', keyframeId: 'z-0' }])
    await flush()
    expect(keysOf('eye').z).toHaveLength(3)
    expect(applyCommand).toHaveBeenCalledTimes(3)
  })
})

describe('a light in the keyframe panel', () => {
  it('exposes kind-appropriate lanes and base values', () => {
    const spot = createLightOwner(
      {
        id: 'key-light',
        name: 'Key Spot',
        from: 10,
        durationInFrames: 80,
        kind: 'spot',
        intensity: 2.5,
        coneAngleDeg: 45,
        coneFeather: 0.4,
        position: [10, -200, -300],
        target: [0, 50, 0],
      },
      undefined,
    )
    expect(spot).toMatchObject({ type: 'light', label: 'Key Spot', from: 10, durationInFrames: 80 })
    expect(clipOf(spot)).toBeNull()
    expect(getOwnerProperties(spot, undefined)).toEqual([
      'lightIntensity',
      'x',
      'y',
      'z',
      'lightTargetX',
      'lightTargetY',
      'lightTargetZ',
      'lightConeAngle',
      'lightConeFeather',
    ])
    expect(getOwnerBaseValue(spot, 'lightIntensity', canvas)).toBe(2.5)
    expect(getOwnerBaseValue(spot, 'lightConeFeather', canvas)).toBe(0.4)
    expect(getOwnerBaseValue(spot, 'lightTargetY', canvas)).toBe(50)

    const ambient = createLightOwner({ id: 'amb', kind: 'ambient', intensity: 0.3 }, undefined)
    expect(getOwnerProperties(ambient, undefined)).toEqual(['lightIntensity'])
  })
})

describe('keyframes of several clips', () => {
  const copied = {
    itemId: 'source',
    properties: [lane('opacity', [10, 0], [20, 1])],
  }

  async function paste(anchor: KeyframePasteAnchor, currentFrame: number, ids: string[]) {
    const { itemById } = useItemsStore.getState()
    await pasteKeyframes({
      owners: ids.map((id): KeyframeOwner => itemById[id]!),
      anchor,
      currentFrame,
      canvas,
      t: ((key: string) => key) as TFunction,
    })
    await flush()
  }

  it('pastes on all of them in one command and one undo, as far from their start as copied', async () => {
    const applyCommand = load([copied])
    useKeyframeSelectionStore.getState().selectAllForItem('source')
    useKeyframeSelectionStore.getState().copySelectedKeyframes()
    // The sound of a clip has no opacity: it is left out, and that is no warning.
    await paste('offset', 0, ['near', 'far', 'sound'])

    const expected = { opacity: [[10, 0], [20, 1]] }
    expect([keysOf('near'), keysOf('far'), keysOf('sound')]).toEqual([expected, expected, {}])
    expect(applyCommand).toHaveBeenCalledTimes(1)
    expect(toast.warning).not.toHaveBeenCalled()
    const selected = useKeyframeSelectionStore.getState().selectedKeyframes
    expect(new Set(selected.map((ref) => ref.itemId))).toEqual(new Set(['near', 'far']))

    await useSessionStore.getState().undo()
    expect([keysOf('near'), keysOf('far')]).toEqual([{}, {}])
  })

  it('pastes under the playhead on the clips that are there', async () => {
    load([copied])
    useKeyframeSelectionStore.getState().selectAllForItem('source')
    useKeyframeSelectionStore.getState().copySelectedKeyframes()
    await paste('playhead', 65, ['near', 'far'])
    expect([keysOf('near'), keysOf('far')]).toEqual([{ opacity: [[5, 0], [15, 1]] }, {}])
    expect(toast.warning).toHaveBeenCalledTimes(1)
  })

  it('eases and deletes the plain x and y lanes an agent wrote, on two clips at once', async () => {
    const plain = (itemId: string): ItemKeyframes => ({
      itemId,
      properties: [lane('x', [0, 5], [30, 50]), lane('y', [30, 80])],
    })
    const applyCommand = load([plain('near'), plain('far')])
    const { itemById } = useItemsStore.getState()
    const refs = ['near', 'far'].map((itemId) => {
      const item = itemById[itemId]!
      const base = resolveTransform(item, canvas, getSourceDimensions(item))
      const [position] = buildVectorControlRows({
        itemKeyframes: useKeyframesStore.getState().keyframesByItemId[itemId],
        base,
        resolved: base,
        preExpression: base,
        relativeFrame: 0,
        t: ((key: string) => key) as TFunction,
      })
      const keyframeId = position!.keyframes.find((key) => key.frame === 30)!.id
      return { itemId, property: position!.proxyProperty, keyframeId }
    })
    const curve = { type: 'cubic-bezier' as const, bezier: { x1: 0.2, y1: 0, x2: 0, y2: 1 } }
    easeKeyframes(refs, 'cubic-bezier', curve)
    await flush()
    expect(applyCommand).toHaveBeenCalledTimes(1)
    for (const itemId of ['near', 'far']) {
      const { properties } = useKeyframesStore.getState().keyframesByItemId[itemId]!
      const eased = properties.flatMap((entry) =>
        entry.keyframes.filter((key) => key.easing === 'cubic-bezier').map((key) => key.id),
      )
      expect(eased).toEqual(['x-30', 'y-30'])
      expect(properties[1]!.keyframes[0]!.easingConfig).toEqual(curve)
    }

    removeKeyframes(refs)
    await flush()
    expect(applyCommand).toHaveBeenCalledTimes(2)
    expect(keysOf('near').x).toEqual([[0, 5]])
    expect(keysOf('far').x).toEqual([[0, 5]])
    expect(keysOf('far').y ?? []).toEqual([])
  })
})
