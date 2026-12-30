import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ClipInspectorTabExtension, ClipPropertySectionProps } from '@editor/host-bridge'
import { TooltipProvider } from '@/components/ui/tooltip'
import { normalizeEditorWorkspaceLayout } from '@/config/editor-workspaces'
import { setEditorExtensions } from '@/extensions'
import { useEditorStore } from '@/shared/state/editor'
import { selectInsertedLayer } from '@/shared/timeline/inserted-layer'
import { useSelectionStore } from '@/shared/state/selection'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { makeTimelineTextItem, makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import type { AudioItem, TimelineItem, VideoItem } from '@/types/timeline'
import { ClipPanel, computeClipTabActiveDots } from './index'
import {
  insertExtensionTabs,
  mapIconTabToStoreTab,
  mapStoreTabToIconTab,
  resolveActiveClipTab,
  resolveTimingTab,
  shouldSyncStoreTab,
  tabTestIdSuffix,
  toExtensionTabValue,
  visibleExtensionTabs,
} from './extension-tabs'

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

function StubIcon({ className }: { readonly className?: string }) {
  return <svg className={className} data-testid="stub-ext-icon" />
}

function StubSection({ items }: ClipPropertySectionProps) {
  return <div data-testid="stub-ext-section">count:{items.length}</div>
}

const makeAudioItem = (id: string): AudioItem => ({
  id,
  type: 'audio',
  trackId: 't-audio',
  from: 0,
  durationInFrames: 60,
  label: 'Track',
  src: '',
})

describe('clip inspector extension tabs & core Looks mount', () => {
  beforeEach(() => {
    setEditorExtensions({})
    useItemsStore.getState().setItems([])
    useItemsStore.getState().setTracks([])
    useKeyframesStore.getState().setKeyframes([])
    useSelectionStore.getState().clearSelection()
    useEditorStore.setState({ workspace: 'edit', clipInspectorTab: 'video' })
    useMediaLibraryStore.setState({ mediaById: {}, brokenMediaIds: [] })
  })

  afterEach(() => {
    setEditorExtensions({})
  })

  it('opens content for a new title and respects the inspector choice on reselection', () => {
    const title = makeTimelineTextItem()
    useItemsStore.getState().setItems([title])
    selectInsertedLayer(title)
    expect(useSelectionStore.getState().activeTrackId).toBe(title.trackId)
    const activeTab = () => renderToStaticMarkup(
      <TooltipProvider><ClipPanel /></TooltipProvider>,
    ).match(/<button(?=[^>]*aria-selected="true")[^>]*data-testid="clip-tab-([^"]+)"/)?.[1]
    expect(activeTab()).toBe('content')
    useSelectionStore.getState().clearSelection()
    useSelectionStore.getState().selectItems([title.id])
    expect(activeTab()).toBe('transform')
  })

  it('persists ext:<id> tab ids in workspace layout normalization and rejects empty ext:', () => {
    expect(
      normalizeEditorWorkspaceLayout({ clipInspectorTab: 'ext:custom' }, 'edit').clipInspectorTab,
    ).toBe('ext:custom')
    expect(
      normalizeEditorWorkspaceLayout({ clipInspectorTab: 'ext:' }, 'edit').clipInspectorTab,
    ).toBe('video')
    expect(mapStoreTabToIconTab('ext:custom')).toBe('ext:custom')
    expect(mapIconTabToStoreTab('ext:custom')).toBe('ext:custom')
    expect(tabTestIdSuffix('ext:custom')).toBe('custom')
    expect(tabTestIdSuffix('transform')).toBe('transform')
  })

  it('places extension tabs after vfx3d in every workspace and skips them for timingTab', () => {
    const extTab: ClipInspectorTabExtension = {
      id: 'camera',
      labelKey: 'custom.camera',
      icon: StubIcon,
      sections: [StubSection],
      isShown: () => true,
    }
    expect(
      insertExtensionTabs(['transform', 'effects', 'vfx3d', 'motion', 'audio'], [extTab]),
    ).toEqual(['transform', 'effects', 'vfx3d', 'ext:camera', 'motion', 'audio'])

    expect(
      insertExtensionTabs(['transform', 'motion', 'effects', 'vfx3d', 'audio'], [extTab]),
    ).toEqual(['transform', 'motion', 'effects', 'vfx3d', 'ext:camera', 'audio'])

    expect(resolveTimingTab([toExtensionTabValue('camera'), 'effects'])).toBe('effects')
    expect(resolveTimingTab([toExtensionTabValue('camera')])).toBeUndefined()
  })

  it('falls back to the first tab on unknown or unavailable ext: id without overwriting remembered choice', () => {
    const available = ['transform', 'effects', 'vfx3d'] as const
    expect(resolveActiveClipTab('ext:missing', available)).toBe('transform')
    expect(shouldSyncStoreTab('ext:missing', 'transform', 'ext:missing', available)).toBe(false)
    expect(shouldSyncStoreTab('ext:camera', 'transform', 'ext:camera', available)).toBe(false)
    expect(shouldSyncStoreTab('motion', 'audio', 'motion', ['audio'])).toBe(true)
  })

  it('filters visible extension tabs by clip selection and deduplicates by id', () => {
    const video = makeTimelineVideoItem({ id: 'v1', from: 0 })
    const audio = makeAudioItem('a1')
    const extTabs: ClipInspectorTabExtension[] = [
      {
        id: 'camera',
        labelKey: 'custom.camera',
        icon: StubIcon,
        sections: [StubSection],
        isShown: (items) => (items as TimelineItem[]).some((item) => item.type === 'video'),
      },
      {
        id: 'camera',
        labelKey: 'custom.duplicate',
        icon: StubIcon,
        sections: [StubSection],
        isShown: () => true,
      },
    ]
    expect(visibleExtensionTabs(extTabs, [video])).toHaveLength(1)
    expect(visibleExtensionTabs(extTabs, [audio])).toHaveLength(0)
  })

  it('moves stabilization dot off Transform and lights Effects dot when a clip has a look', () => {
    const stabilizedClip: VideoItem = {
      ...makeTimelineVideoItem({ id: 'v-stab', from: 0 }),
      stabilization: {
        enabled: true,
        method: 'Default',
        params: { smoothness: 0.5 },
        fov: 1,
        horizonLockPercent: 0,
        horizonLockRoll: 0,
        adaptiveZoomSeconds: 4,
      },
    }
    const stabDots = computeClipTabActiveDots({
      selectedItems: [stabilizedClip],
      audioPanelItems: [stabilizedClip],
      hasKeyframes: false,
    })
    expect(stabDots.transform).toBe(false)

    const lookedClip: VideoItem = {
      ...makeTimelineVideoItem({ id: 'v-look', from: 0 }),
      look: { id: 'cine-1', intensity: 1 },
    }
    const lookDots = computeClipTabActiveDots({
      selectedItems: [lookedClip],
      audioPanelItems: [lookedClip],
      hasKeyframes: false,
    })
    expect(lookDots.effects).toBe(true)
  })

  it('renders extension tab trigger, dot and content, and keeps core LooksSection mounted in Effects', () => {
    const video = makeTimelineVideoItem({ id: 'v-ext', from: 0 })
    useItemsStore.getState().setItems([video])
    useSelectionStore.getState().selectItems([video.id])

    // Standalone (zero extensions): Effects tab mounts core LooksSection
    useEditorStore.setState({ clipInspectorTab: 'effects' })
    const standaloneHtml = renderToStaticMarkup(<ClipPanel />)
    expect(standaloneHtml).toContain('data-testid="looks-section"')

    // With an extension tab registered and selected: renders clip-tab-<id>, dot, and section
    setEditorExtensions({
      clipInspectorTabs: [
        {
          id: 'camera',
          labelKey: 'custom.camera',
          icon: StubIcon,
          sections: [StubSection],
          isShown: (items) => (items as TimelineItem[]).some((item) => item.type === 'video'),
          isActive: () => true,
        },
      ],
    })
    useEditorStore.setState({ clipInspectorTab: 'ext:camera' })
    const extHtml = renderToStaticMarkup(<ClipPanel />)
    expect(extHtml).toContain('data-testid="clip-tab-camera"')
    expect(extHtml).toContain('data-testid="clip-tab-dot-camera"')
    expect(extHtml).toContain('data-testid="stub-ext-section"')
  })
})
