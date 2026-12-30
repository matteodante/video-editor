import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ItemEffect } from '@/types/effects'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { useCompositionNavigationStore, useItemsStore, useSessionStore } from '../../deps/timeline-store'
import { useGizmoStore } from '../../stores/gizmo-store'
import { usePuppetWarpStore } from './puppet-store'
import { createDefaultPuppetPin, createIdentityBezierWarp, createIdentityMeshWarpGrid } from './puppet-types'

const warp = usePuppetWarpStore.getState
const live = { live: true }
const preview = () => useGizmoStore.getState().preview?.clip?.effects

function effect(kind: string, params: ItemEffect['effect']['params']): ItemEffect {
  return { id: kind, enabled: true, effect: { type: 'gpu-effect', gpuEffectType: kind, params } }
}

function start(...effects: ItemEffect[]) {
  useItemsStore.getState().setItems([makeTimelineVideoItem({ id: 'clip', effects })])
  warp().startSession('clip')
  return vi.spyOn(useSessionStore.getState(), 'dispatchCommand').mockResolvedValue(null)
}

describe('Warp drafts and history', () => {
  beforeEach(() => {
    usePuppetWarpStore.setState(usePuppetWarpStore.getInitialState(), true)
  })
  afterEach(() => {
    warp().stopSession()
    useGizmoStore.getState().clearPreview()
    useItemsStore.getState().setItems([])
    useCompositionNavigationStore.setState({ activeCompositionId: null })
    vi.restoreAllMocks()
  })

  it('creates and moves a pin as a single edit, including the final release point', async () => {
    const dispatch = start()
    const pin = warp().addPin([30, 45], 'position', live)
    warp().movePin(pin.id, [50, 60], live)
    warp().movePin(pin.id, [60, 70], live)
    expect(dispatch).not.toHaveBeenCalled()
    expect(warp().effectIdsByMode).toEqual({})
    expect(JSON.parse(String(preview()?.[0]?.effect.params.pins))).toEqual([{ ...pin, targetPos: [60, 70] }])
    warp().movePin(pin.id, [65, 75])
    expect(dispatch).toHaveBeenCalledTimes(1)
    expect(dispatch.mock.calls[0]?.[0]).toMatchObject({
      op: 'addEffect', kind: 'gpu-puppet', params: { pins: JSON.stringify([{ ...pin, targetPos: [65, 75] }]) },
    })
    await Promise.resolve()
    expect(preview()).toBeUndefined()
  })

  it('keeps surviving pin identities independent after deletion and reopening', () => {
    const survivor = createDefaultPuppetPin('position', [30, 45], 2)
    start(effect('gpu-puppet', { pins: JSON.stringify([survivor]) }))
    const added = warp().addPin([60, 75], 'position', live)
    expect(added.id).toBe('pin-position-3')
    warp().movePin(added.id, [80, 95], live)
    expect(warp().pins).toEqual([survivor, { ...added, targetPos: [80, 95] }])
    warp().cancelDraft()
    expect(warp().pins).toEqual([survivor])
  })

  it('cancels new and existing pins without losing the selection, sequence or other previews', () => {
    const pin = createDefaultPuppetPin('bend', [20, 25], 1)
    const dispatch = start(effect('gpu-puppet', { pins: JSON.stringify([pin]) }))
    useGizmoStore.getState().setTransformPreview({ clip: { x: 7 } })
    warp().selectPin(pin.id)
    warp().addPin([0, 0], 'position', live)
    warp().cancelDraft()
    expect(warp()).toMatchObject({ pins: [pin], nextPinSeq: 2, selectedPinId: pin.id })
    warp().movePin(pin.id, [90, 85], live)
    expect(warp().pins[0]).toMatchObject({ restPos: [90, 85], targetPos: [90, 85] })
    warp().setToolMode('bezier-warp')
    expect(warp().pins).toEqual([pin])
    expect(useGizmoStore.getState().preview?.clip).toEqual({ transform: { x: 7 } })
    expect(dispatch).not.toHaveBeenCalled()
  })

  it('edits only the Bézier spec and keeps the next gesture visible when a release settles', async () => {
    const bezier = createIdentityBezierWarp()
    const original = effect('gpu-bezier-warp', { spec: JSON.stringify(bezier), opacity: 0.4 })
    const other = effect('gpu-twirl', { amount: 2 })
    const dispatch = start(other, original)
    warp().setBezierHandle('topLeft', [0.2, 0.3], live)
    warp().setBezierHandle('topLeft', [0.3, 0.4], live)
    expect(dispatch).not.toHaveBeenCalled()
    const value = JSON.stringify({ ...bezier, topLeft: [0.3, 0.4] })
    expect(preview()).toEqual([other, effect('gpu-bezier-warp', { spec: value, opacity: 0.4 })])
    expect(original.effect.params.spec).toBe(JSON.stringify(bezier))
    warp().setBezierHandle('topLeft', [0.3, 0.4])
    expect(dispatch).toHaveBeenCalledTimes(1)
    expect(dispatch.mock.calls[0]?.[0]).toMatchObject({ op: 'updateEffectParam', param: 'spec', value })
    warp().setBezierHandle('bottomRight', [0.9, 0.8], live)
    await Promise.resolve()
    expect(preview()).toBeDefined()
    warp().cancelDraft()
    expect(warp().bezierWarp).toEqual({ ...bezier, topLeft: [0.3, 0.4] })
    expect(preview()).toBeUndefined()
  })

  it('stores only density and resets it when undo removes the first puppet effect', () => {
    const dispatch = start(effect('gpu-puppet', { density: 14, pins: '[]' }))
    warp().setMeshSettings({ density: 20 }, live)
    expect(dispatch).not.toHaveBeenCalled()
    warp().setMeshSettings({ density: 21 })
    expect(dispatch).toHaveBeenCalledTimes(1)
    expect(dispatch.mock.calls[0]?.[0]).toMatchObject({ op: 'updateEffectParam', param: 'density', value: 21 })
    warp().hydrateFromItem('clip', [])
    expect(warp().meshSettings.density).toBe(12)
  })

  it('restores a deformed grid on cancel and batches dimensions with the serialized grid', () => {
    const grid = createIdentityMeshWarpGrid(3, 4)
    grid.points[0]!.position = [0.1, 0.2]
    const dispatch = start(effect('gpu-mesh-warp', { grid: JSON.stringify(grid), rows: 3, cols: 4 }))
    useCompositionNavigationStore.setState({ activeCompositionId: 'nested' })
    warp().setMeshWarpSize(5, 4, live)
    warp().cancelDraft()
    expect(warp().meshWarpGrid).toEqual(grid)
    expect(preview()).toBeUndefined()
    warp().setMeshWarpSize(6, 4, live)
    expect(dispatch).not.toHaveBeenCalled()
    warp().setMeshWarpSize(6, 4)
    expect(dispatch).toHaveBeenCalledTimes(1)
    expect(dispatch.mock.calls[0]?.[0]).toMatchObject({
      op: 'batch', composition_id: 'nested',
      commands: [
        { op: 'updateEffectParam', composition_id: 'nested', param: 'grid', value: JSON.stringify(createIdentityMeshWarpGrid(6, 4)) },
        { op: 'updateEffectParam', composition_id: 'nested', param: 'rows', value: 6 },
      ],
    })
  })

  it('keeps liquify distortion and its spec in one undo step', () => {
    const dispatch = start(effect('gpu-liquify', { distortionPct: 100, spec: '{"strokes":[]}' }))
    warp().setLiquifySettings({ distortionPct: 130 }, live)
    expect(dispatch).not.toHaveBeenCalled()
    warp().setLiquifySettings({ distortionPct: 130 })
    expect(dispatch).toHaveBeenCalledTimes(1)
    expect(dispatch.mock.calls[0]?.[0]).toMatchObject({
      op: 'batch', commands: [{ param: 'spec', value: expect.stringContaining('"distortionScale":1.3') }, { param: 'distortionPct', value: 130 }],
    })
  })
})
