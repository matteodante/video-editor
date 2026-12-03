import type { Dispatch, RefObject, SetStateAction } from 'react'
import type { DirectLinkableProperty } from '@/types/keyframe'
import { DopesheetExpressionDock } from './dopesheet-expression-dock'
import { formatExpressionValue, type ExpressionDockContext } from './expression-dock-context'
import type {
  ExpressionReferenceDragOrigin,
  PropertyExpressionDraft,
} from './expression-reference-utils'
import type { PropertyExpressionEditorApi } from './use-property-expression-editor'

export interface DopesheetExpressionDockLayerProps {
  context: ExpressionDockContext
  editor: PropertyExpressionDraft
  pickingReference: boolean
  itemId: string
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
  rootRef,
  textareaRef,
  setEditor,
  setReferencePick,
  beginReferenceDrag,
  applyPreset,
  onSetPropertyExpression,
  onRemovePropertyExpression,
}: DopesheetExpressionDockLayerProps) {
  const { property } = context
  return (
    <DopesheetExpressionDock
      property={property}
      propertyLabel={context.propertyLabel}
      source={editor.source}
      enabled={editor.enabled}
      preExpressionDisplay={formatExpressionValue(context.preExpressionValue)}
      postExpressionDisplay={formatExpressionValue(context.postExpressionValue)}
      error={context.error}
      hasStoredExpression={context.hasStoredExpression}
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
        if (context.error) return
        onSetPropertyExpression?.(property, editor.source, editor.enabled)
        setReferencePick(null)
        setEditor(null)
      }}
    />
  )
}
