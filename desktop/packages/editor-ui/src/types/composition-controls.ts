export const COMPOSITION_CONTROLS_VERSION = 1 as const

/** Layer properties a template promotes directly. */
export type LayerControlProperty = 'text.text' | 'text.color' | 'shape.fillColor' | 'shape.strokeColor'

/** Expression Control kinds a template promotes (a Layer Control is not promotable). */
export const PROMOTABLE_EXPRESSION_CONTROL_KINDS = [
  'slider',
  'point',
  'point3d',
  'angle',
  'checkbox',
  'color',
] as const
export type PromotableExpressionControlKind = (typeof PROMOTABLE_EXPRESSION_CONTROL_KINDS)[number]

/** An Expression Control as its registry key names it: `control:<kind>:<controlId>`. */
export type ExpressionControlProperty = `control:${PromotableExpressionControlKind}:${string}`

export type CompositionControlProperty = LayerControlProperty | ExpressionControlProperty

/** How the editor shows a promoted control: text, colour, or the Expression Control's kind. */
export type CompositionControlKind = 'text' | PromotableExpressionControlKind

/**
 * A control value as project JSON writes it: a string (text, or a colour as `#rrggbb`), a number
 * (slider, angle), a boolean (checkbox), or a list of numbers (a point, or a colour as `[r, g, b, a]`).
 */
export type CompositionControlValue = string | number | boolean | number[]

export interface CompositionControlDefinition {
  id: string
  name: string
  targetItemId: string
  property: CompositionControlProperty
  kind: CompositionControlKind
  defaultValue: CompositionControlValue
}

export interface CompositionControlSchemaV1 {
  version: typeof COMPOSITION_CONTROLS_VERSION
  controls: CompositionControlDefinition[]
}

export type CompositionControlSchema = CompositionControlSchemaV1
export type CompositionControlOverrides = Record<string, CompositionControlValue>
