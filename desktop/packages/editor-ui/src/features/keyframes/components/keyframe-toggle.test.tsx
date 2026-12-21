import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('zustand', async (importOriginal) => {
  const actual = await importOriginal<typeof import('zustand')>()
  const wrapStore = (store: { getState: () => unknown }) => {
    const hook = (selector?: (state: unknown) => unknown) =>
      selector ? selector(store.getState()) : store.getState()
    return Object.assign(hook, store)
  }
  return {
    ...actual,
    create: ((initializer?: unknown) =>
      initializer === undefined
        ? (init: unknown) => wrapStore((actual.create as (fn: unknown) => { getState: () => unknown })(init))
        : wrapStore((actual.create as (fn: unknown) => { getState: () => unknown })(initializer))) as typeof actual.create,
  }
})

import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { EditorCommand, HostBridge, SessionBridge } from '@editor/host-bridge'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import {
  useItemsStore,
  useKeyframesStore,
  useTransitionsStore,
} from '@/features/keyframes/deps/timeline'
import { splitAllItemsAtFrame, splitItem } from '@/features/timeline/stores/actions/edit/split-actions'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { makeTimelineTrack, makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { KeyframeToggle } from './keyframe-toggle'

vi.mock('sonner', () => ({
  toast: { warning: vi.fn(), error: vi.fn(), success: vi.fn(), info: vi.fn() },
}))

let currentMockLanguage: 'en' | 'it' = 'en'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const labels: Record<'en' | 'it', Record<string, string>> = {
    en: {
      'timeline.keyframeEditor.addKeyframe': 'Add keyframe',
      'timeline.keyframeEditor.removeKeyframe': 'Remove keyframe',
      'timeline.keyframeEditor.playheadOutsideClipBounds': 'Playhead outside clip bounds',
    },
    it: {
      'timeline.keyframeEditor.addKeyframe': 'Aggiungi fotogramma chiave',
      'timeline.keyframeEditor.removeKeyframe': 'Rimuovi fotogramma chiave',
      'timeline.keyframeEditor.playheadOutsideClipBounds': 'Testina fuori dai limiti della clip',
    },
  }
  return {
    ...actual,
    useTranslation: () => ({
      t: (key: string, opts?: { defaultValue?: string }) =>
        labels[currentMockLanguage][key] ?? opts?.defaultValue ?? key,
      ready: true,
    }),
  }
})

type SplitCmd = Extract<EditorCommand, { op: 'splitItems' }>

function installSplitSessionBridge(initialItems: Array<Record<string, unknown>>) {
  let liveItems = initialItems.map((item) => ({ ...item }))
  let revision = 1
  const tracks = [{ id: 't1', name: 'V1', kind: 'video', order: 0, height: 60, locked: false, visible: true, muted: false, solo: false }]

  const bridge: Partial<SessionBridge> = {
    applyCommand: async (command) => {
      const cmd = (typeof command === 'string' ? JSON.parse(command) : command) as SplitCmd
      const next: Array<Record<string, unknown>> = []
      const affectedItemIds: string[] = []
      for (const item of liveItems) {
        const cut = cmd.cuts.find((c) => c.itemId === item.id)
        if (!cut) {
          next.push(item)
          continue
        }
        const from = Number(item.from)
        const duration = Number(item.durationInFrames)
        const leftDuration = cut.frame - from
        const rightDuration = duration - leftDuration
        const sourceStart = Number(item.sourceStart ?? 0)
        next.push({
          ...item,
          durationInFrames: leftDuration,
          sourceEnd: sourceStart + leftDuration,
        })
        next.push({
          ...item,
          id: cut.newItemId!,
          from: cut.frame,
          durationInFrames: rightDuration,
          sourceStart: sourceStart + leftDuration,
          sourceEnd: sourceStart + duration,
        })
        affectedItemIds.push(cut.itemId, cut.newItemId!)
      }
      liveItems = next
      revision += 1
      return {
        revision,
        command: 'splitItems',
        compositionId: null,
        changes: ['items'],
        affectedItemIds,
        affectedFrameRanges: [],
      }
    },
    projectJson: async () =>
      JSON.stringify({
        schemaVersion: '2.1',
        metadata: { width: 640, height: 360, fps: 30 },
        timeline: { tracks, items: liveItems, transitions: [], keyframes: [] },
      }),
    onDelta: () => () => {},
  }

  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
  g.window ??= {}
  g.window.editorHost = { ...(g.window.editorHost ?? {}), session: bridge as SessionBridge }
  useSessionStore.setState({
    sessionOpen: true,
    revision,
    sessionRefusal: null,
    lastCommittedDoc: null,
  })
}

function renderToggle(itemIds: string[]) {
  return renderToStaticMarkup(
    <TooltipProvider>
      <KeyframeToggle itemIds={itemIds} property="x" currentValue={0} />
    </TooltipProvider>,
  )
}

describe('KeyframeToggle post-split and playhead-bounds regression', () => {
  beforeEach(() => {
    currentMockLanguage = 'en'
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 't1', name: 'V1', order: 0 })])
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'v0',
        trackId: 't1',
        from: 0,
        durationInFrames: 60,
        mediaId: 'clip0',
        sourceStart: 0,
        sourceEnd: 60,
        sourceDuration: 90,
      }),
    ])
    useKeyframesStore.setState({ keyframes: [], keyframesByItemId: {} })
    useTransitionsStore.setState({ transitions: [] })
    useSelectionStore.getState().selectItems(['v0'])
    usePlaybackStore.setState({
      currentFrame: 24,
      currentFrameEpoch: 1,
      previewFrame: null,
      previewFrameEpoch: 0,
      frameUpdateEpoch: 1,
      previewItemId: null,
      isPlaying: false,
    })
  })

  afterEach(() => {
    vi.restoreAllMocks()
    useSessionStore.getState().resetSession()
  })

  it('recognises each selected clip’s own effect keyframe, including a repeated correction', () => {
    const ids = ['v0', 'v1']
    useItemsStore.getState().setItems(ids.map((id) => makeTimelineVideoItem({
      id,
      effects: [0, 1].map((n) => ({
        id: `${id}-w${n}`,
        enabled: true,
        effect: { type: 'gpu-effect', gpuEffectType: 'gpu-color-wheels', params: { exposure: n } },
      })),
    })))
    useKeyframesStore.getState().setKeyframes(ids.map((itemId) => ({
      itemId, animationVersion: 2,
      properties: [{
        property: `effect:gpu-color-wheels:${itemId}-w1:exposure` as const,
        keyframes: [{ id: `key-${itemId}`, frame: 24, value: 1, easing: 'linear' as const }],
      }],
    })))
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <KeyframeToggle itemIds={ids} property="effect:gpu-color-wheels:v0-w1:exposure" currentValue={1} />
      </TooltipProvider>,
    )
    expect(html).toContain('data-keyframe-state="active"')
  })

  it('keeps KeyframeToggle enabled immediately after splitting a clip at the playhead', async () => {
    installSplitSessionBridge([
      {
        id: 'v0',
        type: 'video',
        trackId: 't1',
        from: 0,
        durationInFrames: 60,
        mediaId: 'clip0',
        sourceStart: 0,
        sourceEnd: 60,
        sourceFps: 30,
        sourceDuration: 90,
        speed: 1,
      },
    ])

    const splitCount = await splitAllItemsAtFrame(24)
    expect(splitCount).toBe(1)

    const selected = useSelectionStore.getState().selectedItemIds
    expect(selected).toHaveLength(1)
    expect(selected[0]).not.toBe('v0')

    const rightHalf = useItemsStore.getState().itemById[selected[0]!]
    expect(rightHalf?.from).toBe(24)
    expect(rightHalf?.durationInFrames).toBe(36)

    const html = renderToggle(selected)
    expect(html).toContain('data-testid="keyframe-toggle"')
    expect(html).toContain('data-keyframe-property="x"')
    expect(html).toContain('data-keyframe-state="ready"')
    expect(html).not.toContain('disabled=""')
    expect(html).not.toContain('Playhead outside clip bounds')
  })

  it('selects the playhead-containing half on splitItem whether playhead is before or after the cut', async () => {
    installSplitSessionBridge([
      {
        id: 'v0',
        type: 'video',
        trackId: 't1',
        from: 0,
        durationInFrames: 60,
        mediaId: 'clip0',
        sourceStart: 0,
        sourceEnd: 60,
        sourceFps: 30,
        sourceDuration: 90,
        speed: 1,
      },
    ])

    usePlaybackStore.getState().setCurrentFrame(10)
    const split = await splitItem('v0', 40)
    expect(split).not.toBeNull()
    expect(useSelectionStore.getState().selectedItemIds).toEqual(['v0'])

    const html = renderToggle(useSelectionStore.getState().selectedItemIds)
    expect(html).toContain('data-keyframe-state="ready"')
    expect(html).not.toContain('disabled=""')
  })

  it('ignores stale out-of-bounds timeline hover previewFrame when playhead is inside clip bounds', () => {
    useItemsStore.getState().setItems([
      makeTimelineVideoItem({
        id: 'v0',
        trackId: 't1',
        from: 0,
        durationInFrames: 24,
        mediaId: 'clip0',
        sourceStart: 0,
        sourceEnd: 24,
        sourceDuration: 90,
      }),
    ])
    usePlaybackStore.getState().setCurrentFrame(5)
    usePlaybackStore.getState().setPreviewFrame(119, 'v1')

    const html = renderToggle(['v0'])
    expect(html).toContain('data-keyframe-state="ready"')
    expect(html).not.toContain('disabled=""')
    expect(html).not.toContain('Playhead outside clip bounds')
  })

  it('exposes language-neutral data-testid and state attributes under non-English locales', () => {
    currentMockLanguage = 'it'
    usePlaybackStore.getState().setCurrentFrame(5)

    const html = renderToggle(['v0'])
    expect(html).toContain('data-testid="keyframe-toggle"')
    expect(html).toContain('data-keyframe-property="x"')
    expect(html).toContain('data-keyframe-state="ready"')
    expect(html).toContain('aria-label="Aggiungi fotogramma chiave"')
    expect(html).not.toContain('disabled=""')
  })
})
