import type { ExpressionDiagnostic, ExpressionReportValue } from '@editor/host-bridge'

/** The source split around a diagnostic's UTF-16 `[start, end)` range, for an inline highlight. */
export interface DiagnosticSourceSlices {
  before: string
  marked: string
  after: string
}

/**
 * Splits `source` at a diagnostic's range, clamped to the source. An empty range (an error at one
 * place, such as the end of the input) still marks something: the character it points at, or an
 * empty `marked` at the very end that the editor draws as a caret-wide mark.
 */
export function sliceSourceAtDiagnostic(
  source: string,
  diagnostic: Pick<ExpressionDiagnostic, 'start' | 'end'>,
): DiagnosticSourceSlices {
  const start = Math.max(0, Math.min(source.length, Math.trunc(diagnostic.start)))
  let end = Math.max(start, Math.min(source.length, Math.trunc(diagnostic.end)))
  if (end === start && start < source.length) {
    const code = source.charCodeAt(start)
    const isHighSurrogate = code >= 0xd800 && code <= 0xdbff
    end = Math.min(source.length, start + (isHighSurrogate ? 2 : 1))
  }
  return {
    before: source.slice(0, start),
    marked: source.slice(start, end),
    after: source.slice(end),
  }
}

/** A value as the session reports it, for the pre- and post-expression readouts. */
export function formatExpressionValue(value: ExpressionReportValue | undefined): string {
  if (value === undefined) return '—'
  if (typeof value === 'number') return Number.isFinite(value) ? value.toFixed(2) : '—'
  if (typeof value === 'boolean') return String(value)
  if (typeof value === 'string') return JSON.stringify(value)
  return `[${value.map((component) => (Number.isFinite(component) ? component.toFixed(2) : '—')).join(', ')}]`
}

/** Which diagnostic the editor shows: the draft's syntax error first, then the stored expression's runtime error. */
export type ShownExpressionDiagnostic =
  | { kind: 'compile'; diagnostic: ExpressionDiagnostic }
  | { kind: 'runtime'; diagnostic: ExpressionDiagnostic }

/**
 * The runtime error belongs to the stored source, so it is shown (and its range marked) only while
 * the draft is that source; a draft that compiles but differs has not run yet.
 */
export function pickShownDiagnostic(params: {
  draftSource: string
  storedSource: string | undefined
  compileDiagnostic: ExpressionDiagnostic | null
  runtimeError: ExpressionDiagnostic | null
}): ShownExpressionDiagnostic | null {
  if (params.compileDiagnostic) return { kind: 'compile', diagnostic: params.compileDiagnostic }
  if (params.runtimeError && params.storedSource === params.draftSource) {
    return { kind: 'runtime', diagnostic: params.runtimeError }
  }
  return null
}
