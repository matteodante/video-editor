import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import type { HostBridge, SessionBridge, StreamInfo } from '@editor/host-bridge'
import { usePropertyValueEditing } from '@/features/keyframes/components/dopesheet-editor/use-property-value-editing'
import { PropertyRowCompoundInput } from '@/features/keyframes/components/dopesheet-editor/property-row-controls'
import { createMotionSelectionRetimeCommands } from '@/features/editor/components/compose-workspace/motion-selection-retime'
import { previewMotionDopesheetPropertyValue } from '@/features/editor/components/compose-workspace/motion-dopesheet-value-preview'
import {
  createPreviewOpenSession,
  type OpenedPreviewState,
  type PreviewBox,
} from '@/features/preview/components/video-preview'
import { useSessionStore, ROOT_HISTORY_CONTEXT, type SessionTransactionHandle } from './session-store'
import { projectSessionJsonToStores, type CanonicalProjectDoc } from './session-projection'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore } from './compositions-store'
import { useItemsStore } from './items-store'
import { useKeyframesStore } from './keyframes-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useEditorStore } from '@/shared/state/editor'
import { editInOneStep } from '@/features/editor/components/masks/edit-in-one-step'
import {
  beginMotionModifierEdit,
  cancelMotionModifierEdit,
} from './actions/motion-modifier-actions'
import { transaction } from '@/studio/sdk/transaction'
import { createHistoryApi } from '@/studio/sdk/namespaces/history'
import type { TimelineItem } from '@/types/timeline'

function makeBaseDoc(overrides?: {
  items?: TimelineItem[]
  compositions?: Array<Record<string, unknown>>
  keyframes?: Array<Record<string, unknown>>
}): CanonicalProjectDoc {
  return {
    schemaVersion: '2.1',
    id: 'proj-1',
    name: 'Test',
    metadata: { width: 1080, height: 1920, fps: 30, backgroundColor: '#000000' },
    timeline: {
      tracks: [
        {
          id: 't1',
          name: 'V1',
          kind: 'video',
          order: 0,
          visible: true,
          muted: false,
          solo: false,
          volume: 0,
          height: 64,
          locked: false,
          syncLock: true,
          items: [],
        },
      ],
      items: overrides?.items ?? [],
      transitions: [],
      keyframes: (overrides?.keyframes ?? []) as unknown as CanonicalProjectDoc['timeline']['keyframes'],
      compositions: (overrides?.compositions ?? []) as unknown as CanonicalProjectDoc['timeline']['compositions'],
    },
  } as unknown as CanonicalProjectDoc
}

function captureHook<T>(useHook: () => T): T {
  let captured!: T
  function Harness() {
    captured = useHook()
    return null
  }
  renderToStaticMarkup(createElement(Harness))
  return captured
}

function resetAllStores() {
  useSessionStore.getState().resetSession()
  useCompositionNavigationStore.getState().resetToRoot()
  useCompositionsStore.getState().setCompositions([])
  useItemsStore.getState().setItems([])
  useItemsStore.getState().setTracks([
    {
      id: 't1',
      name: 'V1',
      kind: 'video',
      order: 0,
      visible: true,
      muted: false,
      solo: false,
      volume: 0,
      height: 64,
      locked: false,
      syncLock: true,
      items: [],
    },
  ])
  useKeyframesStore.getState().setKeyframes([])
  useProjectStore.setState({
    currentProject: {
      id: 'proj-1',
      name: 'Test',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 100,
      metadata: { width: 1080, height: 1920, fps: 30, backgroundColor: '#000000' },
    },
    projects: [],
  })
}

describe('P0 regressions from Windows live session (keyframes, transactionDepth, undo, black preview)', () => {
  const prevWindow = globalThis.window

  beforeEach(() => {
    if (typeof globalThis.window === 'undefined') {
      ;(globalThis as unknown as { window: Record<string, unknown> }).window = {}
    }
    resetAllStores()
  })

  afterEach(() => {
    resetAllStores()
    if (prevWindow === undefined) {
      delete (globalThis as unknown as { window?: unknown }).window
    } else {
      ;(globalThis as unknown as { window: typeof prevWindow }).window = prevWindow
    }
  })

  it('Bug 1A: scalar property scrub without onPropertyValuePreview must not leak transactionDepth or swallow commit', () => {
    const committed: Array<{ property: string; value: number }> = []
    let tx: SessionTransactionHandle | null = null
    const api = captureHook(() =>
      usePropertyValueEditing({
        propertyColumnProperties: ['opacity'],
        propertyValues: { opacity: 1 },
        formatPropertyValue: (_p, v) => String(v ?? 1),
        isPropertyLocked: () => false,
        activateProperty: () => {},
        onPropertyValueCommit: (property, value) => {
          expect(useSessionStore.getState().transactionDepth).toBe(0)
          committed.push({ property, value })
        },
        onDragStart: () => {
          tx = useSessionStore.getState().openTransaction('test-1a')
        },
        onDragEnd: () => {
          tx?.commit({ type: 'MOVE_KEYFRAME_GRAPH', payload: {} })
          tx = null
        },
        onDragCancel: () => {
          tx?.rollback()
          tx = null
        },
      }),
    )

    const fakeTarget = { setPointerCapture: vi.fn() }
    const makeEvt = (clientX: number) =>
      ({
        button: 0,
        pointerId: 1,
        clientX,
        shiftKey: false,
        altKey: false,
        currentTarget: fakeTarget,
        preventDefault: vi.fn(),
      }) as unknown as React.PointerEvent<HTMLInputElement>

    api.handleValueScrubStart(makeEvt(100), 'opacity')
    api.handleValueScrubMove(makeEvt(130), 'opacity')
    api.handleValueScrubEnd(makeEvt(130), 'opacity')

    expect(useSessionStore.getState().transactionDepth).toBe(0)
    expect(committed).toHaveLength(1)
    expect(committed[0]!.property).toBe('opacity')
  })

  it('Bug 1B: PropertyRowCompoundInput (Anchor) without onPropertyValuePreview must not leak transactionDepth', () => {
    const committed: Array<{ axis: string; value: number }> = []
    let tx: SessionTransactionHandle | null = null
    const el = PropertyRowCompoundInput({
      property: 'anchorX',
      compoundRow: {
        label: 'Anchor',
        value: { x: 0, y: 0 },
        unit: 'px',
        showAxisLabels: true,
        onCommit: (axis, value) => {
          expect(useSessionStore.getState().transactionDepth).toBe(0)
          committed.push({ axis, value })
          return true
        },
      },
      compoundSecondaryProperties: { anchorX: 'anchorY' },
      spacious: false,
      disabled: false,
      rowLocked: false,
      hasPropertyLink: false,
      hasKeyframeAtCurrentFrame: false,
      isCurrentFrameBlocked: false,
      autoKeyEnabled: true,
      activateProperty: () => {},
      onDragStart: () => {
        tx = useSessionStore.getState().openTransaction('test-1b')
      },
      onDragEnd: () => {
        tx?.commit({ type: 'MOVE_KEYFRAME_GRAPH', payload: {} })
        tx = null
      },
      onDragCancel: () => {
        tx?.rollback()
        tx = null
      },
    })

    const cfg = (
      el.props as {
        config: {
          onScrubStart?: (axis: 'x' | 'y') => void
          onScrubEnd?: (axis: 'x' | 'y', value: number) => void
          onCommit: (axis: 'x' | 'y', value: number, options: { allowCreate: boolean }) => boolean | void
        }
      }
    ).config

    cfg.onScrubStart?.('x')
    if (cfg.onScrubEnd) {
      cfg.onScrubEnd('x', 24)
    } else {
      cfg.onCommit('x', 24, { allowCreate: true })
    }

    expect(useSessionStore.getState().transactionDepth).toBe(0)
    expect(committed).toHaveLength(1)
  })

  it('Bug 2A: createMotionSelectionRetimeCommands double-begin must not leak transactionDepth', () => {
    const dragRef = { current: null }
    const rafRef = { current: null }
    const pendingRef = { current: null }
    const fakeRuler = { getBoundingClientRect: () => ({ width: 200 }) } as unknown as HTMLDivElement
    const handlers = createMotionSelectionRetimeCommands({
      state: {
        dragRef,
        animationFrameRef: rafRef,
        pendingFrameRef: pendingRef,
      },
      deps: {
        durationInFrames: 100,
        visibleFrameRange: 100,
        selection: {
          entries: [],
          spansMultipleItems: false,
          minDeltaFrames: 0,
          maxDeltaFrames: 70,
        },
        selectionTimeRange: { startFrame: 0, endFrame: 30, keyframeCount: 2, itemCount: 1 },
        itemById: {},
        getRuler: () => fakeRuler,
        getScrollArea: () => null,
        getRangeElement: () => null,
        getTimeViewport: () => ({ startFrame: 0, endFrame: 100 }),
      },
    })

    const makeEvt = (pointerId: number) =>
      ({
        pointerId,
        clientX: 50,
        preventDefault: vi.fn(),
        stopPropagation: vi.fn(),
        currentTarget: { setPointerCapture: vi.fn() },
      }) as unknown as React.PointerEvent<HTMLButtonElement>

    handlers.begin(makeEvt(1), 'end')
    handlers.begin(makeEvt(2), 'end')
    handlers.cancel(makeEvt(2))

    expect(useSessionStore.getState().transactionDepth).toBe(0)
  })

  it('Bug 2B: nested SDK transaction() must not leak transactionDepth', () => {
    transaction('OUTER', () => {
      transaction('INNER', () => 42)
    })
    expect(useSessionStore.getState().transactionDepth).toBe(0)
  })

  it('Bug 3A: undo() while transactionDepth > 0 must not mutate Rust or desync UI', async () => {
    const bridgeUndo = vi.fn(async () => ({
      revision: 2,
      command: 'undo',
      compositionId: null,
      changes: [],
      affectedItemIds: [],
      affectedFrameRanges: [],
    }))
    const doc = makeBaseDoc()
    const mockSession: SessionBridge = {
      openWithJournal: vi.fn(),
      applyCommand: vi.fn(async () => ({
        revision: 2,
        command: 'batch',
        compositionId: null,
        changes: [],
        affectedItemIds: [],
        affectedFrameRanges: [],
      })),
      undo: bridgeUndo,
      redo: vi.fn(),
      revision: vi.fn(async () => 2),
      projectJson: vi.fn(async () => JSON.stringify(doc)),
      snapshot: vi.fn(async () => ({
        revision: 2,
        projectJson: JSON.stringify(doc),
        undoDepth: 1,
        redoDepth: 0,
      })),
      saveProject: vi.fn(),
      checkJournal: vi.fn(),
      recoverJournal: vi.fn(),
      discardJournal: vi.fn(),
      onDelta: () => () => {},
    }
    ;(window as unknown as { editorHost?: unknown }).editorHost = { session: mockSession }

    useSessionStore.getState().markSessionOpened(doc, 2)
    useSessionStore.setState({
      undoEntries: [{ command: { type: 'ADD_ITEMS', payload: {} }, timestamp: 1 }],
      undoDepth: 1,
      canUndo: true,
    })

    const tx = useSessionStore.getState().openTransaction('test-3a')
    await useSessionStore.getState().undo()

    expect(bridgeUndo).not.toHaveBeenCalled()
    expect(useSessionStore.getState().undoDepth).toBe(1)
    tx.cancel()
  })

  it('Bug 3B: emptyStack from Rust undo() reconciles undoDepth cleanly without unhandled rejection', async () => {
    const doc = makeBaseDoc()
    const mockSession: SessionBridge = {
      openWithJournal: vi.fn(),
      applyCommand: vi.fn(),
      undo: vi.fn(async () => {
        throw new Error('EngineRefusalError: nothing to undo or redo ({"error":"emptyStack"})')
      }),
      redo: vi.fn(),
      revision: vi.fn(async () => 5),
      projectJson: vi.fn(async () => JSON.stringify(doc)),
      snapshot: vi.fn(async () => ({
        revision: 5,
        projectJson: JSON.stringify(doc),
        undoDepth: 0,
        redoDepth: 0,
      })),
      saveProject: vi.fn(),
      checkJournal: vi.fn(),
      recoverJournal: vi.fn(),
      discardJournal: vi.fn(),
      onDelta: () => () => {},
    }
    ;(window as unknown as { editorHost?: unknown }).editorHost = { session: mockSession }

    useSessionStore.getState().markSessionOpened(doc, 5)
    useSessionStore.setState({
      undoEntries: [{ command: { type: 'ADD_ITEMS', payload: {} }, timestamp: 1 }],
      undoDepth: 1,
      canUndo: true,
    })

    await expect(useSessionStore.getState().undo()).resolves.toBeUndefined()
    expect(useSessionStore.getState().undoDepth).toBe(0)
    expect(useSessionStore.getState().canUndo).toBe(false)
  })

  it('Bug 4: projecting a session snapshot that removed activeCompositionId resets navigation to root', () => {
    const comp = {
      id: 'comp-deleted',
      name: 'Compound Clip 1',
      editorKind: 'composite-2d' as const,
      items: [],
      tracks: [],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1080,
      height: 1920,
      durationInFrames: 100,
    }
    useCompositionsStore.getState().setCompositions([comp])
    useCompositionNavigationStore.getState().switchToSequence('comp-deleted')
    expect(useCompositionNavigationStore.getState().activeCompositionId).toBe('comp-deleted')
    expect(useSessionStore.getState().activeContextKey).toBe('comp-deleted')

    const docWithoutComp = makeBaseDoc({ compositions: [] })
    projectSessionJsonToStores(JSON.stringify(docWithoutComp))

    expect(useCompositionNavigationStore.getState().activeCompositionId).toBeNull()
    expect(useSessionStore.getState().activeContextKey).toBe(ROOT_HISTORY_CONTEXT)
  })

  it('Bug 5: createPreviewOpenSession pushes live patches during active keyframe transaction', async () => {
    let opacity = 1
    const makeDoc = (): CanonicalProjectDoc =>
      makeBaseDoc({
        keyframes: [
          {
            itemId: 'v1',
            animationVersion: 2,
            lanes: [
              {
                property: 'opacity',
                keyframes: [{ id: 'k1', frame: 0, value: opacity, easing: 'linear' }],
              },
            ],
          },
        ],
      })

    const patches: string[] = []
    const clearPreviewPatch = vi.fn()
    const openEngine = vi.fn(
      async (): Promise<StreamInfo & { generation: number }> => ({
        frames: 100,
        width: 320,
        height: 180,
        rate: { num: 30, den: 1 },
        preroll: 2,
        generation: 1,
      }),
    )
    const host = {
      session: {} as SessionBridge,
      playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
      document: {
        snapshot: vi.fn(),
        patch: vi.fn((text: string) => patches.push(text)),
        clearPreviewPatch,
      },
    } as unknown as HostBridge
    const box: PreviewBox = {
      width: 320,
      height: 180,
      scale: 1,
      projectWidth: 1080,
      projectHeight: 1920,
      projectFps: 30,
      quality: 1,
    }
    const openedRef: { current: OpenedPreviewState | null } = { current: null }
    const openInFlightRef: { current: Promise<void> | null } = { current: null }

    useSessionStore.getState().markSessionOpened(makeDoc(), 1)

    const session = createPreviewOpenSession({
      host,
      box,
      openEngine,
      openedRef,
      openInFlightRef,
      buildDocument: makeDoc,
      isTimelineLoading: () => false,
      getActiveGizmoItemId: () => undefined,
      getStreamInfoOnOpen: () => {},
      onRedraw: vi.fn(),
      log: vi.fn(),
      record: vi.fn(),
    })

    session.push()
    await Promise.resolve()
    await Promise.resolve()
    expect(openedRef.current).not.toBeNull()

    const tx = useSessionStore.getState().openTransaction('test-5')
    opacity = 0.25
    session.push()
    expect(patches.length).toBe(1)
    expect(patches[0]).toContain('0.25')

    useSessionStore.setState({ hasPendingBridgeTasks: true })
    tx.cancel()
    session.push()
    expect(clearPreviewPatch).not.toHaveBeenCalled()

    useSessionStore.setState({ hasPendingBridgeTasks: false })
    session.push()
    expect(clearPreviewPatch).toHaveBeenCalledTimes(1)
  })

  it('Bug 1C: live scalar scrub with previewMotionDopesheetPropertyValue updates store live and leaves transactionDepth 0 on end/cancel', () => {
    const scrubCreated = new Map()
    let tx: SessionTransactionHandle | null = null
    const api = captureHook(() =>
      usePropertyValueEditing({
        propertyColumnProperties: ['opacity'],
        propertyValues: { opacity: 1 },
        formatPropertyValue: (_p, v) => String(v ?? 1),
        isPropertyLocked: () => false,
        activateProperty: () => {},
        onPropertyValuePreview: (property, value) => {
          previewMotionDopesheetPropertyValue({
            itemId: 'v1',
            property,
            value,
            relativeFrame: 12,
            originalKeyframesByProperty: {
              opacity:
                useKeyframesStore
                  .getState()
                  .keyframesByItemId['v1']?.properties.find((p) => p.property === 'opacity')
                  ?.keyframes ?? [],
            },
            selectedKeyframes: [],
            selectedKeyframeIds: new Set(),
            scrubCreatedKeyframes: scrubCreated,
            activeVectorProperties: new Set(),
            vectorBaseTransform: null,
            applyVectorAxisValue: (_prop, current, axis, val) => ({ ...current, [axis]: val }),
            resolveVectorValueAtFrame: () => null,
          })
        },
        onDragStart: () => {
          scrubCreated.clear()
          tx = useSessionStore.getState().openTransaction('test-1c')
        },
        onDragEnd: () => {
          scrubCreated.clear()
          tx?.commit({ type: 'MOVE_KEYFRAME_GRAPH', payload: {} })
          tx = null
        },
        onDragCancel: () => {
          scrubCreated.clear()
          tx?.rollback()
          tx = null
        },
      }),
    )

    const fakeTarget = { setPointerCapture: vi.fn() }
    const makeEvt = (clientX: number) =>
      ({
        button: 0,
        pointerId: 1,
        clientX,
        shiftKey: false,
        altKey: false,
        currentTarget: fakeTarget,
        preventDefault: vi.fn(),
      }) as unknown as React.PointerEvent<HTMLInputElement>

    api.handleValueScrubStart(makeEvt(100), 'opacity')
    api.handleValueScrubMove(makeEvt(80), 'opacity')
    expect(useSessionStore.getState().transactionDepth).toBe(1)
    api.handleValueScrubMove(makeEvt(60), 'opacity')
    const lane = useKeyframesStore
      .getState()
      .keyframesByItemId['v1']?.properties.find((p) => p.property === 'opacity')
    expect(lane?.keyframes).toHaveLength(1)
    expect(lane?.keyframes[0]?.frame).toBe(12)
    expect(lane?.keyframes[0]?.value).toBeLessThan(1)

    api.handleValueScrubEnd(makeEvt(60), 'opacity')
    expect(useSessionStore.getState().transactionDepth).toBe(0)

    const createdAt12 = lane!.keyframes[0]!
    const scrubCreated2 = new Map()
    previewMotionDopesheetPropertyValue({
      itemId: 'v1',
      property: 'opacity',
      value: 0.9,
      relativeFrame: 30,
      originalKeyframesByProperty: { opacity: [createdAt12] },
      selectedKeyframes: [{ itemId: 'v1', property: 'opacity', keyframeId: createdAt12.id }],
      selectedKeyframeIds: new Set([createdAt12.id]),
      scrubCreatedKeyframes: scrubCreated2,
      activeVectorProperties: new Set(),
      vectorBaseTransform: null,
      applyVectorAxisValue: (_prop, current, axis, val) => ({ ...current, [axis]: val }),
      resolveVectorValueAtFrame: () => null,
    })
    const twoFrameLane = useKeyframesStore
      .getState()
      .keyframesByItemId['v1']?.properties.find((p) => p.property === 'opacity')
    expect(twoFrameLane?.keyframes.map((k) => k.frame).sort((a, b) => a - b)).toEqual([12, 30])
    expect(twoFrameLane?.keyframes.find((k) => k.frame === 12)?.value).toBe(createdAt12.value)
    expect(twoFrameLane?.keyframes.find((k) => k.frame === 30)?.value).toBe(0.9)
  })

  it('Bug 3C: redo() while transactionDepth > 0 is skipped and emptyStack reconciles redoDepth', async () => {
    const bridgeRedo = vi.fn(async () => {
      throw new Error('EngineRefusalError: nothing to undo or redo ({"error":"emptyStack"})')
    })
    const doc = makeBaseDoc()
    const mockSession: SessionBridge = {
      openWithJournal: vi.fn(),
      applyCommand: vi.fn(),
      undo: vi.fn(),
      redo: bridgeRedo,
      revision: vi.fn(async () => 5),
      projectJson: vi.fn(async () => JSON.stringify(doc)),
      snapshot: vi.fn(async () => ({
        revision: 5,
        projectJson: JSON.stringify(doc),
        undoDepth: 0,
        redoDepth: 0,
      })),
      saveProject: vi.fn(),
      checkJournal: vi.fn(),
      recoverJournal: vi.fn(),
      discardJournal: vi.fn(),
      onDelta: () => () => {},
    }
    ;(window as unknown as { editorHost?: unknown }).editorHost = { session: mockSession }

    useSessionStore.getState().markSessionOpened(doc, 5)
    useSessionStore.setState({
      redoEntries: [{ command: { type: 'ADD_ITEMS', payload: {} }, timestamp: 1 }],
      redoDepth: 1,
      canRedo: true,
    })

    const tx = useSessionStore.getState().openTransaction('test-3c')
    await useSessionStore.getState().redo()
    expect(bridgeRedo).not.toHaveBeenCalled()
    expect(useSessionStore.getState().redoDepth).toBe(1)
    tx.cancel()

    await expect(useSessionStore.getState().redo()).resolves.toBeUndefined()
    expect(bridgeRedo).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().redoDepth).toBe(0)
    expect(useSessionStore.getState().canRedo).toBe(false)
  })

  it('Owned transaction handles are idempotent, auto-replace stale same-owner drags, and abort on context/workspace switch', () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const first = useSessionStore.getState().openTransaction('dopesheet-drag')
      expect(useSessionStore.getState().transactionDepth).toBe(1)
      expect(first.isActive()).toBe(true)

      const replacement = useSessionStore.getState().openTransaction('dopesheet-drag')
      expect(first.isActive()).toBe(false)
      expect(replacement.isActive()).toBe(true)
      expect(useSessionStore.getState().transactionDepth).toBe(1)
      expect(
        warnSpy.mock.calls.some(
          ([msg]) => String(msg).includes('Auto-rolling back') && String(msg).includes('dopesheet-drag'),
        ),
      ).toBe(true)

      first.cancel()
      first.rollback()
      expect(useSessionStore.getState().transactionDepth).toBe(1)

      useSessionStore.getState().setActiveContext('comp-1')
      expect(replacement.isActive()).toBe(false)
      expect(useSessionStore.getState().transactionDepth).toBe(0)

      const modHandle = beginMotionModifierEdit()
      expect(useSessionStore.getState().transactionDepth).toBe(1)
      useEditorStore.getState().setWorkspace('motion')
      useEditorStore.getState().setWorkspace('edit')
      expect(modHandle.tx.isActive()).toBe(false)
      expect(useSessionStore.getState().transactionDepth).toBe(0)
      cancelMotionModifierEdit(modHandle)
      expect(useSessionStore.getState().transactionDepth).toBe(0)

      const txForClear = useSessionStore.getState().openTransaction('clear-test')
      useSessionStore.getState().clearHistory()
      expect(txForClear.isActive()).toBe(false)
      expect(useSessionStore.getState().transactionDepth).toBe(0)

      expect(() =>
        editInOneStep('MASK_EDIT', {}, () => {
          useSessionStore.getState().recordUiHistory({ type: 'INNER' }, () => {})
          throw new Error('boom')
        }),
      ).toThrow('boom')
      expect(useSessionStore.getState().transactionDepth).toBe(0)
      expect(useSessionStore.getState().undoDepth).toBe(0)
    } finally {
      warnSpy.mockRestore()
    }
  })

  it('aborts open interactive transactions before composition navigation swaps stores (enter, exit, switchToSequence)', () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const rootDoc = makeBaseDoc({
        items: [
          {
            id: 'root-v1',
            type: 'video',
            trackId: 't1',
            from: 0,
            durationInFrames: 90,
            label: 'RootClip',
            mediaId: 'm-root',
            src: 'blob:root',
            sourceStart: 0,
            sourceEnd: 90,
            sourceDuration: 90,
            sourceFps: 30,
            speed: 1,
          } as TimelineItem,
          {
            id: 'root-wrap',
            type: 'composition',
            trackId: 't1',
            from: 90,
            durationInFrames: 90,
            label: 'CompA',
            compositionId: 'comp-a',
            compositionWidth: 1080,
            compositionHeight: 1920,
            sourceStart: 0,
            sourceDuration: 90,
            sourceFps: 30,
            speed: 1,
          } as TimelineItem,
        ],
        compositions: [
          {
            id: 'comp-a',
            name: 'CompA',
            editorKind: 'composite-2d',
            width: 1080,
            height: 1920,
            fps: 30,
            durationInFrames: 90,
            tracks: [
              {
                id: 'ta1',
                name: 'V1',
                kind: 'video',
                height: 60,
                locked: false,
                visible: true,
                muted: false,
                solo: false,
                order: 0,
                items: [],
              },
            ],
            items: [
              {
                id: 'inner-v1',
                type: 'video',
                trackId: 'ta1',
                from: 0,
                durationInFrames: 90,
                label: 'InnerClip',
                mediaId: 'm-inner',
                src: 'blob:inner',
                sourceStart: 0,
                sourceEnd: 90,
                sourceDuration: 90,
                sourceFps: 30,
                speed: 1,
              },
            ],
            transitions: [],
            keyframes: [],
          },
        ],
      })
      projectSessionJsonToStores(JSON.stringify(rootDoc))
      useSessionStore.setState({ lastCommittedDoc: rootDoc })

      const dragOnRoot = useSessionStore.getState().openTransaction('dopesheet-drag')
      useCompositionNavigationStore.getState().enterComposition('comp-a', 'CompA', 'root-wrap')
      expect(dragOnRoot.isActive()).toBe(false)
      expect(useCompositionNavigationStore.getState().activeCompositionId).toBe('comp-a')
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['inner-v1'])
      expect(useItemsStore.getState().tracks.map((t) => t.id)).toEqual(['ta1'])

      const dragInComp = useSessionStore.getState().openTransaction('bezier-drag')
      useCompositionNavigationStore.getState().exitComposition()
      expect(dragInComp.isActive()).toBe(false)
      expect(useCompositionNavigationStore.getState().activeCompositionId).toBeNull()
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['root-v1', 'root-wrap'])
      expect(useItemsStore.getState().tracks.map((t) => t.id)).toEqual(['t1'])

      const dragBeforeTab = useSessionStore.getState().openTransaction('dopesheet-drag')
      useCompositionNavigationStore.getState().switchToSequence('comp-a')
      expect(dragBeforeTab.isActive()).toBe(false)
      expect(useCompositionNavigationStore.getState().activeCompositionId).toBe('comp-a')
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['inner-v1'])

      const dragBeforeReturn = useSessionStore.getState().openTransaction('dopesheet-drag')
      useCompositionNavigationStore.getState().switchToSequence(null)
      expect(dragBeforeReturn.isActive()).toBe(false)
      expect(useCompositionNavigationStore.getState().activeCompositionId).toBeNull()
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['root-v1', 'root-wrap'])
    } finally {
      warnSpy.mockRestore()
    }
  })

  it('restores queued undo stack when a drag opens mid-queue and reports 0 steps from studio.history.undo while dragging', async () => {
    let releaseFirst!: () => void
    const firstGate = new Promise<void>((resolve) => {
      releaseFirst = resolve
    })
    const baseDoc = makeBaseDoc()
    const bridgeUndo = vi.fn(async () => ({
      command: 'moveItem',
      compositionId: null,
      revision: 3,
      changes: ['items'] as const,
      affectedItemIds: [],
      affectedFrameRanges: [],
      transitionBreakages: [],
      splitOrigins: [],
      undoDepth: 0,
      redoDepth: 1,
    }))
    const bridge: SessionBridge = {
      openWithJournal: vi.fn(),
      applyCommand: vi.fn(async () => {
        await firstGate
        return {
          command: 'moveItem',
          compositionId: null,
          revision: 2,
          changes: ['items'] as const,
          affectedItemIds: [],
          affectedFrameRanges: [],
          transitionBreakages: [],
          splitOrigins: [],
          undoDepth: 1,
          redoDepth: 0,
        }
      }),
      undo: bridgeUndo,
      redo: vi.fn(),
      revision: vi.fn(async () => 2),
      projectJson: vi.fn(async () => JSON.stringify(baseDoc)),
      snapshot: vi.fn(async () => ({
        revision: 2,
        projectJson: JSON.stringify(baseDoc),
        undoDepth: 2,
        redoDepth: 0,
      })),
      saveProject: vi.fn(),
      checkJournal: vi.fn(),
      recoverJournal: vi.fn(),
      discardJournal: vi.fn(),
      onDelta: () => () => {},
    }
    ;(window as unknown as { editorHost?: unknown }).editorHost = { session: bridge }
    useSessionStore.getState().markSessionOpened(baseDoc, 1)
    useSessionStore.setState({
      undoEntries: [{ command: { type: 'MOVE_ITEM' }, timestamp: 1 }],
      redoEntries: [],
      undoDepth: 1,
      redoDepth: 0,
      canUndo: true,
      canRedo: false,
    })

    const inflightApply = useSessionStore
      .getState()
      .dispatchCommand({ op: 'moveItem', item_id: 'v1', new_from: 5 }, { type: 'MOVE_ITEM' })
    const queuedUndo = useSessionStore.getState().undo()

    const tx = useSessionStore.getState().openTransaction('dopesheet-drag')
    const historyApi = createHistoryApi()
    expect(historyApi.undo(2)).toBe(0)
    expect(historyApi.redo(2)).toBe(0)

    releaseFirst()
    await inflightApply
    await queuedUndo
    expect(bridgeUndo).not.toHaveBeenCalled()
    expect(useSessionStore.getState().undoDepth).toBe(2)
    expect(useSessionStore.getState().redoDepth).toBe(0)
    tx.cancel()
  })
})
