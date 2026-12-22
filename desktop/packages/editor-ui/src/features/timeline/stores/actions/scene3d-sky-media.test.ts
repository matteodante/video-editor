import { beforeEach, describe, expect, it, vi } from 'vitest'

const { dispatchCommand, root, comps } = vi.hoisted(() => ({
  dispatchCommand: vi.fn(async () => null),
  root: { rootScene3d: null as unknown },
  comps: { compositions: [] as unknown[] },
}))

vi.mock('../session-store', () => ({ useSessionStore: { getState: () => ({ dispatchCommand }) } }))
vi.mock('../timeline-settings-store', () => ({
  useTimelineSettingsStore: { getState: () => root },
}))
vi.mock('../compositions-store', () => ({ useCompositionsStore: { getState: () => comps } }))

import { findSkyScopesUsingMedia, resetSkiesUsingMedia } from './scene3d-sky-media'

describe('sky images of deleted media', () => {
  beforeEach(() => {
    dispatchCommand.mockClear()
    root.rootScene3d = { sky: { kind: 'image', mediaId: 'pano' } }
    comps.compositions = [
      { id: 'nested', scene3d: { sky: { kind: 'image', mediaId: 'pano' } } },
      { id: 'other', scene3d: { sky: { kind: 'image', mediaId: 'kept' } } },
      { id: 'solid', scene3d: { sky: { kind: 'solid', mediaId: 'pano' } } },
      { id: 'flat' },
    ]
  })

  it('finds the main timeline and the compositions that show the image', () => {
    expect(findSkyScopesUsingMedia(['pano'])).toEqual([null, 'nested'])
    expect(findSkyScopesUsingMedia(['unused'])).toEqual([])
  })

  it('resets only those skies and says whether anything changed', async () => {
    expect(await resetSkiesUsingMedia(['pano'])).toBe(true)
    const patch = { sky: { kind: 'solid', mediaId: '' } }
    expect(dispatchCommand.mock.calls.map((call) => (call as unknown[])[0])).toEqual([
      { op: 'setScene3dSettings', patch },
      { op: 'setScene3dSettings', composition_id: 'nested', patch },
    ])

    dispatchCommand.mockClear()
    expect(await resetSkiesUsingMedia(['unused'])).toBe(false)
    expect(dispatchCommand).not.toHaveBeenCalled()
  })
})
