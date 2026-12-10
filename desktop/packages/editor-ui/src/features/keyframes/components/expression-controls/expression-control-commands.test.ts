import { describe, expect, it } from 'vitest'
import type { ExpressionControl } from '@/types/keyframe'
import {
  buildRemoveExpressionControlCommand,
  buildSetExpressionControlCommand,
  controlColorToHex,
  createExpressionControl,
  hexToControlColor,
} from './expression-control-commands'

const CONTROLS: ExpressionControl[] = [
  { id: 'slider-1', name: 'Slider Control', kind: 'slider', value: 4 },
  { id: 'accent', name: 'Accent', kind: 'color', value: [1, 0.5, 0, 1] },
]

describe('Expression Control commands', () => {
  it('adds a control with a fresh id, a unique name and the kind default', () => {
    expect(createExpressionControl(CONTROLS, 'slider', 'Slider Control')).toEqual({
      id: 'slider-2',
      name: 'Slider Control 2',
      kind: 'slider',
      value: 0,
    })
    expect(createExpressionControl(CONTROLS, 'point3d', '3D Point Control')).toEqual({
      id: 'point3d-1',
      name: '3D Point Control',
      kind: 'point3d',
      value: [0, 0, 0],
    })
    expect(createExpressionControl([], 'layer', 'Layer Control').value).toBe('')
    expect(createExpressionControl([], 'color', 'Color Control').value).toEqual([1, 0, 0, 1])
  })

  it('never shares the default value array between controls', () => {
    const a = createExpressionControl([], 'point', 'Point Control')
    const b = createExpressionControl([a], 'point', 'Point Control')
    expect(a.value).not.toBe(b.value)
  })

  it('sets a control in the active composition with its name, kind and value', () => {
    expect(
      buildSetExpressionControlCommand({ compositionId: 'comp-1', itemId: 'title' }, CONTROLS[1]!),
    ).toEqual({
      op: 'setExpressionControl',
      composition_id: 'comp-1',
      item_id: 'title',
      control_id: 'accent',
      name: 'Accent',
      kind: 'color',
      value: [1, 0.5, 0, 1],
    })
  })

  it('leaves composition_id out on the root timeline', () => {
    const command = buildSetExpressionControlCommand({ compositionId: null, itemId: 'title' }, {
      id: 'on',
      name: 'On',
      kind: 'checkbox',
      value: true,
    })
    expect(command).not.toHaveProperty('composition_id')
    expect(command).toMatchObject({ op: 'setExpressionControl', kind: 'checkbox', value: true, name: 'On' })
  })

  it('removes a control by id', () => {
    expect(buildRemoveExpressionControlCommand({ compositionId: 'comp-1', itemId: 'title' }, 'accent')).toEqual({
      op: 'removeExpressionControl',
      composition_id: 'comp-1',
      item_id: 'title',
      control_id: 'accent',
    })
  })

  it('converts Color Control values to and from the picker hex', () => {
    expect(controlColorToHex([1, 0.5, 0, 1])).toBe('#ff8000ff')
    expect(controlColorToHex([2, -1, 0, 0])).toBe('#ff000000')
    expect(hexToControlColor('#ff8000')).toEqual([1, 128 / 255, 0, 1])
    expect(hexToControlColor('#f008')).toEqual([1, 0, 0, 136 / 255])
    expect(hexToControlColor('red')).toBeNull()
    expect(hexToControlColor('#12345')).toBeNull()
  })
})
