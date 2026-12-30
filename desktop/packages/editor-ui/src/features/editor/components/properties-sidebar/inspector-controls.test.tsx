import type { ComponentProps, ReactElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ColorPicker } from '@/shared/ui/property-controls'
import { ExpressionControlsInspector } from '@/features/keyframes/components/expression-controls/expression-controls-inspector'
import { EasingCurveEditor } from '@/features/keyframes/components/dopesheet-editor/easing-curve-editor'
import { CompositionControlsAuthoringSection } from './canvas-panel/composition-controls-authoring-section'
import { CompositionControlsSection } from './clip-panel/composition-controls-section'
import { TransitionPanel } from './transition-panel'

// Carry state across two server renders so blur sees the draft captured before Escape.
const harness = vi.hoisted(() => ({
  states: [] as unknown[],
  next: 0,
  inputs: [] as Array<ComponentProps<'input'> & { 'data-testid'?: string }>,
  colors: [] as Array<ComponentProps<typeof ColorPicker>>,
  rename: vi.fn(),
  override: vi.fn(),
  command: vi.fn().mockResolvedValue(null),
  transition: vi.fn(),
}))
vi.mock('react', async (importOriginal) => ({
  ...await importOriginal<typeof import('react')>(),
  useState(initial: unknown) {
    const i = harness.next++
    if (!(i in harness.states)) harness.states[i] = typeof initial === 'function' ? initial() : initial
    return [harness.states[i], (value: unknown) => {
      harness.states[i] = typeof value === 'function' ? value(harness.states[i]) : value
    }]
  },
}))
vi.mock('@/components/ui/input', () => ({
  Input: (props: ComponentProps<'input'>) => {
    harness.inputs.push(props)
    return <input {...props} />
  },
}))
vi.mock('./components', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./components')>()
  return { ...actual, ColorPicker: (props: ComponentProps<typeof ColorPicker>) => {
    harness.colors.push(props)
    return <actual.ColorPicker {...props} />
  } }
})
vi.mock('@/shared/state/selection', () => ({
  useSelectionStore: (select: (state: unknown) => unknown) => select({ selectedTransitionId: 'cut' }),
}))
vi.mock('@/features/editor/deps/timeline-store', () => {
  const controls = [
    { id: 'fg', name: 'Tint', property: 'text.color', kind: 'color', defaultValue: '#112233' },
    { id: 'txt', name: 'Title', property: 'text.text', kind: 'text', defaultValue: 'Original' },
    { id: 'xyz', name: 'Point', property: 'control:point3d:xyz', kind: 'point3d', defaultValue: [1, 2, 3] },
  ].map((control) => ({ ...control, targetItemId: 'layer' }))
  const composition = { editorKind: 'composite-2d', items: [], compositionControls: { controls } }
  const transitions = [{
    id: 'cut', type: 'crossfade', presentation: 'dipToColorDissolve', durationInFrames: 30, timing: 'linear',
  }]
  const store = (select: (state: unknown) => unknown) => select({
    compositionById: { comp: composition }, items: [], keyframes: [], activeCompositionId: 'comp',
    transitions, fps: 30,
  })
  return {
    useCompositionNavigationStore: store, useCompositionsStore: store, useItemsStore: store,
    useKeyframesStore: store, useTimelineSettingsStore: store, useTransitionsStore: store,
    updateTransition: harness.transition, renameCompositionControl: harness.rename,
    setCompositionControlOverride: harness.override,
  }
})
vi.mock('@/features/keyframes/deps/timeline', () => {
  const controls = [
    { id: 'fg', name: 'Tint', kind: 'color', value: [1, 0, 0, 1] },
    { id: 'xyz', name: 'Point', kind: 'point3d', value: [1, 2, 3] },
    { id: 'slider', name: 'Mix', kind: 'slider', value: 5 },
  ]
  const store = (select: (state: unknown) => unknown) => select({
    activeCompositionId: null, keyframesByItemId: { layer: { controls } }, items: [],
  })
  return {
    useCompositionNavigationStore: store, useItemsStore: store, useKeyframesStore: store,
    useSessionStore: { getState: () => ({ dispatchCommand: harness.command }) },
    useTimelineSettingsStore: { getState: () => ({ markDirty: vi.fn() }) },
  }
})

const layer = {
  id: 'layer', type: 'composition', compositionId: 'comp', compositionWidth: 1920, compositionHeight: 1080,
  trackId: 'track', from: 0, durationInFrames: 60, label: 'Layer',
} as const

function render(element: ReactElement) {
  harness.next = 0
  harness.inputs.length = 0
  harness.colors.length = 0
  return renderToStaticMarkup(<TooltipProvider>{element}</TooltipProvider>)
}

function edit(element: ReactElement, id: string | undefined, key: 'Enter' | 'Escape') {
  const field = () => harness.inputs.find((input) => input['data-testid'] === id)!
  render(element)
  field().onChange!({ target: { value: '0.73' } } as React.ChangeEvent<HTMLInputElement>)
  render(element)
  const input = field()
  expect(input.value).toBe('0.73')
  const blur = vi.fn(() => input.onBlur!({} as React.FocusEvent<HTMLInputElement>))
  input.onKeyDown!({
    key, currentTarget: { blur }, preventDefault: vi.fn(), stopPropagation: vi.fn(),
  } as unknown as React.KeyboardEvent<HTMLInputElement>)
  expect(blur).toHaveBeenCalledOnce()
}

beforeEach(() => {
  vi.clearAllMocks()
  harness.states.length = 0
})

describe('Inspector field ownership', () => {
  it('renders one label for composition color and compact point axes', () => {
    const html = render(<CompositionControlsSection items={[layer]} />)
    expect(html.match(/>Tint<\/span>/g)).toHaveLength(1)
    expect(html).toContain('aria-label="Tint"')
    expect(html).toContain('aria-label="Point Z"')
  })

  it('renders a single value row per expression and puts full labels on interactive controls', () => {
    const html = render(<ExpressionControlsInspector items={[layer]} />)
    expect(html.match(/>Value<\/span>/g)).toHaveLength(3)
    for (const label of ['Tint value', 'Point value Z', 'Mix value']) {
      expect(html).toContain(`aria-label="${label}"`)
      expect(html).not.toContain(`>${label}</span>`)
    }
    expect(html).toContain('>Z</span>')
  })

  it('sends a single transition update when the user confirms a color', () => {
    render(<TransitionPanel />)
    const picker = harness.colors[0]!
    expect(picker.ariaLabel).toBe('Color color')
    expect(picker.onLiveChange).toBeUndefined()
    picker.onChange('#00ff00')
    expect(harness.transition).toHaveBeenCalledOnce()
    expect(harness.transition).toHaveBeenCalledWith('cut', { properties: { color: [0, 1, 0] } })
  })

  it.each([
    [<CompositionControlsSection items={[layer]} />, 'composition-control-input-txt', harness.override],
    [<CompositionControlsAuthoringSection />, 'composition-control-name-fg', harness.rename],
    [<ExpressionControlsInspector items={[layer]} />, 'expression-control-name', harness.command],
  ] as const)('cancels the draft of %s on Escape', (element, id, commit) => {
    edit(element, id, 'Escape')
    expect(commit).not.toHaveBeenCalled()
  })

  it.each(['Escape', 'Enter'] as const)('handles %s through one easing field blur', (key) => {
    const commit = vi.fn()
    edit(<EasingCurveEditor easing="cubic-bezier" config={undefined}
      onChangeBezier={commit} onChangeSpring={vi.fn()} />, undefined, key)
    expect(commit).toHaveBeenCalledTimes(key === 'Escape' ? 0 : 1)
    if (key === 'Enter') expect(commit).toHaveBeenCalledWith(expect.objectContaining({ x1: 0.73 }), true)
  })
})
