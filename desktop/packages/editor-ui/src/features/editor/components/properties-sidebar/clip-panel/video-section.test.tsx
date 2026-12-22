import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import { useGizmoStore } from '@/features/preview/stores/gizmo-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import {
  installTestSessionBridge,
  makeTimelineVideoItem,
  setDefaultRootTimelineTracks,
} from '@/features/timeline/test-helpers'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TextItem, TimelineItem, VideoItem } from '@/types/timeline'
import type { SliderInput } from '../components'
import { VideoSection } from './video-section'

const controls: ComponentProps<typeof SliderInput>[] = []
vi.mock('../components', () => ({
  PropertySection: ({ children }: React.PropsWithChildren) => children,
  PropertyRow: ({ children }: React.PropsWithChildren) => children,
  SliderInput: (props: ComponentProps<typeof SliderInput>) => {
    if (props.unit === 'px') controls.push(props)
    return null
  },
}))
vi.mock('@/studio/motion-blur/ui/MotionBlurRows', () => ({ MotionBlurRows: () => null }))
vi.mock('@/features/editor/deps/timeline-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/timeline-store')>()
  // Server-rendered Zustand hooks normally read the initial empty store.
  return {
    ...actual,
    useKeyframesStore: (select: (s: ReturnType<typeof actual.useKeyframesStore.getState>) => unknown) =>
      select(actual.useKeyframesStore.getState()),
  }
})

const clip = (id: string, from = 0, crop?: VideoItem['crop']) =>
  makeTimelineVideoItem({ id, from, sourceWidth: 320, sourceHeight: 180, crop })

async function open(items: TimelineItem[], keyframes: ItemKeyframes[] = []) {
  useItemsStore.getState().setItems(items)
  useKeyframesStore.getState().setKeyframes(keyframes)
  installTestSessionBridge()
  await useSessionStore.getState().flush()
  renderToStaticMarkup(<TooltipProvider><VideoSection items={items} /></TooltipProvider>)
  expect(controls).toHaveLength(5)
}

const storedCrop = (id: string) => useItemsStore.getState().itemById[id]?.crop
const preview = () => useGizmoStore.getState().preview?.a?.properties

describe('crop inspector', () => {
  const previous = globalThis.window
  beforeEach(() => {
    controls.length = 0
    useSessionStore.getState().resetSession()
    setDefaultRootTimelineTracks()
  })
  afterEach(() => {
    globalThis.window = previous
    useGizmoStore.getState().clearPreview()
  })

  it('previews and persists feathering when all edges come from animation', async () => {
    await open([clip('a')], [{
      itemId: 'a',
      properties: [
        { property: 'cropLeft', keyframes: [{ id: 'key', frame: 0, value: 64, easing: 'linear' }] },
      ],
    }])
    const softness = controls[4]!
    softness.onLiveChange!(-18)
    expect(preview()?.crop).toMatchObject({ left: 0.2, softness: -0.1 })
    softness.onChange(-18)
    await useSessionStore.getState().flush()
    expect(storedCrop('a')).toMatchObject({ left: 0, softness: -0.1 })
    await useSessionStore.getState().undo()
    expect(storedCrop('a')).toBeUndefined()
    await useSessionStore.getState().redo()
    expect(storedCrop('a')?.softness).toBe(-0.1)
  })

  it('previews a complete reset and keeps a subsequent independent preview', async () => {
    await open([clip('a', 0, { left: 0.2 })])
    controls[0]!.onLiveChange!(0)
    expect(preview()?.crop?.left ?? 0).toBe(0)
    expect(preview()?.crop).toBeDefined()
    controls[0]!.onChange(0)
    useGizmoStore.getState().setPropertiesPreviewNew({ a: { fadeIn: 2 } })
    await useSessionStore.getState().flush()
    expect(storedCrop('a')).toBeUndefined()
    expect(preview()).toEqual({ fadeIn: 2 })
  })

  it('undoes a crop of the selected clips as one operation', async () => {
    await open([clip('a'), clip('b', 60)])
    controls[0]!.onChange(32)
    await useSessionStore.getState().flush()
    expect(storedCrop('a')?.left).toBe(0.1)
    expect(storedCrop('b')?.left).toBe(0.1)
    await useSessionStore.getState().undo()
    expect(storedCrop('a')).toBeUndefined()
    expect(storedCrop('b')).toBeUndefined()
  })

  it('leaves the opposite edge fixed even when dragging past it', async () => {
    await open([clip('a', 0, { right: 0.25 })])
    controls[0]!.onLiveChange!(320)
    expect(preview()?.crop).toMatchObject({ left: 239 / 320, right: 0.25 })
    controls[0]!.onChange(320)
    await useSessionStore.getState().flush()
    expect(storedCrop('a')).toMatchObject({ left: 239 / 320, right: 0.25 })
  })

  it('does not clamp a static inset against an overridden opposite base value', async () => {
    await open([clip('a', 0, { right: 0.5 })], [{
      itemId: 'a',
      properties: [
        { property: 'cropRight', keyframes: [{ id: 'key', frame: 0, value: 16, easing: 'linear' }] },
      ],
    }])
    controls[0]!.onLiveChange!(240)
    expect(preview()?.crop).toMatchObject({ left: 0.75, right: 0.05 })
    controls[0]!.onChange(240)
    await useSessionStore.getState().flush()
    expect(storedCrop('a')).toMatchObject({ left: 0.75, right: 0.5 })
  })

  it('exposes crop controls for text layers using transform dimensions', async () => {
    const textItem: TextItem = {
      id: 't1',
      type: 'text',
      trackId: 'track-1',
      from: 0,
      durationInFrames: 60,
      label: 'Title',
      text: 'Hello',
      color: '#ffffff',
      transform: { x: 0, y: 0, width: 200, height: 100, rotation: 0, opacity: 1 },
    }
    await open([textItem])
    controls[1]!.onChange(100)
    await useSessionStore.getState().flush()
    expect(storedCrop('t1')).toMatchObject({ right: 0.5 })
  })
})
