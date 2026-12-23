import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { SessionRefusalNotice } from './session-refusal-notice'
import { ProgramMonitorRefusalOverlay } from '@/features/preview/components/video-preview'

const REASON = 'the item `clip-b` is reversed, which v2 does not draw yet'

// `t` returns its key and options, so the assertions read what the notice asks to show.
vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, options?: Record<string, unknown>) => (options ? `${key} ${JSON.stringify(options)}` : key)
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

// Server rendering reads a zustand store's initial state, so the refusal and the items come from
// fixed state instead of the live stores.
const state = vi.hoisted(() => ({
  session: { sessionRefusal: null as string | null },
  items: { itemById: {} as Record<string, { label?: string }> },
}))
vi.mock('@/features/editor/deps/timeline-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/timeline-store')>()
  return {
    ...actual,
    useSessionStore: Object.assign(
      (selector: (value: typeof state.session) => unknown) => selector(state.session),
      { subscribe: () => () => {} },
    ),
    useItemsStore: (selector: (value: typeof state.items) => unknown) => selector(state.items),
  }
})
vi.mock('@/features/preview/deps/timeline-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/preview/deps/timeline-store')>()
  return {
    ...actual,
    useSessionStore: Object.assign(
      (selector: (value: typeof state.session) => unknown) => selector(state.session),
      { subscribe: () => () => {} },
    ),
    useItemsStore: (selector: (value: typeof state.items) => unknown) => selector(state.items),
  }
})

describe('SessionRefusalNotice', () => {
  it('shows nothing while the engine has not refused the project', () => {
    state.session.sessionRefusal = null
    expect(renderToStaticMarkup(<SessionRefusalNotice />)).toBe('')
  })

  it('names the reader\'s reason and the clip, what does not work, how to fix it, and offers to select the clip', () => {
    state.session.sessionRefusal = REASON
    state.items.itemById = { 'clip-b': { label: 'Clip B' } }
    const html = renderToStaticMarkup(<SessionRefusalNotice />)
    expect(html).toContain('data-testid="session-refusal-notice"')
    expect(html).toContain('role="alert"')
    expect(html).toContain('sessionRefusal.notice.title')
    expect(html).toContain('sessionRefusal.notice.reasonWithClip')
    expect(html).toContain('clip-b')
    expect(html).toContain('Clip B')
    expect(html).toContain('sessionRefusal.notice.unavailable')
    expect(html).toContain('sessionRefusal.notice.help')
    expect(html).toContain('sessionRefusal.notice.selectClip')
    expect(html).toContain('aria-label="sessionRefusal.notice.dismiss"')
  })

  it('shows the reason alone, with no select button, when the clip it names is gone', () => {
    state.session.sessionRefusal = REASON
    state.items.itemById = {}
    const html = renderToStaticMarkup(<SessionRefusalNotice />)
    expect(html).toContain('sessionRefusal.notice.reason ')
    expect(html).not.toContain('sessionRefusal.notice.selectClip')
  })
})

describe('ProgramMonitorRefusalOverlay (#9)', () => {
  it('shows nothing while the engine has not refused the project', () => {
    state.session.sessionRefusal = null
    expect(renderToStaticMarkup(<ProgramMonitorRefusalOverlay />)).toBe('')
  })

  it('displays the refusal title, reason, clip label, help text and select button inside the Program Monitor', () => {
    state.session.sessionRefusal = REASON
    state.items.itemById = { 'clip-b': { label: 'Clip B' } }
    const html = renderToStaticMarkup(<ProgramMonitorRefusalOverlay />)
    expect(html).toContain('data-testid="program-monitor-refusal"')
    expect(html).toContain('role="alert"')
    expect(html).toContain('sessionRefusal.notice.title')
    expect(html).toContain('sessionRefusal.notice.reasonWithClip')
    expect(html).toContain('clip-b')
    expect(html).toContain('Clip B')
    expect(html).toContain('sessionRefusal.notice.help')
    expect(html).toContain('sessionRefusal.notice.selectClip')
  })

  it('omits the select button when the named clip is no longer present', () => {
    state.session.sessionRefusal = REASON
    state.items.itemById = {}
    const html = renderToStaticMarkup(<ProgramMonitorRefusalOverlay />)
    expect(html).toContain('data-testid="program-monitor-refusal"')
    expect(html).toContain('sessionRefusal.notice.reason ')
    expect(html).not.toContain('sessionRefusal.notice.selectClip')
  })
})
