import {
  isLinkableAnimatableProperty,
  type AnimatableProperty,
  type DirectLinkableProperty,
  type PropertyExpression,
} from '@/types/keyframe'
import type { CompoundPropertyInputConfig } from './compound-property-inputs'
import type { DopesheetPropertyRow } from './dopesheet-types'
import type { PropertyExpressionDraft } from './expression-reference-utils'

export interface ExpressionDockContext {
  property: DirectLinkableProperty
  propertyLabel: string
  storedExpression: PropertyExpression | undefined
}

function findExpressionTargetRow(
  rows: readonly DopesheetPropertyRow[],
  compoundRows: Partial<Record<AnimatableProperty, CompoundPropertyInputConfig>>,
  property: DirectLinkableProperty,
): DopesheetPropertyRow | undefined {
  return rows.find((candidate) => {
    const compoundProperty = compoundRows[candidate.property]?.linkProperty
    const scalarProperty = isLinkableAnimatableProperty(candidate.property)
      ? candidate.property
      : null
    return (compoundProperty ?? scalarProperty) === property
  })
}

/** The dock's target row and stored expression; `null` once the edited property has no row (the dock closes). */
export function buildExpressionDockContext(params: {
  editor: PropertyExpressionDraft
  rows: readonly DopesheetPropertyRow[]
  compoundRows: Partial<Record<AnimatableProperty, CompoundPropertyInputConfig>>
  expressions: readonly PropertyExpression[]
  getPropertyLabel: (property: AnimatableProperty) => string
}): ExpressionDockContext | null {
  const row = findExpressionTargetRow(params.rows, params.compoundRows, params.editor.property)
  if (!row) return null
  const compoundRow = params.compoundRows[row.property]
  return {
    property: params.editor.property,
    propertyLabel: compoundRow?.label ?? params.getPropertyLabel(row.property),
    storedExpression: params.expressions.find(
      (expression) => expression.targetProperty === params.editor.property,
    ),
  }
}
