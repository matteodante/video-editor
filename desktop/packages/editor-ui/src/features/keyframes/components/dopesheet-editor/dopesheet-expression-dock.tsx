import type { PointerEvent as ReactPointerEvent, RefObject } from 'react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { BookOpenText, Braces, Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/shared/ui/cn'
import type { DirectLinkableProperty } from '@/types/keyframe'
import { DopesheetExpressionPresetsMenu } from './dopesheet-expression-menus'
import { DopesheetExpressionGuide } from './dopesheet-expression-guide'
import { sliceSourceAtDiagnostic, type ShownExpressionDiagnostic } from './expression-diagnostics'
import { PickWhipIcon } from './pick-whip-icon'

/** Shared box metrics: the highlight layer must wrap exactly like the textarea above it. */
const SOURCE_BOX_CLASS =
  'rounded border px-2 py-1.5 font-mono text-[10px] leading-4 whitespace-pre-wrap break-words'

/**
 * The source drawn behind the transparent-background textarea, with the diagnostic's range marked
 * (red for a syntax error in the draft, amber for the stored expression's runtime error).
 */
function DiagnosticHighlightLayer({
  source,
  diagnostic,
  layerRef,
}: {
  source: string
  diagnostic: ShownExpressionDiagnostic | null
  layerRef: RefObject<HTMLDivElement | null>
}) {
  const slices = diagnostic ? sliceSourceAtDiagnostic(source, diagnostic.diagnostic) : null
  return (
    <div
      ref={layerRef}
      aria-hidden="true"
      className={cn(
        SOURCE_BOX_CLASS,
        'pointer-events-none absolute inset-0 overflow-hidden border-transparent text-transparent',
      )}
    >
      {slices ? (
        <>
          {slices.before}
          <mark
            data-testid="expression-diagnostic-range"
            className={cn(
              'rounded-[2px] text-transparent underline decoration-wavy underline-offset-2',
              diagnostic?.kind === 'compile'
                ? 'bg-red-500/25 decoration-red-400'
                : 'bg-amber-500/20 decoration-amber-400',
              slices.marked === '' && 'inline-block w-[0.6em]',
            )}
          >
            {slices.marked === '' ? '\u00a0' : slices.marked}
          </mark>
          {slices.after}
        </>
      ) : (
        source
      )}
      {'\n'}
    </div>
  )
}

export const EXPRESSION_DOCK_HEIGHT = 176

interface DopesheetExpressionDockProps {
  property: DirectLinkableProperty
  propertyLabel: string
  source: string
  enabled: boolean
  preExpressionDisplay: string
  postExpressionDisplay: string
  diagnostic: ShownExpressionDiagnostic | null
  checking: boolean
  canApply: boolean
  hasStoredExpression: boolean
  pickingReference: boolean
  rootRef: RefObject<HTMLElement | null>
  textareaRef: RefObject<HTMLTextAreaElement | null>
  onSourceChange: (source: string, selectionStart: number, selectionEnd: number) => void
  onSelectionChange: (selectionStart: number, selectionEnd: number) => void
  onToggleEnabled: () => void
  onApplyPreset: (source: string) => void
  onReferencePointerDown: (
    event: ReactPointerEvent<HTMLButtonElement>,
    selectionStart: number,
    selectionEnd: number,
  ) => void
  onToggleReferencePicking: (selectionStart: number, selectionEnd: number) => void
  onRemove: () => void
  onCancel: () => void
  onApply: () => void
}

export function DopesheetExpressionDock({
  property,
  propertyLabel,
  source,
  enabled,
  preExpressionDisplay,
  postExpressionDisplay,
  diagnostic,
  checking,
  canApply,
  hasStoredExpression,
  pickingReference,
  rootRef,
  textareaRef,
  onSourceChange,
  onSelectionChange,
  onToggleEnabled,
  onApplyPreset,
  onReferencePointerDown,
  onToggleReferencePicking,
  onRemove,
  onCancel,
  onApply,
}: DopesheetExpressionDockProps) {
  const { t } = useTranslation()
  const [showSyntaxGuide, setShowSyntaxGuide] = useState(false)
  const highlightRef = useRef<HTMLDivElement | null>(null)
  const getSelection = () => ({
    selectionStart: textareaRef.current?.selectionStart ?? source.length,
    selectionEnd: textareaRef.current?.selectionEnd ?? source.length,
  })

  return (
    <section
      ref={rootRef}
      className="flex flex-shrink-0 flex-col border-t border-border bg-background/95 shadow-[0_-8px_24px_rgba(0,0,0,0.22)]"
      style={{ minHeight: EXPRESSION_DOCK_HEIGHT }}
      role="region"
      aria-label={t('expressions.editor.region', { property: propertyLabel })}
      data-testid="dopesheet-expression-dock"
    >
      <div
        data-testid="expression-dock-header"
        className="flex min-h-8 flex-shrink-0 flex-wrap items-center justify-between gap-x-2 gap-y-1 border-b border-border/60 px-2 py-1"
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <Braces className="h-3.5 w-3.5 shrink-0 text-sky-400" />
          <span
            className="min-w-0 truncate text-[11px] font-medium text-foreground"
            title={t('expressions.editor.title', { property: propertyLabel })}
          >
            {t('expressions.editor.title', { property: propertyLabel })}
          </span>
          <span className="shrink-0 whitespace-nowrap rounded bg-sky-500/10 px-1 py-0.5 text-[8px] font-medium uppercase tracking-wide text-sky-300">
            {t('expressions.editor.language')}
          </span>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className={cn(
              'h-6 shrink-0 whitespace-nowrap px-2 text-[10px]',
              enabled ? 'text-sky-300' : 'text-muted-foreground',
            )}
            aria-pressed={enabled}
            onClick={onToggleEnabled}
          >
            {enabled ? t('expressions.editor.enabled') : t('expressions.editor.disabled')}
          </Button>
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {hasStoredExpression ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-6 shrink-0 gap-1 whitespace-nowrap px-2 text-[10px] text-destructive hover:text-destructive"
              onClick={onRemove}
            >
              <Trash2 className="h-3 w-3 shrink-0" />
              {t('expressions.editor.remove')}
            </Button>
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="h-6 shrink-0 whitespace-nowrap px-2 text-[10px]"
            onClick={onCancel}
          >
            {t('expressions.editor.cancel')}
          </Button>
          <Button
            type="button"
            size="sm"
            className="h-6 shrink-0 whitespace-nowrap px-2 text-[10px]"
            disabled={!canApply}
            onClick={onApply}
            data-testid="expression-editor-apply"
          >
            {t('expressions.editor.apply')}
          </Button>
        </div>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_minmax(0,1.35fr)] gap-2 p-2">
        <div className="flex min-w-0 flex-col gap-1">
          {showSyntaxGuide ? (
            <DopesheetExpressionGuide
              property={property}
              onApplyPreset={onApplyPreset}
              onClose={() => setShowSyntaxGuide(false)}
            />
          ) : (
            <>
              <div className="grid grid-cols-2 gap-1 text-[9px]">
                <div className="min-w-0 rounded border border-border/70 bg-background/70 px-2 py-1">
                  <div
                    className="truncate leading-tight text-muted-foreground"
                    title={t('expressions.editor.preValue')}
                  >
                    {t('expressions.editor.preValue')}
                  </div>
                  <div
                    className="truncate font-mono text-foreground"
                    data-testid="expression-pre-value"
                  >
                    {preExpressionDisplay}
                  </div>
                </div>
                <div className="min-w-0 rounded border border-border/70 bg-background/70 px-2 py-1">
                  <div
                    className="truncate leading-tight text-muted-foreground"
                    title={t('expressions.editor.postValue')}
                  >
                    {t('expressions.editor.postValue')}
                  </div>
                  <div
                    className="truncate font-mono text-foreground"
                    data-testid="expression-post-value"
                  >
                    {postExpressionDisplay}
                  </div>
                </div>
              </div>

              <div className="flex min-w-0 flex-wrap items-center gap-1">
                <DopesheetExpressionPresetsMenu property={property} onSelect={onApplyPreset} />
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className={cn(
                    'h-7 shrink-0 cursor-crosshair gap-1 whitespace-nowrap px-2 text-[10px] text-muted-foreground hover:text-sky-300',
                    pickingReference && 'bg-sky-500/10 text-sky-300',
                  )}
                  aria-label={t('expressions.editor.pickLabel', { property: propertyLabel })}
                  aria-pressed={pickingReference}
                  title={t('expressions.editor.pickHint')}
                  onPointerDown={(event) => {
                    event.preventDefault()
                    event.stopPropagation()
                    const selection = getSelection()
                    onReferencePointerDown(event, selection.selectionStart, selection.selectionEnd)
                  }}
                  onClick={(event) => {
                    event.stopPropagation()
                    const selection = getSelection()
                    onToggleReferencePicking(selection.selectionStart, selection.selectionEnd)
                  }}
                >
                  <PickWhipIcon className="h-3 w-3 shrink-0" />
                  {pickingReference ? t('expressions.editor.choosingProperty') : t('expressions.editor.pickProperty')}
                </Button>
                {pickingReference ? (
                  <span className="truncate text-[9px] text-sky-300" role="status">
                    {t('expressions.editor.pickStatus')}
                  </span>
                ) : null}
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-7 shrink-0 gap-1 whitespace-nowrap px-2 text-[10px] text-muted-foreground hover:text-sky-300"
                  onClick={() => setShowSyntaxGuide(true)}
                  aria-label={t('expressions.editor.openGuide')}
                >
                  <BookOpenText className="h-3 w-3 shrink-0" />
                  {t('expressions.editor.syntax')}
                </Button>
              </div>

              <div className="truncate rounded bg-background/60 px-2 py-1 font-mono text-[8px] text-muted-foreground">
                value · time · thisComp · effect("…")(1) · wiggle(f, a) · linear() · Math.sin()
              </div>
            </>
          )}
        </div>

        <div className="flex min-h-0 min-w-0 flex-col gap-1">
          <div className="relative min-h-0 flex-1 rounded bg-background">
          <DiagnosticHighlightLayer source={source} diagnostic={diagnostic} layerRef={highlightRef} />
          <textarea
            ref={textareaRef}
            data-testid="expression-editor-input"
            autoFocus
            autoComplete="off"
            data-bwignore="true"
            spellCheck={false}
            value={source}
            onChange={(event) =>
              onSourceChange(
                event.currentTarget.value,
                event.currentTarget.selectionStart,
                event.currentTarget.selectionEnd,
              )
            }
            onSelect={(event) =>
              onSelectionChange(
                event.currentTarget.selectionStart,
                event.currentTarget.selectionEnd,
              )
            }
            onScroll={(event) => {
              if (!highlightRef.current) return
              highlightRef.current.scrollTop = event.currentTarget.scrollTop
              highlightRef.current.scrollLeft = event.currentTarget.scrollLeft
            }}
            onKeyDown={(event) => {
              if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
                event.preventDefault()
                if (canApply) onApply()
              }
            }}
            className={cn(
              SOURCE_BOX_CLASS,
              'relative block h-full w-full resize-none bg-transparent text-foreground outline-none focus:border-sky-500/70',
              diagnostic?.kind === 'compile'
                ? 'border-red-500/60'
                : diagnostic?.kind === 'runtime'
                  ? 'border-amber-500/50'
                  : 'border-border',
            )}
            aria-label={t('expressions.editor.sourceLabel', { property: propertyLabel })}
            aria-invalid={diagnostic?.kind === 'compile'}
          />
          </div>
          {diagnostic ? (
            <div
              role="alert"
              data-testid="expression-diagnostic"
              data-kind={diagnostic.kind}
              className={cn(
                'flex min-w-0 items-baseline gap-1.5 rounded border px-2 py-1 text-[9px]',
                diagnostic.kind === 'compile'
                  ? 'border-red-500/40 bg-red-500/10 text-red-300'
                  : 'border-amber-500/40 bg-amber-500/10 text-amber-200',
              )}
            >
              <span className="flex-shrink-0 font-medium">
                {diagnostic.kind === 'compile'
                  ? t('expressions.diagnostic.compile')
                  : t('expressions.diagnostic.runtime')}
              </span>
              <span className="flex-shrink-0 font-mono opacity-80">
                {t('expressions.diagnostic.location', {
                  line: diagnostic.diagnostic.line,
                  column: diagnostic.diagnostic.column,
                })}
              </span>
              <span className="min-w-0 truncate" title={diagnostic.diagnostic.message}>
                {diagnostic.diagnostic.message}
              </span>
            </div>
          ) : (
            <div className="text-right text-[9px] text-muted-foreground" role="status">
              {checking ? t('expressions.editor.checking') : t('expressions.editor.applyHint')}
            </div>
          )}
        </div>
      </div>
    </section>
  )
}
