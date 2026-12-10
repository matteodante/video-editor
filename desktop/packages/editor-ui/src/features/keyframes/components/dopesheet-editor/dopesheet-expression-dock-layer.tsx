import type { Dispatch, RefObject, SetStateAction } from 'react'
import type { DirectLinkableProperty } from '@/types/keyframe'
import { DopesheetExpressionDock } from './dopesheet-expression-dock'
import type { ExpressionDockContext } from './expression-dock-context'
import { formatExpressionValue, pickShownDiagnostic } from './expression-diagnostics'
import type {
  ExpressionReferenceDragOrigin,
  PropertyExpressionDraft,
} from './expression-reference-utils'
import { useExpressionCheck, useExpressionReport } from './use-expression-session'
import type { PropertyExpressionEditorApi } from './use-property-expression-editor'

export interface DopesheetExpressionDockLayerProps {
  context: ExpressionDockContext
  editor: PropertyExpressionDraft
  pickingReference: boolean
  itemId: string
  /** The playhead in the active composition's frames, where the session reports the expression. */
  compositionFrame: number
  rootRef: RefObject<HTMLElement | null>
  textareaRef: RefObject<HTMLTextAreaElement | null>
  setEditor: Dispatch<SetStateAction<PropertyExpressionDraft | null>>
  setReferencePick: Dispatch<SetStateAction<ExpressionReferenceDragOrigin | null>>
  beginReferenceDrag: PropertyExpressionEditorApi['beginExpressionReferenceDrag']
  applyPreset: PropertyExpressionEditorApi['applyExpressionPreset']
  onSetPropertyExpression?: (
    property: DirectLinkableProperty,
    source: string,
    enabled: boolean,
  ) => void
  onRemovePropertyExpression?: (property: DirectLinkableProperty) => void
}

export function DopesheetExpressionDockLayer({
  context,
  editor,
  pickingReference,
  itemId,
  compositionFrame,
  rootRef,
  textareaRef,
  setEditor,
  setReferencePick,
  beginReferenceDrag,
  applyPreset,
  onSetPropertyExpression,
  onRemovePropertyExpression,
}: DopesheetExpressionDockLayerProps) {
  const { property, storedExpression } = context
  const check = useExpressionCheck(editor.source)
  const report = useExpressionReport({
    itemId,
    property,
    frame: Math.round(compositionFrame),
    storedExpression: storedExpression
      ? { source: storedExpression.source, enabled: storedExpression.enabled }
      : null,
  })
  const shownDiagnostic = pickShownDiagnostic({
    draftSource: editor.source,
    storedSource: storedExpression?.source,
    compileDiagnostic: check.diagnostic,
    runtimeError: report?.error ?? null,
  })
  const canApply = !check.pending && check.diagnostic === null

  return (
    <DopesheetExpressionDock
      property={property}
      propertyLabel={context.propertyLabel}
      source={editor.source}
      enabled={editor.enabled}
      preExpressionDisplay={formatExpressionValue(report?.pre)}
      postExpressionDisplay={formatExpressionValue(report?.value)}
      diagnostic={shownDiagnostic}
      checking={check.pending}
      canApply={canApply}
      hasStoredExpression={storedExpression !== undefined}
      pickingReference={pickingReference}
      rootRef={rootRef}
      textareaRef={textareaRef}
      onSourceChange={(source, selectionStart, selectionEnd) =>
        setEditor((current) =>
          current?.property === property
            ? { ...current, source, selectionStart, selectionEnd }
            : current,
        )
      }
      onSelectionChange={(selectionStart, selectionEnd) =>
        setEditor((current) =>
          current?.property === property ? { ...current, selectionStart, selectionEnd } : current,
        )
      }
      onToggleEnabled={() =>
        setEditor((current) =>
          current?.property === property ? { ...current, enabled: !current.enabled } : current,
        )
      }
      onApplyPreset={(source) => applyPreset(property, source)}
      onReferencePointerDown={(event, selectionStart, selectionEnd) => {
        setReferencePick(null)
        beginReferenceDrag(event, { itemId, property, selectionStart, selectionEnd })
      }}
      onToggleReferencePicking={(selectionStart, selectionEnd) =>
        setReferencePick((current) =>
          current?.property === property
            ? null
            : { itemId, property, selectionStart, selectionEnd },
        )
      }
      onRemove={() => {
        onRemovePropertyExpression?.(property)
        setReferencePick(null)
        setEditor(null)
      }}
      onCancel={() => {
        setReferencePick(null)
        setEditor(null)
      }}
      onApply={() => {
        if (!canApply) return
        onSetPropertyExpression?.(property, editor.source, editor.enabled)
        setReferencePick(null)
        setEditor(null)
      }}
    />
  )
}
