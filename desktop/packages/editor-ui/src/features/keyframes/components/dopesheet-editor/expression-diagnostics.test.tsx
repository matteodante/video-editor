import { createRef } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { ExpressionDiagnostic } from '@editor/host-bridge'
import { DopesheetExpressionDock, EXPRESSION_DOCK_HEIGHT } from './dopesheet-expression-dock'
import { DopesheetClassicPresentation } from './dopesheet-presentation'
import { DopesheetPropertyRowContent } from './dopesheet-row-renderers'
import itExpressions from '@/i18n/locales/partials/it/expressions.json'
import {
  formatExpressionValue,
  pickShownDiagnostic,
  sliceSourceAtDiagnostic,
  type ShownExpressionDiagnostic,
} from './expression-diagnostics'

// The assertions name translation keys and their values, so `t` echoes both.
vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, values?: Record<string, unknown>) =>
    values ? `${key}${JSON.stringify(values)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

const at = (start: number, end: number, line = 1, column = start + 1): ExpressionDiagnostic => ({
  message: 'Unexpected token',
  line,
  column,
  start,
  end,
})

describe('sliceSourceAtDiagnostic', () => {
  it('splits the source at the UTF-16 range', () => {
    expect(sliceSourceAtDiagnostic('value + )', at(8, 9))).toEqual({
      before: 'value + ',
      marked: ')',
      after: '',
    })
  })

  it('marks the character an empty range points at', () => {
    expect(sliceSourceAtDiagnostic('wiggle(2 30)', at(9, 9))).toEqual({
      before: 'wiggle(2 ',
      marked: '3',
      after: '0)',
    })
  })

  it('marks a whole astral character, not half of its surrogate pair', () => {
    const source = 'x = "😀" +'
    const start = source.indexOf('😀')
    expect(sliceSourceAtDiagnostic(source, at(start, start)).marked).toBe('😀')
  })

  it('leaves an empty mark at the end of the input and clamps ranges past it', () => {
    expect(sliceSourceAtDiagnostic('value +', at(7, 7))).toEqual({
      before: 'value +',
      marked: '',
      after: '',
    })
    expect(sliceSourceAtDiagnostic('abc', at(2, 99))).toEqual({ before: 'ab', marked: 'c', after: '' })
    expect(sliceSourceAtDiagnostic('abc', at(-4, 1))).toEqual({ before: '', marked: 'a', after: 'bc' })
  })
})

describe('formatExpressionValue', () => {
  it('formats every value shape the session reports', () => {
    expect(formatExpressionValue(undefined)).toBe('—')
    expect(formatExpressionValue(12.345)).toBe('12.35')
    expect(formatExpressionValue(Number.NaN)).toBe('—')
    expect(formatExpressionValue([1, 2])).toBe('[1.00, 2.00]')
    expect(formatExpressionValue([1, 0.5, 0, 1])).toBe('[1.00, 0.50, 0.00, 1.00]')
    expect(formatExpressionValue(true)).toBe('true')
    expect(formatExpressionValue('Title')).toBe('"Title"')
  })
})

describe('pickShownDiagnostic', () => {
  const runtime = at(0, 5)
  it('shows the draft syntax error before anything else', () => {
    const compile = at(3, 4)
    expect(
      pickShownDiagnostic({
        draftSource: 'abc(',
        storedSource: 'abc(',
        compileDiagnostic: compile,
        runtimeError: runtime,
      }),
    ).toEqual({ kind: 'compile', diagnostic: compile })
  })

  it('shows the runtime error only while the draft is the stored source', () => {
    const params = { storedSource: 'thisComp.layer("Gone").position', compileDiagnostic: null, runtimeError: runtime }
    expect(pickShownDiagnostic({ ...params, draftSource: params.storedSource })).toEqual({
      kind: 'runtime',
      diagnostic: runtime,
    })
    expect(pickShownDiagnostic({ ...params, draftSource: 'value' })).toBeNull()
  })
})

function renderDock(diagnostic: ShownExpressionDiagnostic | null, source: string, extra?: { checking?: boolean }) {
  return renderToStaticMarkup(
    <DopesheetExpressionDock
      property="opacity"
      propertyLabel="Opacity"
      source={source}
      enabled
      preExpressionDisplay="100.00"
      postExpressionDisplay="50.00"
      diagnostic={diagnostic}
      checking={extra?.checking ?? false}
      canApply={diagnostic?.kind !== 'compile' && !extra?.checking}
      hasStoredExpression
      pickingReference={false}
      rootRef={createRef<HTMLElement>()}
      textareaRef={createRef<HTMLTextAreaElement>()}
      onSourceChange={() => {}}
      onSelectionChange={() => {}}
      onToggleEnabled={() => {}}
      onApplyPreset={() => {}}
      onReferencePointerDown={() => {}}
      onToggleReferencePicking={() => {}}
      onRemove={() => {}}
      onCancel={() => {}}
      onApply={() => {}}
    />,
  )
}

describe('DopesheetExpressionDock diagnostics', () => {
  it('shows a syntax error with its line, column and marked range, and disables Apply', () => {
    const html = renderDock({ kind: 'compile', diagnostic: at(8, 9, 2, 1) }, 'value *\n);')
    expect(html).toContain('data-testid="expression-editor-input"')
    expect(html).toMatch(/data-testid="expression-diagnostic"[^>]*data-kind="compile"/)
    expect(html).toContain('expressions.diagnostic.compile')
    expect(html).toContain('expressions.diagnostic.location{&quot;line&quot;:2,&quot;column&quot;:1}')
    expect(html).toContain('Unexpected token')
    expect(html).toMatch(/data-testid="expression-diagnostic-range"[^>]*>\)<\/mark>/)
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*data-testid="expression-editor-apply"/)
  })

  it('shows the runtime error without blocking Apply', () => {
    const html = renderDock({ kind: 'runtime', diagnostic: at(0, 8) }, 'thisComp.layer("Gone")')
    expect(html).toMatch(/data-testid="expression-diagnostic"[^>]*data-kind="runtime"/)
    expect(html).toContain('expressions.diagnostic.runtime')
    expect(html).toMatch(/data-testid="expression-diagnostic-range"[^>]*>thisComp<\/mark>/)
    expect(html).not.toMatch(/<button[^>]*disabled=""[^>]*data-testid="expression-editor-apply"/)
  })

  it('shows no diagnostic once the draft compiles', () => {
    const html = renderDock(null, 'value * 2')
    expect(html).not.toContain('data-testid="expression-diagnostic"')
    expect(html).not.toContain('<mark')
    expect(html).toContain('expressions.editor.applyHint')
    expect(html).toContain('data-testid="expression-post-value">50.00')
  })

  it('holds Apply while the draft is being checked', () => {
    const html = renderDock(null, 'value * 2', { checking: true })
    expect(html).toContain('expressions.editor.checking')
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*data-testid="expression-editor-apply"/)
  })

  it('uses a non-clipping wrapping top row, uncramped presets menu and concise Italian labels (#7)', () => {
    const html = renderDock(null, 'value * 2')
    expect(EXPRESSION_DOCK_HEIGHT).toBeGreaterThanOrEqual(170)
    expect(html).toContain('data-testid="expression-dock-header"')
    expect(html).toMatch(/data-testid="expression-dock-header"[^>]*min-h-8[^>]*flex-wrap/)
    expect(html).not.toContain('max-w-32')
    expect(html).toContain('max-w-48')
    expect(itExpressions.expressions.editor.presets).toBe('Preset…')
    expect(itExpressions.expressions.editor.preValue).toBe('Pre-espressione')
    expect(itExpressions.expressions.editor.postValue).toBe('Post-espressione')
  })

  it('exposes the expression button and renders the expression dock in classic (non-Motion) timelines (#7)', () => {
    const rowHtml = renderToStaticMarkup(
      <DopesheetPropertyRowContent
        row={{
          property: 'opacity',
          keyframes: [],
          controls: {
            hasKeyframeAtCurrentFrame: false,
            currentKeyframes: [],
            prevKeyframe: null,
            nextKeyframe: null,
          },
        }}
        options={{ classic: true }}
        activateProperty={() => {}}
        axisConstraintByProperty={{}}
        autoKeyEnabledByProperty={{}}
        beginPropertyLink={() => {}}
        canClearRow={() => false}
        compoundPropertyRows={{}}
        compoundSecondaryProperties={{}}
        itemId="clip-1"
        disabled={false}
        formatPropertyValue={(_p, v) => String(v ?? 0)}
        graphVisibleProperties={new Set()}
        handleClearProperty={() => {}}
        handleRowAutoKeyToggle={() => {}}
        handleRowNavigate={() => {}}
        handleRowToggleKeyframe={() => {}}
        handleRowValueChange={() => {}}
        handleRowValueCommit={() => {}}
        handleValueScrubEnd={() => {}}
        handleValueScrubCancel={() => {}}
        handleValueScrubMove={() => {}}
        handleValueScrubStart={() => {}}
        isPropertyLocked={() => false}
        isCurrentFrameBlocked={false}
        onSetPropertyExpression={() => {}}
        openPropertyExpressionEditor={() => {}}
        propertyValues={{ opacity: 100 }}
        propertyExpressions={[]}
        propertyLabels={{}}
        resolvedPropertyLinks={[]}
        resolvedPropertyLinkSourceLabels={{}}
        removePropertyLink={() => {}}
        presentation="classic"
        selectedProperty={null}
        selectedCurveVisibleExternally={false}
        setAllRowsLocked={() => {}}
        setEditingValueProperty={() => {}}
        setValueDrafts={() => {}}
        showGraphPane={false}
        showSinglePropertyCurve={() => {}}
        singleCurveMode={false}
        skipNextBlurCommitPropertyRef={{ current: null }}
        spacious={false}
        t={((key: string) => key) as never}
        togglePropertyCurve={() => {}}
        toggleLockedProperty={() => {}}
        valueDraftAtFocusRef={{ current: {} }}
        valueDrafts={{}}
      />,
    )
    expect(rowHtml).toContain('data-testid="property-expression-button"')
    expect(rowHtml).toContain('data-property="opacity"')

    const classicHtml = renderToStaticMarkup(
      <DopesheetClassicPresentation
        pickWhipRootRef={createRef<HTMLDivElement>()}
        height={320}
        width={640}
        disabled={false}
        t={((key: string) => key) as never}
        keyframeCount={0}
        trimmedKeyframeCount={0}
        headerFrameInputs={{
          disabled: false,
          inputsEnabled: false,
          totalFrames: 60,
          globalFrame: null,
          localFrameInputValue: '0',
          globalFrameInputValue: '0',
          setLocalFrameInputValue: () => {},
          setGlobalFrameInputValue: () => {},
          skipNextHeaderFrameBlurRef: { current: null },
          commitLocalFrameInput: () => {},
          commitGlobalFrameInput: () => {},
          handleHeaderFrameInputKeyDown: () => {},
        }}
        viewportInteractionEnabled={false}
        handleWheel={() => {}}
        affectedFrameRangeOverlayElement={null}
        effectiveTimelineWidth={400}
        columnWidth={240}
        skimPlayheadOverlayElement={null}
        playheadOverlayElement={null}
        rulerHeaderElement={null}
        sheetBodyElement={null}
        expressionDockElement={<div data-testid="classic-expression-dock-slot" />}
        expressionReferenceDrag={null}
      />,
    )
    expect(classicHtml).toContain('data-testid="classic-expression-dock-slot"')
  })
})
