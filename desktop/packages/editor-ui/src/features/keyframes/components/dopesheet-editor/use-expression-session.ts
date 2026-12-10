import { useEffect, useState } from 'react'
import type { ExpressionDiagnostic, ExpressionReport } from '@editor/host-bridge'
import { getHostBridge } from '@/studio/desktop/bridge'
import { getActiveCompositionId } from '@/features/keyframes/deps/active-composition'

export const EXPRESSION_CHECK_DEBOUNCE_MS = 150

export interface ExpressionCheckState {
  /** The draft's syntax error, or `null` when it compiles (or the session cannot check). */
  diagnostic: ExpressionDiagnostic | null
  /** A check of the current draft is waiting or running: Apply stays off until it answers. */
  pending: boolean
}

interface CheckResult {
  source: string
  diagnostic: ExpressionDiagnostic | null
}

/**
 * Compiles the draft in the Rust session ~150 ms after typing stops. A reply for an older draft is
 * dropped; without `checkExpression` on the bridge nothing is reported.
 */
export function useExpressionCheck(source: string): ExpressionCheckState {
  const session = getHostBridge()?.session
  const canCheck = Boolean(session?.checkExpression)
  const [result, setResult] = useState<CheckResult | null>(null)

  useEffect(() => {
    if (!session?.checkExpression) return
    let current = true
    const timer = setTimeout(() => {
      session.checkExpression?.(source).then(
        (diagnostic) => {
          if (current) setResult({ source, diagnostic })
        },
        (error: unknown) => {
          if (!current) return
          const message = error instanceof Error ? error.message : String(error)
          setResult({ source, diagnostic: { message, line: 1, column: 1, start: 0, end: 0 } })
        },
      )
    }, EXPRESSION_CHECK_DEBOUNCE_MS)
    return () => {
      current = false
      clearTimeout(timer)
    }
  }, [session, source])

  if (!canCheck) return { diagnostic: null, pending: false }
  if (result?.source !== source) return { diagnostic: null, pending: true }
  return { diagnostic: result.diagnostic, pending: false }
}

interface ReportResult {
  target: string
  key: string
  report: ExpressionReport | null
}

/** The session revision, from the bridge's own change events (any command, undo or redo). */
function useSessionRevision(): number {
  const session = getHostBridge()?.session
  const [revision, setRevision] = useState(0)
  useEffect(() => session?.onDelta((delta) => setRevision(delta.revision)), [session])
  return revision
}

/**
 * What the stored expression on `property` gives at `frame` (the active composition's frames),
 * asked of the Rust session again whenever the frame, the stored expression or the session
 * revision changes; the last answer for the same property stays shown until the next one
 * arrives. `null` before the first answer, without a stored expression, or when the bridge
 * cannot report.
 */
export function useExpressionReport(params: {
  itemId: string
  property: string
  frame: number
  /** The stored expression's source and enabled state, or `null` when the property has none. */
  storedExpression: { source: string; enabled: boolean } | null
}): ExpressionReport | null {
  const session = getHostBridge()?.session
  const canReport = Boolean(session?.expressionReport)
  const revision = useSessionRevision()
  const compositionId = getActiveCompositionId()
  const [result, setResult] = useState<ReportResult | null>(null)
  const { itemId, property, frame, storedExpression } = params
  const hasStoredExpression = storedExpression !== null
  const target = `${compositionId ?? ''}\u0000${itemId}\u0000${property}`
  const key = [
    target,
    frame,
    revision,
    storedExpression?.enabled ?? '',
    storedExpression?.source ?? '',
  ].join('\u0000')

  useEffect(() => {
    if (!session?.expressionReport || !hasStoredExpression) return
    let current = true
    session.expressionReport(itemId, property, frame, compositionId).then(
      (value) => {
        if (current) setResult({ target, key, report: value })
      },
      () => {
        if (current) setResult({ target, key, report: null })
      },
    )
    return () => {
      current = false
    }
  }, [compositionId, frame, hasStoredExpression, itemId, key, property, session, target])

  if (!canReport || !hasStoredExpression || result?.target !== target) return null
  return result.report
}
