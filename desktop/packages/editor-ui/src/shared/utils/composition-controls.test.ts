import { describe, expect, it } from 'vitest'
import { validateProject } from '@/features/project-bundle/schemas/project-schema'
import { normalizeSubComposition } from '@/features/timeline/utils/sub-composition-normalizer'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import {
  buildCompositionControlOverrideCommand,
  buildSetCompositionControlsCommand,
  getCompositionControlCandidates,
  getCompositionControlSourceValue,
  normalizeCompositionControlValue,
  parseCompositionControlSchema,
} from './composition-controls'

/** `compositionControls` as the Rust session writes it (`composition_controls_to_value`). */
const RUST_SCHEMA = {
  version: 1,
  controls: [
    { id: 'title', name: 'Title', targetItemId: 'text-1', property: 'text.text', kind: 'text', defaultValue: 'Hello' },
    { id: 'tint', name: 'Tint', targetItemId: 'text-1', property: 'text.color', kind: 'color', defaultValue: '#ff8800' },
    { id: 'size', name: 'Size', targetItemId: 'ctl', property: 'control:slider:size', kind: 'slider', defaultValue: 42 },
    { id: 'spin', name: 'Spin', targetItemId: 'ctl', property: 'control:angle:spin', kind: 'angle', defaultValue: 90 },
    { id: 'pos', name: 'Position', targetItemId: 'ctl', property: 'control:point:pos', kind: 'point', defaultValue: [10, 20] },
    { id: 'depth', name: 'Depth', targetItemId: 'ctl', property: 'control:point3d:depth', kind: 'point3d', defaultValue: [1, 2, 3] },
    { id: 'show', name: 'Show', targetItemId: 'ctl', property: 'control:checkbox:show', kind: 'checkbox', defaultValue: true },
    { id: 'accent', name: 'Accent', targetItemId: 'ctl', property: 'control:color:accent', kind: 'color', defaultValue: '#00ff00' },
  ],
}

const TEXT: TimelineItem = {
  id: 'text-1',
  type: 'text',
  trackId: 't1',
  from: 0,
  durationInFrames: 60,
  label: 'Headline',
  text: 'Hello',
  color: '#ff8800',
} as TimelineItem

const CONTROLLER: TimelineItem = {
  id: 'ctl',
  type: 'shape',
  trackId: 't1',
  from: 0,
  durationInFrames: 60,
  label: 'Controller',
  shapeType: 'rectangle',
  fillColor: '#123456',
} as TimelineItem

/** A keyframes entry with Expression Controls as the session projects it. */
const CONTROLLER_KEYFRAMES: Pick<ItemKeyframes, 'itemId' | 'controls'> = {
  itemId: 'ctl',
  controls: [
    { id: 'size', name: 'Size', kind: 'slider', value: 7 },
    { id: 'accent', name: 'Accent', kind: 'color', value: [1, 0.5, 0, 1] },
    { id: 'target', name: 'Target', kind: 'layer', value: 'text-1' },
    { id: 'pos', name: '', kind: 'point', value: [3, 4] },
  ],
}

describe('composition controls schema parity with the session', () => {
  it('reads every promotable kind the session writes, unchanged', () => {
    expect(parseCompositionControlSchema(RUST_SCHEMA)).toEqual(RUST_SCHEMA)
  })

  it('keeps Expression Control promotions and typed defaults through the compositions store normalizer', () => {
    const normalized = normalizeSubComposition({
      editorKind: 'composite-2d' as const,
      items: [],
      tracks: [],
      compositionControls: structuredClone(RUST_SCHEMA) as never,
    })
    // The session validates targets: a control whose layer is gone stays.
    expect(normalized.compositionControls).toEqual(RUST_SCHEMA)
  })

  it('drops entries a template cannot promote or whose kind does not match', () => {
    const parsed = parseCompositionControlSchema({
      version: 1,
      controls: [
        { id: 'layer', name: 'L', targetItemId: 'ctl', property: 'control:layer:target', kind: 'layer', defaultValue: 'x' },
        { id: 'wrong', name: 'W', targetItemId: 'ctl', property: 'control:slider:size', kind: 'angle', defaultValue: 1 },
        { id: 'opacity', name: 'O', targetItemId: 'ctl', property: 'opacity', kind: 'slider', defaultValue: 1 },
        RUST_SCHEMA.controls[0],
        { ...RUST_SCHEMA.controls[1], id: 'title' },
      ],
    })
    expect(parsed?.controls.map((control) => control.id)).toEqual(['title'])
  })

  it('validates the same shapes in saved projects, typed overrides included', () => {
    const composition = {
      id: 'tpl',
      name: 'Lower third',
      items: [],
      tracks: [],
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 90,
      compositionControls: RUST_SCHEMA,
    }
    const instance = {
      id: 'inst',
      type: 'composition',
      trackId: 'v1',
      from: 0,
      durationInFrames: 90,
      label: 'Lower third',
      compositionId: 'tpl',
      compositionControlOverrides: { title: 'Bye', size: 12, pos: [1, 2], show: false, tint: [1, 0, 0, 1] },
    }
    const project = {
      id: 'p',
      name: 'P',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 3,
      schemaVersion: 1,
      metadata: { width: 1920, height: 1080, fps: 30 },
      timeline: { tracks: [], items: [instance], compositions: [composition] },
    }
    const result = validateProject(project)
    expect(result.success, JSON.stringify(result.errors?.issues)).toBe(true)

    const mismatched = structuredClone(project)
    mismatched.timeline.compositions[0]!.compositionControls.controls[2]!.kind = 'angle'
    expect(validateProject(mismatched).success).toBe(false)
  })
})

describe('composition control candidates and values', () => {
  const source = { items: [TEXT, CONTROLLER], keyframes: [CONTROLLER_KEYFRAMES] }

  it('offers text, colours and every Expression Control but layer controls', () => {
    const candidates = getCompositionControlCandidates(source)
    expect(candidates.map((candidate) => [candidate.property, candidate.kind, candidate.defaultValue])).toEqual([
      ['text.text', 'text', 'Hello'],
      ['text.color', 'color', '#ff8800'],
      ['shape.fillColor', 'color', '#123456'],
      ['control:slider:size', 'slider', 7],
      ['control:color:accent', 'color', '#ff8000'],
      ['control:point:pos', 'point', [3, 4]],
    ])
    expect(candidates.find((candidate) => candidate.property === 'control:point:pos')?.controlName).toBe('pos')
  })

  it('reads a template value from its layer or Expression Control, and the default once it is gone', () => {
    const { controls } = parseCompositionControlSchema(RUST_SCHEMA)!
    const size = controls.find((control) => control.id === 'size')!
    const pos = controls.find((control) => control.id === 'pos')!
    expect(getCompositionControlSourceValue(source, size)).toBe(7)
    expect(getCompositionControlSourceValue(source, pos)).toEqual([3, 4])
    expect(getCompositionControlSourceValue({ items: [], keyframes: [] }, size)).toBe(42)
  })

  it('normalizes values to the form each input shows', () => {
    expect(normalizeCompositionControlValue('color', [0, 0, 1, 1])).toBe('#0000ff')
    expect(normalizeCompositionControlValue('color', '#ABCDEF')).toBe('#abcdef')
    expect(normalizeCompositionControlValue('checkbox', 0)).toBe(false)
    expect(normalizeCompositionControlValue('point3d', [1, 2])).toBeNull()
    expect(normalizeCompositionControlValue('slider', '3')).toBeNull()
  })
})

describe('template session commands', () => {
  it('builds setCompositionControls, leaving a missing default for the session to read', () => {
    expect(
      buildSetCompositionControlsCommand('tpl', [
        { id: 'size', name: 'Size', targetItemId: 'ctl', property: 'control:slider:size', defaultValue: 42 },
        { id: 'title', name: 'Title', targetItemId: 'text-1', property: 'text.text' },
      ]),
    ).toEqual({
      op: 'setCompositionControls',
      composition_id: 'tpl',
      controls: [
        { id: 'size', name: 'Size', targetItemId: 'ctl', property: 'control:slider:size', defaultValue: 42 },
        { id: 'title', name: 'Title', targetItemId: 'text-1', property: 'text.text' },
      ],
    })
  })

  it('builds setCompositionControlOverride for the root and inside a composition, and clears with null', () => {
    expect(
      buildCompositionControlOverrideCommand({ scopeCompositionId: null, itemId: 'inst', controlId: 'pos', value: [5, 6] }),
    ).toEqual({ op: 'setCompositionControlOverride', item_id: 'inst', control_id: 'pos', value: [5, 6] })
    expect(
      buildCompositionControlOverrideCommand({ scopeCompositionId: 'outer', itemId: 'inst', controlId: 'show', value: null }),
    ).toEqual({
      op: 'setCompositionControlOverride',
      composition_id: 'outer',
      item_id: 'inst',
      control_id: 'show',
      value: null,
    })
  })
})
