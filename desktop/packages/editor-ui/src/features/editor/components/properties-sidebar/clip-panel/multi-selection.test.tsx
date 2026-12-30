import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ShapeItem, SubtitleSegmentItem, TimelineItem } from '@/types/timeline'
import { useGizmoStore } from '@/features/editor/deps/preview'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import {
  installTestSessionBridge,
  makeTimelineTextItem,
  makeTimelineVideoItem,
  setDefaultRootTimelineTracks,
} from '@/features/timeline/test-helpers'
import type { SliderInput } from '../components'
import { getSharedShapeValues } from './shape-section-shared-values'
import { useShapeSectionHandlers } from './use-shape-section-handlers'
import { useTextSectionHandlers } from './use-text-section-handlers'
import { ShapeModifiersSection } from './shape-modifiers-section'
import { SubtitleSection } from './subtitle-section'
import { isAnimatedImageItem } from './gif-section'
import { RotoKeyerSection } from './roto-keyer-section'
import type { NumberSlider } from '../../number-slider'

let white: ComponentProps<typeof NumberSlider> | undefined
vi.mock('../../number-slider', () => ({
  NumberSlider: (props: ComponentProps<typeof NumberSlider>) => {
    if (props.id === 'chroma-clip-white') white = props
    return null
  },
}))

let vertical: ComponentProps<typeof SliderInput> | undefined
vi.mock('../components', async (importOriginal) => ({
  ...await importOriginal<typeof import('../components')>(),
  SliderInput: (props: ComponentProps<typeof SliderInput>) => {
    if (props.min < 0) vertical = props
    return null
  },
}))

const modifiers = vi.fn()
vi.mock('../../shapes', () => ({ ShapeModifierInspector: (props: unknown) => {
  modifiers(props)
  return null
} }))
vi.mock('./item-patch', async (importOriginal) => ({
  ...await importOriginal<typeof import('./item-patch')>(),
  dispatchItemMetadataPatch: vi.fn().mockResolvedValue(null),
}))
import { dispatchItemMetadataPatch } from './item-patch'

const canvas = { width: 640, height: 360, fps: 30 }
const base = { trackId: 'track-1', label: 'Test', durationInFrames: 30, from: 0 }
const preview = vi.fn()
const flush = () => useSessionStore.getState().flush()
const stored = (id: string) => useItemsStore.getState().itemById[id]
async function open(items: TimelineItem[]) {
  useItemsStore.getState().setItems(items)
  useKeyframesStore.getState().setKeyframes([])
  installTestSessionBridge()
  await flush()
}

function inspect<T>(useHandlers: () => T): T {
  let handlers!: T
  function Inspector() {
    handlers = useHandlers()
    return null
  }
  renderToStaticMarkup(<Inspector />)
  return handlers
}

const shapes: ShapeItem[] = ['#ff0000', '#00ff00', undefined].map((strokeColor, i) => ({
  ...base, from: i * 30, id: String(i), type: 'shape', shapeType: 'rectangle',
  fillColor: '#ffffff', strokeColor, strokeWidth: i + 2,
}))

describe('Clip inspector multi-selection', () => {
  const previous = globalThis.window
  beforeEach(() => {
    vertical = undefined
    white = undefined
    vi.clearAllMocks()
    useSessionStore.getState().resetSession()
    setDefaultRootTimelineTracks()
  })
  afterEach(() => {
    globalThis.window = previous
  })

  it.each([true, false])('drops only the clamped keyer preview (live=%s)', (live) => {
    const clip = makeTimelineVideoItem({
      id: 'keyed',
      effects: [{
        id: 'key', enabled: true,
        effect: { type: 'gpu-effect', gpuEffectType: 'gpu-chroma-key', params: { clipBlack: .49, clipWhite: .50 } },
      }],
    })
    const other = makeTimelineVideoItem({ id: 'other' })
    const gizmo = useGizmoStore.getState()
    gizmo.setEffectsPreviewNew({ other: [] })
    try {
      renderToStaticMarkup(<RotoKeyerSection items={[clip, other]} />)
      white!.onChange(80, true)
      expect(useGizmoStore.getState().preview?.keyed?.effects?.[0]?.effect).toMatchObject({ params: { clipWhite: .80 } })
      white!.onChange(40, live)
      expect(useGizmoStore.getState().preview).toEqual({ other: { effects: [] } })
    } finally {
      gizmo.clearPreview()
    }
  })

  it('previews and stores stroke width with a fallback only for shapes missing color', async () => {
    await open(shapes)
    const handlers = inspect(() => useShapeSectionHandlers({
      shapeItems: shapes, itemIds: shapes.map((item) => item.id),
      sharedValues: getSharedShapeValues(shapes), singlePathShape: null, pathTopologyLocked: false,
      selectedVertexIndex: null, setPropertiesPreviewNew: preview, clearPreview: vi.fn(),
    }))
    handlers.handleStrokeWidthLiveChange(7)
    expect(preview).toHaveBeenCalledWith({
      0: { strokeWidth: 7 }, 1: { strokeWidth: 7 }, 2: { strokeWidth: 7, strokeColor: '#3b82f6' },
    })
    handlers.handleStrokeWidthChange(7)
    await flush()
    for (const shape of shapes) {
      expect(stored(shape.id)).toMatchObject({ strokeWidth: 7, strokeColor: shape.strokeColor ?? '#3b82f6' })
    }
    await useSessionStore.getState().undo()
    for (const shape of shapes) expect(stored(shape.id)).toMatchObject({ strokeWidth: shape.strokeWidth })
  })

  it('preserves each title’s shadow offsets, colors and stroke width across independent edits', async () => {
    const titles = ['#112233', '#445566'].map((color, i) => makeTimelineTextItem({
      id: String(i), from: 30 * i, durationInFrames: 30,
      textShadow: { color, offsetX: 2 + i, offsetY: 4 + i, blur: 6 + i },
      stroke: { color, width: 3 + i },
    }))
    await open(titles)
    const handlers = inspect(() => useTextSectionHandlers({
      textItems: titles, itemIds: titles.map((item) => item.id), sharedValues: null,
      supportedFontWeightOptions: [], canvas, setPropertiesPreviewNew: preview, clearPreview: vi.fn(),
    }))
    handlers.handleShadowBlurLiveChange(15)
    handlers.handleStrokeWidthLiveChange(9)
    for (const title of titles) {
      expect(preview.mock.calls[0]![0][title.id].textShadow).toEqual({ ...title.textShadow, blur: 15 })
      expect(preview.mock.calls[1]![0][title.id].stroke).toEqual({ ...title.stroke, width: 9 })
    }
    handlers.handleShadowBlurChange(15)
    await flush()
    handlers.handleStrokeColorChange('#abcdef')
    await flush()
    for (const title of titles) {
      expect(stored(title.id)).toMatchObject({
        textShadow: { ...title.textShadow, blur: 15 }, stroke: { ...title.stroke, color: '#abcdef' },
      })
    }
  })

  it.each(['subtitle', 'transcript'])('moves each %s vertically without replacing other transform fields', async (kind) => {
    const transforms = [0, 1].map((i) => ({
      x: 10 + i, y: 25 + i, rotation: i * 15, opacity: 1 - 0.4 * i, width: 100 + i, height: 50 + i,
    }))
    const items = transforms.map((transform, i) => {
      const common = { ...base, id: String(i), from: i * 30, mediaId: 'media' }
      const cues = [{ id: 'cue', startSeconds: 0, endSeconds: 1, text: 'Test' }]
      if (kind === 'subtitle') return {
        ...common, type: 'subtitle', transform, color: '#ffffff', cues,
        source: { type: 'transcript', mediaId: 'media', clipId: common.id },
      } satisfies SubtitleSegmentItem
      return makeTimelineVideoItem({
        ...common,
        transcriptCaptions: {
          type: 'transcript', enabled: true, mediaId: 'media', cues, updatedAt: 1, style: { transform },
        },
      })
    })
    await open(items)
    renderToStaticMarkup(<SubtitleSection items={items} canvas={canvas} />)
    expect(vertical).toBeDefined()
    vertical!.onLiveChange!(70)
    for (const [i, item] of items.entries()) {
      const shown = useGizmoStore.getState().preview?.[item.id]
      if (kind === 'transcript') {
        expect(shown?.properties?.transcriptCaptions?.style?.transform).toEqual({ ...transforms[i], y: 70 })
        expect(shown?.transform).toBeUndefined()
      } else expect(shown?.transform?.y).toBe(70)
      expect(stored(item.id)?.transform?.y).not.toBe(70)
    }
    vertical!.onChange(70)
    expect(useGizmoStore.getState().preview).toBeNull()
    await flush()
    for (const [i, item] of items.entries()) {
      const clip = stored(item.id)
      const style = clip?.type === 'video' ? clip.transcriptCaptions?.style : clip
      expect(style?.transform).toMatchObject({ ...transforms[i], y: 70 })
    }
  })

  it('sends modifier edits only to the first shape in a mixed selection', () => {
    const video = makeTimelineVideoItem({ id: 'video' })
    renderToStaticMarkup(<ShapeModifiersSection items={[video]} />)
    expect(modifiers).not.toHaveBeenCalled()
    renderToStaticMarkup(<ShapeModifiersSection items={[video, ...shapes]} />)
    modifiers.mock.calls[0]![0].onModifiersChange([])
    expect(vi.mocked(dispatchItemMetadataPatch).mock.calls[0]?.[0]).toBe(shapes[0]!.id)
  })

  it('uses the same playback filter for animated WebP and GIF images', () => {
    const image = { ...base, id: 'image', type: 'image', src: '' } as const
    expect(['a.WeBp', 'b.GIF', 'c.png'].filter((label) => isAnimatedImageItem({ ...image, label })))
      .toEqual(['a.WeBp', 'b.GIF'])
  })
})
