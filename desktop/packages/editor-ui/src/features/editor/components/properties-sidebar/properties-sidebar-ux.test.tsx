import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { useSelectionStore } from '@/shared/state/selection'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { useEditorStore } from '@/shared/state/editor'
import { ColorPicker } from '@/shared/ui/property-controls'
import { PropertiesSidebar } from './index'

vi.mock('motion/react', () => ({
  motion: {
    div: ({ children, ...rest }: ComponentProps<'div'>) => <div {...rest}>{children}</div>,
  },
  useReducedMotion: () => true,
}))

vi.mock('@/shared/state/selection', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/shared/state/selection')>()
  const hook = Object.assign(
    (select: (s: ReturnType<typeof actual.useSelectionStore.getState>) => unknown) =>
      select(actual.useSelectionStore.getState()),
    actual.useSelectionStore,
  )
  return { ...actual, useSelectionStore: hook }
})

vi.mock('@/shared/state/editor', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/shared/state/editor')>()
  const hook = Object.assign(
    (select: (s: ReturnType<typeof actual.useEditorStore.getState>) => unknown) =>
      select(actual.useEditorStore.getState()),
    actual.useEditorStore,
  )
  return { ...actual, useEditorStore: hook }
})

vi.mock('@/features/editor/deps/projects', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/projects')>()
  const hook = Object.assign(
    (select: (s: ReturnType<typeof actual.useProjectStore.getState>) => unknown) =>
      select(actual.useProjectStore.getState()),
    actual.useProjectStore,
  )
  return { ...actual, useProjectStore: hook }
})

vi.mock('@/features/editor/deps/timeline-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/timeline-store')>()
  const markersHook = Object.assign(
    (select: (s: ReturnType<typeof actual.useMarkersStore.getState>) => unknown) =>
      select(actual.useMarkersStore.getState()),
    actual.useMarkersStore,
  )
  return { ...actual, useMarkersStore: markersHook }
})

vi.mock('@/features/editor/components/scene3d', () => ({
  SceneControls: () => null,
  useOpenScene3d: () => ({ hasScene: false }),
}))

vi.mock('./clip-panel', () => ({
  ClipPanel: () => <div data-testid="mock-clip-panel" />,
}))

vi.mock('./transition-panel', () => ({
  TransitionPanel: () => <div data-testid="mock-transition-panel" />,
}))

describe('PropertiesSidebar single-session markers and transition back navigation', () => {
  beforeEach(() => {
    useEditorStore.setState({ rightSidebarOpen: true, rightSidebarWidth: 296 })
    useSelectionStore.getState().clearSelection()
    useProjectStore.setState({
      currentProject: {
        id: 'proj-ux',
        name: 'UX Test',
        description: '',
        createdAt: 0,
        updatedAt: 0,
        duration: 4,
        metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
      },
    })
    useMarkersStore.getState().setMarkers([
      { id: 'mk-1', frame: 15, label: 'Ridge entry', color: 'oklch(0.65 0.20 250)' },
      { id: 'mk-2', frame: 60, label: 'Cut point', color: '#EF4444' },
    ])
  })

  afterEach(() => {
    useSelectionStore.getState().clearSelection()
    useMarkersStore.getState().setMarkers([])
    useProjectStore.setState({ currentProject: null })
  })

  it('keeps CanvasPanel visible and expands the marker editor inline with hex fallback for legacy oklch', () => {
    const idleHtml = renderToStaticMarkup(
      <TooltipProvider>
        <PropertiesSidebar />
      </TooltipProvider>,
    )
    expect(idleHtml).toContain('data-testid="project-background"')
    expect(idleHtml).not.toContain('data-testid="inline-marker-editor"')

    useSelectionStore.getState().selectMarker('mk-1')
    const activeHtml = renderToStaticMarkup(
      <TooltipProvider>
        <PropertiesSidebar />
      </TooltipProvider>,
    )
    expect(activeHtml).toContain('data-testid="project-background"')
    expect(activeHtml).toContain('data-testid="inline-marker-editor"')
    expect(activeHtml).toContain('data-testid="inline-marker-close"')
    expect(activeHtml).toContain('data-testid="inline-marker-delete"')
    expect(activeHtml).toContain('Ridge entry')
    expect(activeHtml).toContain('Cut point')
    expect(activeHtml).toContain('value="3B82F6"')
    expect(activeHtml).not.toContain('data-testid="properties-back-button"')
  })

  it('shows a Back button and Transition title in the header when a transition is selected', () => {
    useSelectionStore.getState().selectTransition('tr-1')
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <PropertiesSidebar />
      </TooltipProvider>,
    )
    expect(html).toContain('data-testid="properties-back-button"')
    expect(html).toContain('aria-label="Back"')
    expect(html).toContain('Transition')
    expect(html).not.toContain('data-testid="project-background"')
  })
})

describe('Marker selection and shared color controls', () => {
  it('distinguishes selecting the same marker again from clearing the selection', () => {
    const { selectMarker } = useSelectionStore.getState()
    const revision = () => useSelectionStore.getState().markerSelectionRevision
    const initial = revision()
    selectMarker('same')
    selectMarker('same')
    selectMarker(null)
    expect(revision()).toBe(initial + 2)
  })

  it('uses the canvas result per alpha mode and ignores unresolved and mixed colors', () => {
    const rgba = 'rgba(32, 64, 128, 0.5)'
    let style = ''
    const ctx = {
      set fillStyle(value: string) {
        if (value.startsWith('#') || value === 'transparent' || value === rgba) style = value
      },
      get fillStyle() { return style },
      clearRect: vi.fn(),
      fillRect: vi.fn(),
      getImageData: vi.fn(() => ({ data: style === 'transparent' ? [0, 0, 0, 0] : [32, 64, 128, 128] })),
    }
    const field = (color: string, allowAlpha = false, mixed = false) => renderToStaticMarkup(
      <ColorPicker color={color} allowAlpha={allowAlpha} mixed={mixed} onChange={vi.fn()} />,
    ).match(/<input[^>]*value="([^"]*)"/)?.[1]

    expect(field(rgba)).toBe('')
    vi.stubGlobal('CSS', { supports: () => true })
    vi.stubGlobal('document', { createElement: () => ({ getContext: () => ctx }) })
    try {
      expect(field(rgba, true)).toBe('20408080')
      expect(field(rgba)).toBe('204080')
      expect(field('transparent', true)).toBe('00000000')
      expect(field('transparent')).toBe('')
      expect(field('var(--accent)')).toBe('')
      expect(field('inherit')).toBe('')
      expect(field('currentColor')).toBe('')
      expect(field('')).toBe('')
      expect(field('#123456', true, true)).toBe('')
      expect(ctx.getImageData).toHaveBeenCalledTimes(4)
    } finally {
      vi.unstubAllGlobals()
    }
  })
})
