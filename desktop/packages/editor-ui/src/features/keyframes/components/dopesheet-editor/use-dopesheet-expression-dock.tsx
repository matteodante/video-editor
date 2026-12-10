import { useEffect, useMemo, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { buildExpressionDockContext } from './expression-dock-context'
import { DopesheetExpressionDockLayer } from './dopesheet-expression-dock-layer'
import { getKeyframePropertyLabel } from '@/features/keyframes/utils/property-i18n'
import type { PropertyExpressionEditorApi } from './use-property-expression-editor'
import type { DopesheetEditorProps } from './dopesheet-editor-props'
import type { DopesheetPropertyRow } from './dopesheet-types'

export interface UseDopesheetExpressionDockOptions {
  editor: PropertyExpressionEditorApi['expressionEditor']
  referencePick: PropertyExpressionEditorApi['expressionReferencePick']
  dockRef: PropertyExpressionEditorApi['expressionDockRef']
  textareaRef: PropertyExpressionEditorApi['expressionTextareaRef']
  setEditor: PropertyExpressionEditorApi['setExpressionEditor']
  setReferencePick: PropertyExpressionEditorApi['setExpressionReferencePick']
  beginReferenceDrag: PropertyExpressionEditorApi['beginExpressionReferenceDrag']
  applyPreset: PropertyExpressionEditorApi['applyExpressionPreset']
  itemId: string
  rows: DopesheetPropertyRow[]
  compoundRows: NonNullable<DopesheetEditorProps['compoundPropertyRows']>
  expressions: NonNullable<DopesheetEditorProps['propertyExpressions']>
  currentFrame: number
  globalFrame: DopesheetEditorProps['globalFrame']
  itemFrom: number
  onSetPropertyExpression: DopesheetEditorProps['onSetPropertyExpression']
  onRemovePropertyExpression: DopesheetEditorProps['onRemovePropertyExpression']
}

export function useDopesheetExpressionDock({
  editor,
  referencePick,
  dockRef,
  textareaRef,
  setEditor,
  setReferencePick,
  beginReferenceDrag,
  applyPreset,
  itemId,
  rows,
  compoundRows,
  expressions,
  currentFrame,
  globalFrame,
  itemFrom,
  onSetPropertyExpression,
  onRemovePropertyExpression,
}: UseDopesheetExpressionDockOptions): ReactNode {
  const { t } = useTranslation()
  const expressionDockContext = useMemo(() => {
    if (!editor) return null
    return buildExpressionDockContext({
      editor,
      rows,
      compoundRows,
      expressions,
      getPropertyLabel: (property) => getKeyframePropertyLabel(t, property),
    })
  }, [compoundRows, editor, expressions, rows, t])
  useEffect(() => {
    if (editor && !expressionDockContext) {
      setReferencePick(null)
      setEditor(null)
    }
  }, [expressionDockContext, editor, setEditor, setReferencePick])

  return editor && expressionDockContext ? (
    <DopesheetExpressionDockLayer
      context={expressionDockContext}
      editor={editor}
      pickingReference={referencePick?.property === expressionDockContext.property}
      itemId={itemId}
      compositionFrame={globalFrame ?? itemFrom + currentFrame}
      rootRef={dockRef}
      textareaRef={textareaRef}
      setEditor={setEditor}
      setReferencePick={setReferencePick}
      beginReferenceDrag={beginReferenceDrag}
      applyPreset={applyPreset}
      onSetPropertyExpression={onSetPropertyExpression}
      onRemovePropertyExpression={onRemovePropertyExpression}
    />
  ) : null
}
