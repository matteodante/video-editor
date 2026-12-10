import { beforeEach, describe, expect, it } from 'vitest'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useItemsStore } from './items-store'
import { buildCanonicalProjectSnapshot, projectSessionJsonToStores } from './session-projection'
import { useSessionStore } from './session-store'

const COLOR_MANAGEMENT = {
  config: 'ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5',
  workingSpace: 'ACEScg',
  display: 'sRGB - Display',
  view: 'ACES 2.0 - SDR 100 nits (Rec.709)',
  hdrView: 'ACES 2.0 - HDR 1000 nits (P3 D65)',
}

describe('colour metadata in the snapshot a session opens from', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useCompositionNavigationStore.getState().resetToRoot()
    useItemsStore.getState().setTracks([])
    useItemsStore.getState().setItems([])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-color',
      name: 'Color',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    })
  })

  it('carries the working format and colour management a reopened project was saved with', () => {
    const bare = buildCanonicalProjectSnapshot()
    if (!bare) throw new Error('no snapshot')
    expect(bare.metadata.workingFormat).toBeUndefined()
    expect(bare.metadata.colorManagement).toBeUndefined()

    projectSessionJsonToStores(
      JSON.stringify({
        ...bare,
        metadata: { ...bare.metadata, workingFormat: 'float32', colorManagement: COLOR_MANAGEMENT },
      }),
    )
    const managed = buildCanonicalProjectSnapshot()
    expect(managed?.metadata.workingFormat).toBe('float32')
    expect(managed?.metadata.colorManagement).toEqual(COLOR_MANAGEMENT)
  })
})
