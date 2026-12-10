import type { EditorCommand } from '@editor/host-bridge'
import type {
  CompositionControlDefinition,
  CompositionControlKind,
  CompositionControlProperty,
  CompositionControlSchema,
  CompositionControlValue,
  ExpressionControlProperty,
  LayerControlProperty,
  PromotableExpressionControlKind,
} from '@/types/composition-controls'
import {
  COMPOSITION_CONTROLS_VERSION,
  PROMOTABLE_EXPRESSION_CONTROL_KINDS,
} from '@/types/composition-controls'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'

/** What a composition holds that promoted controls read: its layers and their keyframes entries. */
export interface CompositionControlSource {
  items: readonly TimelineItem[]
  keyframes?: readonly Pick<ItemKeyframes, 'itemId' | 'controls'>[]
}

export interface CompositionControlCandidate {
  targetItemId: string
  targetLabel: string
  property: CompositionControlProperty
  kind: CompositionControlKind
  /** The Expression Control's own name; absent for layer properties. */
  controlName?: string
  defaultValue: CompositionControlValue
}

const LAYER_CONTROL_READERS = {
  'text.text': (item) => (item.type === 'text' && !item.textSpans?.length ? item.text : null),
  'text.color': (item) => (item.type === 'text' && !item.textSpans?.length ? item.color : null),
  'shape.fillColor': (item) =>
    item.type === 'shape' && item.fillType !== 'linear' ? item.fillColor : null,
  'shape.strokeColor': (item) =>
    item.type === 'shape' && item.strokeEnabled && item.strokeColor ? item.strokeColor : null,
} satisfies Record<LayerControlProperty, (item: TimelineItem) => string | null | undefined>

const LAYER_CONTROL_KINDS: Record<LayerControlProperty, CompositionControlKind> = {
  'text.text': 'text',
  'text.color': 'color',
  'shape.fillColor': 'color',
  'shape.strokeColor': 'color',
}

function isLayerControlProperty(value: string): value is LayerControlProperty {
  return Object.prototype.hasOwnProperty.call(LAYER_CONTROL_KINDS, value)
}

export function isPromotableExpressionControlKind(
  value: unknown,
): value is PromotableExpressionControlKind {
  return (PROMOTABLE_EXPRESSION_CONTROL_KINDS as readonly unknown[]).includes(value)
}

export function expressionControlProperty(
  kind: PromotableExpressionControlKind,
  controlId: string,
): ExpressionControlProperty {
  return `control:${kind}:${controlId}`
}

/** A promotable property key and the kind it shows as, or `null` for anything a template cannot promote. */
export function parseCompositionControlProperty(
  value: unknown,
): { property: CompositionControlProperty; kind: CompositionControlKind; controlId?: string } | null {
  if (typeof value !== 'string') return null
  if (isLayerControlProperty(value)) return { property: value, kind: LAYER_CONTROL_KINDS[value] }
  const match = /^control:([a-z0-9]+):([^:]+)$/.exec(value)
  if (!match || !isPromotableExpressionControlKind(match[1])) return null
  return {
    property: value as ExpressionControlProperty,
    kind: match[1],
    controlId: match[2],
  }
}

function toHexChannel(channel: number): string {
  const byte = Math.round(Math.min(1, Math.max(0, channel)) * 255)
  return byte.toString(16).padStart(2, '0')
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value)
}

function numberList(value: unknown, length: number): number[] | null {
  return Array.isArray(value) && value.length === length && value.every(isFiniteNumber)
    ? [...value]
    : null
}

/** Whether two control values are the same value (points compared coordinate by coordinate). */
export function sameCompositionControlValue(a: CompositionControlValue, b: CompositionControlValue): boolean {
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((value, index) => value === b[index])
  }
  return a === b
}

/**
 * A value in the form the control's input shows and the session accepts: text as a string, colours
 * as `#rrggbb` (`#rgb`, `#rrggbbaa` and a `[r, g, b, a]` list of 0-1 channels become it), slider and angle as a number,
 * a checkbox as a boolean, points as two or three numbers. `null` when the value does not fit.
 */
export function normalizeCompositionControlValue(
  kind: CompositionControlKind,
  value: unknown,
): CompositionControlValue | null {
  switch (kind) {
    case 'text':
      return typeof value === 'string' ? value : null
    case 'color': {
      if (typeof value === 'string') {
        const hex = value.trim().toLowerCase()
        if (/^#[0-9a-f]{6}([0-9a-f]{2})?$/.test(hex)) return hex.slice(0, 7)
        if (/^#[0-9a-f]{3}$/.test(hex)) return `#${[...hex.slice(1)].map((digit) => digit + digit).join('')}`
        return null
      }
      if (Array.isArray(value) && (value.length === 3 || value.length === 4) && value.every(isFiniteNumber)) {
        return `#${value.slice(0, 3).map(toHexChannel).join('')}`
      }
      return null
    }
    case 'slider':
    case 'angle':
      return isFiniteNumber(value) ? value : null
    case 'checkbox':
      if (typeof value === 'boolean') return value
      return isFiniteNumber(value) ? value !== 0 : null
    case 'point':
      return numberList(value, 2)
    case 'point3d':
      return numberList(value, 3)
  }
}

function readSourceValue(
  source: CompositionControlSource,
  control: Pick<CompositionControlDefinition, 'targetItemId' | 'property' | 'kind'>,
): CompositionControlValue | null {
  const parsed = parseCompositionControlProperty(control.property)
  if (!parsed) return null
  if (parsed.controlId === undefined) {
    const target = source.items.find((item) => item.id === control.targetItemId)
    const value = target ? LAYER_CONTROL_READERS[parsed.property as LayerControlProperty](target) : null
    return value ?? null
  }
  const entry = source.keyframes?.find((candidate) => candidate.itemId === control.targetItemId)
  const expressionControl = entry?.controls?.find(
    (candidate) => candidate.id === parsed.controlId && candidate.kind === parsed.kind,
  )
  return expressionControl
    ? normalizeCompositionControlValue(parsed.kind, expressionControl.value)
    : null
}

/** The value a control has in its template right now; its stored default once the target is gone. */
export function getCompositionControlSourceValue(
  source: CompositionControlSource,
  control: Pick<CompositionControlDefinition, 'targetItemId' | 'property' | 'kind' | 'defaultValue'>,
): CompositionControlValue {
  return (
    readSourceValue(source, control) ??
    normalizeCompositionControlValue(control.kind, control.defaultValue) ??
    control.defaultValue
  )
}

/** Every property of the composition's layers a template can promote: text, colours and Expression Controls. */
export function getCompositionControlCandidates(
  source: CompositionControlSource,
): CompositionControlCandidate[] {
  const entriesByItemId = new Map((source.keyframes ?? []).map((entry) => [entry.itemId, entry]))
  return source.items.flatMap((item) => {
    const layerProperties: LayerControlProperty[] =
      item.type === 'text'
        ? ['text.text', 'text.color']
        : item.type === 'shape'
          ? ['shape.fillColor', 'shape.strokeColor']
          : []
    const layerCandidates = layerProperties.flatMap((property): CompositionControlCandidate[] => {
      const value = LAYER_CONTROL_READERS[property](item)
      return value == null
        ? []
        : [
            {
              targetItemId: item.id,
              targetLabel: item.label,
              property,
              kind: LAYER_CONTROL_KINDS[property],
              defaultValue: value,
            },
          ]
    })
    const controlCandidates = (entriesByItemId.get(item.id)?.controls ?? []).flatMap(
      (control): CompositionControlCandidate[] => {
        if (!isPromotableExpressionControlKind(control.kind)) return []
        const value = normalizeCompositionControlValue(control.kind, control.value)
        if (value === null) return []
        return [
          {
            targetItemId: item.id,
            targetLabel: item.label,
            property: expressionControlProperty(control.kind, control.id),
            kind: control.kind,
            controlName: control.name.trim() || control.id,
            defaultValue: value,
          },
        ]
      },
    )
    return [...layerCandidates, ...controlCandidates]
  })
}

function readNonEmptyString(value: unknown): string | null {
  if (typeof value !== 'string') return null
  const trimmed = value.trim()
  return trimmed.length > 0 ? trimmed : null
}

function isControlValue(value: unknown): value is CompositionControlValue {
  return (
    typeof value === 'string' ||
    typeof value === 'boolean' ||
    isFiniteNumber(value) ||
    (Array.isArray(value) && value.every(isFiniteNumber))
  )
}

/**
 * Reads `compositionControls` as the session writes it. Only the shape is checked (version, ids,
 * a promotable property whose kind matches, a JSON control value); the session validates targets
 * and values, so a control whose layer is gone stays and its instances show its default.
 */
export function parseCompositionControlSchema(value: unknown): CompositionControlSchema | undefined {
  if (!value || typeof value !== 'object') return undefined
  const candidate = value as { version?: unknown; controls?: unknown }
  if (candidate.version !== COMPOSITION_CONTROLS_VERSION || !Array.isArray(candidate.controls)) {
    return undefined
  }

  const seenIds = new Set<string>()
  const controls: CompositionControlDefinition[] = []
  for (const raw of candidate.controls) {
    if (!raw || typeof raw !== 'object') continue
    const entry = raw as Record<string, unknown>
    const id = readNonEmptyString(entry.id)
    const targetItemId = readNonEmptyString(entry.targetItemId)
    const parsed = parseCompositionControlProperty(entry.property)
    if (!id || !targetItemId || !parsed || seenIds.has(id)) continue
    if (entry.kind !== parsed.kind || !isControlValue(entry.defaultValue)) continue
    seenIds.add(id)
    controls.push({
      id,
      name: typeof entry.name === 'string' ? entry.name : id,
      targetItemId,
      property: parsed.property,
      kind: parsed.kind,
      defaultValue: Array.isArray(entry.defaultValue) ? [...entry.defaultValue] : entry.defaultValue,
    })
  }

  return controls.length > 0 ? { version: COMPOSITION_CONTROLS_VERSION, controls } : undefined
}

/** A promotion as `setCompositionControls` takes it; a missing default is read by the session. */
export interface CompositionControlPromotion {
  id: string
  name: string
  targetItemId: string
  property: CompositionControlProperty
  defaultValue?: CompositionControlValue
}

export function buildSetCompositionControlsCommand(
  compositionId: string,
  controls: readonly CompositionControlPromotion[],
): EditorCommand {
  return {
    op: 'setCompositionControls',
    composition_id: compositionId,
    controls: controls.map((control) => ({
      id: control.id,
      name: control.name,
      targetItemId: control.targetItemId,
      property: control.property,
      ...(control.defaultValue !== undefined ? { defaultValue: control.defaultValue } : {}),
    })),
  }
}

/**
 * Sets (or with `null` clears) one template control on an instance. `scopeCompositionId` is the
 * composition holding the instance layer, `null` at the root timeline.
 */
export function buildCompositionControlOverrideCommand(params: {
  scopeCompositionId: string | null
  itemId: string
  controlId: string
  value: CompositionControlValue | null
}): EditorCommand {
  return {
    op: 'setCompositionControlOverride',
    ...(params.scopeCompositionId ? { composition_id: params.scopeCompositionId } : {}),
    item_id: params.itemId,
    control_id: params.controlId,
    value: params.value,
  }
}
