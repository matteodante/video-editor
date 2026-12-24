import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { installTestSessionBridge, makeTimelineVideoItem, setDefaultRootTimelineTracks } from '@/features/timeline/test-helpers'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import type { ItemKeyframes } from '@/types/keyframe'
import { copyGradeFromItem, pasteGradeToItems } from '@/features/timeline/utils/grade-clipboard-ops'
import type { ItemEffect } from '@/types/effects'
import type { ComponentProps } from 'react'
import type { GpuWheelsPanel } from './panels'
import { ColorGradeSection } from './color-grade-section'

let panel: ComponentProps<typeof GpuWheelsPanel>
vi.mock('./panels', () => ({
  GpuWheelsPanel: (props: typeof panel) => { panel = props; return null },
  GpuCurvesPanel: () => null,
}))

function wheels(id: string, exposure: number, enabled = true): ItemEffect {
  return {
    id, enabled,
    effect: { type: 'gpu-effect', gpuEffectType: 'gpu-color-wheels', params: { exposure } },
  }
}

async function openPanel(first: ItemEffect[], second: ItemEffect[], animation: ItemKeyframes[] = []) {
  const items = [
    makeTimelineVideoItem({ id: 'a', effects: first }),
    makeTimelineVideoItem({ id: 'b', from: 60, effects: second }),
  ]
  useItemsStore.getState().setItems(items)
  useKeyframesStore.getState().setKeyframes(animation)
  installTestSessionBridge()
  await useSessionStore.getState().flush()
  renderToStaticMarkup(<ColorGradeSection layout="dock" items={items} />)
}

function effects(id: string) {
  return useItemsStore.getState().itemById[id]?.effects ?? []
}

describe('grading a selection', () => {
  const previous = globalThis.window
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    setDefaultRootTimelineTracks()
  })
  afterEach(() => {
    globalThis.window = previous
  })

  it('updates existing wheels and creates missing wheels in a single undo step', async () => {
    await openPanel([wheels('left', 1)], [])
    panel.onParamChange(panel.effect.id, 'exposure', 2)
    await useSessionStore.getState().flush()
    expect(effects('a')[0]?.effect.params.exposure).toBe(2)
    expect(effects('b')[0]?.effect.params.exposure).toBe(2)
    expect(useSessionStore.getState().undoDepth).toBe(1)
    await useSessionStore.getState().undo()
    expect(effects('a')[0]?.effect.params.exposure).toBe(1)
    expect(effects('b')).toEqual([])
    await useSessionStore.getState().redo()
    expect(effects('a')[0]?.effect.params.exposure).toBe(2)
    expect(effects('b')[0]?.effect.params.exposure).toBe(2)
  })

  it('takes the keys from the first clip that has wheels, not from the one on show', async () => {
    await openPanel([], [wheels('right', 2)])
    expect(panel.effect.id).toContain('__grade:')
    expect(panel.keyedOn).toMatchObject({ itemIds: ['b'], effect: { id: 'right' } })
    await openPanel([], [])
    expect(panel.keyedOn).toBeUndefined()
  })

  it('disables the whole selection without enabling an already disabled grade', async () => {
    await openPanel([wheels('left', 1)], [wheels('right', 2, false)])
    panel.onToggle(panel.effect.id)
    await useSessionStore.getState().flush()
    expect(effects('a')[0]?.enabled).toBe(false)
    expect(effects('b')[0]?.enabled).toBe(false)
    await useSessionStore.getState().undo()
    expect(effects('a')[0]?.enabled).toBe(true)
    expect(effects('b')[0]?.enabled).toBe(false)
  })

  it('pastes independent grade instances and restores the target stack on undo', async () => {
    const blur: ItemEffect = {
      id: 'blur', enabled: true,
      effect: { type: 'gpu-effect', gpuEffectType: 'gpu-gaussian-blur', params: {} },
    }
    const target = [wheels('old1', 1), blur, wheels('old2', 2)]
    await openPanel([wheels('x', 3), wheels('y', 4, false)], target)
    expect(copyGradeFromItem('a')).toBe(true)
    expect(pasteGradeToItems(['b'])).toBe(true)
    await useSessionStore.getState().flush()
    expect(effects('b').map(({ enabled }) => enabled)).toEqual([true, true, false])
    expect(effects('b')[1]).toEqual(blur)
    expect(effects('b')[0]?.id).not.toBe('x')
    expect(effects('b')[2]?.effect.params.exposure).toBe(4)
    await useSessionStore.getState().undo()
    expect(effects('b')).toEqual(target)
  })

  it('remaps each grade lane, preserving local timing, easing and unrelated destination animation', async () => {
    const source: ItemKeyframes = {
      itemId: 'a',
      properties: [
        { property: 'effect:gpu-color-wheels:left:exposure', keyframes: [
          { id: 'key-1', frame: 3, value: 0.5, easing: 'hold' },
          { id: 'key-2', frame: 25, value: 1.5, easing: 'linear' },
        ] },
        { property: 'effect:gpu-color-wheels:left2:exposure', keyframes: [
          { id: 'key-3', frame: 9, value: 2, easing: 'ease-in' },
        ] },
        { property: 'x', keyframes: [{ id: 'move', frame: 4, value: 99, easing: 'linear' }] },
      ],
    }
    const target: ItemKeyframes = {
      itemId: 'b',
      properties: [
        { property: 'effect:gpu-color-wheels:right:exposure', keyframes: [
          { id: 'old', frame: 7, value: 2.5, easing: 'linear' },
        ] },
        { property: 'effect:gpu-color-wheels:right:tint', keyframes: [
          { id: 'keep', frame: 5, value: 35, easing: 'linear' },
        ] },
        { property: 'x', keyframes: [{ id: 'stay', frame: 8, value: 70, easing: 'linear' }] },
      ],
    }
    await openPanel([wheels('left', 1), wheels('left2', 0, false)], [wheels('right', 2)], [source, target])
    expect(copyGradeFromItem('a')).toBe(true)
    expect(pasteGradeToItems(['b'])).toBe(true)
    await useSessionStore.getState().flush()
    const lanes = () => useKeyframesStore.getState().keyframesByItemId.b!.properties
    const getKeys = (property: string) => lanes().find((lane) => lane.property === property)?.keyframes
    const first = getKeys('effect:gpu-color-wheels:right:exposure')
    expect(first).toMatchObject([
      { frame: 3, value: 0.5, easing: 'hold' },
      { frame: 25, value: 1.5, easing: 'linear' },
    ])
    expect(first![0]!.id).not.toBe('key-1')
    expect(getKeys(`effect:gpu-color-wheels:${effects('b')[1]!.id}:exposure`))
      .toMatchObject([{ frame: 9, value: 2, easing: 'ease-in' }])
    expect(getKeys('effect:gpu-color-wheels:right:tint')).toMatchObject([{ frame: 5, value: 35 }])
    expect(getKeys('x')).toMatchObject([{ frame: 8, value: 70 }])
    expect(useSessionStore.getState().undoDepth).toBe(1)
    await useSessionStore.getState().undo()
    expect(effects('b')).toEqual([wheels('right', 2)])
    expect(getKeys('effect:gpu-color-wheels:right:exposure')).toMatchObject([{ frame: 7, value: 2.5 }])
    await useSessionStore.getState().redo()
    expect(getKeys('effect:gpu-color-wheels:right:exposure')).toEqual(first)
  })

  it('creates independent keys for two new targets and restores both in one undo', async () => {
    const items = ['a', 'b', 'c'].map((id, index) => makeTimelineVideoItem({
      id, from: index * 60, effects: index ? [] : [wheels('source', 1)],
    }))
    useItemsStore.getState().setItems(items)
    useKeyframesStore.getState().setKeyframes([{
      itemId: 'a', properties: [{
        property: 'effect:gpu-color-wheels:source:exposure',
        keyframes: [{ id: 'key', frame: 15, value: 2, easing: 'linear' }],
      }],
    }])
    installTestSessionBridge()
    await useSessionStore.getState().flush()
    expect(copyGradeFromItem('a')).toBe(true)
    expect(pasteGradeToItems(['b', 'c'])).toBe(true)
    await useSessionStore.getState().flush()
    const { keyframesByItemId } = useKeyframesStore.getState()
    const ids = items.map(({ id }) => {
      const lane = keyframesByItemId[id]!.properties[0]!
      expect(lane.property).toBe(`effect:gpu-color-wheels:${effects(id)[0]!.id}:exposure`)
      expect(lane.keyframes[0]).toMatchObject({ frame: 15, value: 2 })
      return lane.keyframes[0]!.id
    })
    expect(new Set(ids).size).toBe(3)
    expect(effects('b')[0]!.id).not.toBe(effects('c')[0]!.id)
    await useSessionStore.getState().undo()
    expect(effects('b')).toEqual([])
    expect(effects('c')).toEqual([])
    expect(Object.keys(useKeyframesStore.getState().keyframesByItemId)).toEqual(['a'])
  })
})
