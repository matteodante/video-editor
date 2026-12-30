import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, expect, it, vi } from 'vitest'
import { ProjectList } from './project-list'

const fixture = vi.hoisted(() => ({
  setSearchQuery: vi.fn(),
  clearFilters: vi.fn(),
  effects: [] as Array<() => void | (() => void)>,
  search: (_event: { target: { value: string } }) => {},
  reset: () => {},
}))
vi.mock('react', async (importOriginal) => ({
  ...await importOriginal<typeof import('react')>(),
  useEffect: (effect: () => void) => { fixture.effects.push(effect) },
}))
vi.mock('react-i18next')
vi.mock('./project-card', () => ({ ProjectCard: () => null }))
vi.mock('../hooks/use-project-actions', () => ({
  useDeleteProject: () => vi.fn(),
  useProjectFilters: () => fixture,
}))
vi.mock('../hooks/use-project-selectors', () => ({
  useProjects: () => [{ id: 'one', metadata: { width: 1280, height: 720, fps: 30 } }],
  useFilteredProjects: () => [{ id: 'one' }],
  useSortField: () => 'name',
  useSortDirection: () => 'asc',
  useFilterResolution: () => undefined,
  useFilterFps: () => undefined,
  useHasActiveFilters: () => true,
}))
vi.mock('@/components/ui/input', () => ({
  Input: ({ onChange }: { onChange: typeof fixture.search }) => { fixture.search = onChange; return null },
}))
vi.mock('@/components/ui/button', () => ({
  Button: ({ onClick, size }: { onClick: () => void; size: string }) => {
    if (size === 'sm') fixture.reset = onClick
    return null
  },
}))

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.clearAllMocks()
})

function mount() {
  fixture.effects.length = 0
  renderToStaticMarkup(<ProjectList />)
  const target = new EventTarget()
  const querySelector = vi.fn()
  vi.stubGlobal('window', target)
  vi.stubGlobal('document', Object.assign(new EventTarget(), { querySelector }))
  const cleanup = fixture.effects.slice(0, 4).map((effect) => effect())
  return { target, querySelector, unmount: () => cleanup.forEach((fn) => fn?.()) }
}

it('cancels stale searches when typing, clearing filters or unmounting', () => {
  vi.useFakeTimers()
  const { unmount } = mount()
  const type = (value: string) => fixture.search({ target: { value } })
  type('one')
  type('two')
  vi.advanceTimersByTime(300)
  expect(fixture.setSearchQuery).toHaveBeenCalledExactlyOnceWith('two')
  type('three')
  fixture.reset()
  vi.advanceTimersByTime(300)
  expect(fixture.clearFilters).toHaveBeenCalledOnce()
  type('four')
  unmount()
  vi.advanceTimersByTime(300)
  expect(fixture.setSearchQuery).toHaveBeenCalledTimes(1)
})

it('leaves selection shortcuts to a modal while it is open', () => {
  const { target, querySelector, unmount } = mount()
  const shortcut = () => target.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), {
    key: 'a', metaKey: true,
  }))
  querySelector.mockReturnValue({})
  expect(shortcut()).toBe(true)
  querySelector.mockReturnValue(null)
  expect(shortcut()).toBe(false)
  unmount()
})
