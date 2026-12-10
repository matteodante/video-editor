import type { ReactNode } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { HdrViewToggle, subscribeDisplayHeadroom } from './hdr-view-toggle'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

const capabilities = { pq: false, hlg: false }
vi.mock('../deps/settings', () => ({ useHdrCapabilities: () => capabilities }))

// Server rendering reads a zustand store's initial state, so the toggle reads the live playback
// state instead, and a click goes through the real store.
vi.mock('@/shared/state/playback', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/shared/state/playback')>()
  const store = actual.usePlaybackStore
  return {
    ...actual,
    usePlaybackStore: <T,>(selector: (state: ReturnType<typeof store.getState>) => T) =>
      selector(store.getState()),
  }
})

const clicks: Array<() => void> = []
vi.mock('@/components/ui/button', () => ({
  Button: ({
    children,
    onClick,
    variant: _variant,
    size: _size,
    ...rest
  }: {
    children?: ReactNode
    onClick: () => void
    variant?: string
    size?: string
  }) => {
    clicks.push(onClick)
    return <button {...rest}>{children}</button>
  },
}))

const realStore = (await vi.importActual<typeof import('@/shared/state/playback')>('@/shared/state/playback'))
  .usePlaybackStore

function displayWithHeadroom(matches: boolean) {
  const query = Object.assign(new EventTarget(), { matches })
  const matchMedia = vi.fn(() => query)
  vi.stubGlobal('window', { matchMedia })
  return { query, matchMedia }
}

function render(): string {
  clicks.length = 0
  return renderToStaticMarkup(<HdrViewToggle />)
}

describe('HdrViewToggle', () => {
  beforeEach(() => {
    capabilities.pq = true
    capabilities.hlg = false
    realStore.setState({ hdrView: false })
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it("is absent while the project's config has no Rec.2100 PQ display", () => {
    displayWithHeadroom(true)
    capabilities.pq = false
    capabilities.hlg = true

    expect(render()).toBe('')
  })

  it('offers the HDR view, and each click flips the viewer between the views', () => {
    displayWithHeadroom(true)

    let html = render()
    expect(html).toContain('data-testid="hdr-view-toggle"')
    expect(html).toContain('aria-pressed="false"')
    expect(html).toContain('aria-label="colorManagement.viewer.showHdr"')
    expect(html).toContain('>colorManagement.viewer.hdr</span>')

    clicks[0]!()
    expect(realStore.getState().hdrView).toBe(true)
    html = render()
    expect(html).toContain('aria-pressed="true"')
    expect(html).toContain('aria-label="colorManagement.viewer.showSdr"')

    clicks[0]!()
    expect(realStore.getState().hdrView).toBe(false)
    expect(render()).toContain('aria-pressed="false"')
  })

  it('warns in amber, and stays usable, when the HDR view is on a display without HDR headroom', () => {
    const { matchMedia } = displayWithHeadroom(false)
    realStore.setState({ hdrView: true })

    const html = render()
    expect(matchMedia).toHaveBeenCalledWith('(dynamic-range: high)')
    expect(html).toContain('data-headroom="none"')
    expect(html).toContain('data-tooltip="colorManagement.viewer.noHeadroom"')
    expect(html).toContain('text-amber-400')
    expect(html).not.toContain('disabled')

    clicks[0]!()
    expect(realStore.getState().hdrView).toBe(false)
  })

  it('shows the plain HDR state on a display with HDR headroom', () => {
    displayWithHeadroom(true)
    realStore.setState({ hdrView: true })

    const html = render()
    expect(html).toContain('data-headroom="high"')
    expect(html).toContain('data-tooltip="colorManagement.viewer.showSdr"')
    expect(html).not.toContain('text-amber-400')
  })

  it('reports the display without HDR headroom while the SDR view is on, with no warning', () => {
    displayWithHeadroom(false)

    const html = render()
    expect(html).toContain('data-headroom="none"')
    expect(html).toContain('data-tooltip="colorManagement.viewer.showHdr"')
    expect(html).not.toContain('text-amber-400')
  })
})

describe('subscribeDisplayHeadroom', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('calls back when the display gains or loses HDR headroom, until unsubscribed', () => {
    const { query } = displayWithHeadroom(false)
    const onChange = vi.fn()

    const unsubscribe = subscribeDisplayHeadroom(onChange)
    query.dispatchEvent(new Event('change'))
    expect(onChange).toHaveBeenCalledTimes(1)

    unsubscribe()
    query.dispatchEvent(new Event('change'))
    expect(onChange).toHaveBeenCalledTimes(1)
  })
})
