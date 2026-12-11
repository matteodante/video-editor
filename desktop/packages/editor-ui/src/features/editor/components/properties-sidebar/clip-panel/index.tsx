import {
  useMemo,
  useCallback,
  useDeferredValue,
  useEffect,
  useSyncExternalStore,
  memo,
  lazy,
  Suspense,
} from 'react'
import { flushSync } from 'react-dom'
import { useTranslation } from 'react-i18next'
import {
  Crosshair,
  Film,
  Search,
  Sparkles,
  SlidersHorizontal,
  Volume2,
  Type,
  WandSparkles,
  Shapes,
  type LucideIcon,
} from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import { Tabs, TabsList, TabsTrigger, TabsContent } from '@/components/ui/tabs'
import { Separator } from '@/components/ui/separator'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { updateItemsTransform, useItemsStore } from '@/features/editor/deps/timeline-store'
import { useProjectStore } from '@/features/editor/deps/projects'
import {
  EffectsSection,
  LayerStylesSection,
  prewarmEffectPreviews,
} from '@/features/editor/deps/effects-contract'
import {
  DEFAULT_PROJECT_FPS,
  DEFAULT_PROJECT_HEIGHT,
  DEFAULT_PROJECT_WIDTH,
} from '@/shared/projects/defaults'
import type { ClipInspectorTab } from '@/shared/state/editor'
import type { SelectionState, SelectionActions } from '@/shared/state/selection'
import type { TransformProperties } from '@/types/transform'
import type { TimelineItem, VideoItem, CompositionItem } from '@/types/timeline'
import { getLinkedAudioCompanion } from '@/shared/utils/linked-media'
import { useGizmoStore } from '@/features/editor/deps/preview'

import { LayoutSection } from './layout-section'
import { FillSection } from './fill-section'
import { VideoSection } from './video-section'
import { TimeRemapSection } from './time-remap-section'
import { GifSection } from './gif-section'
import { LottieSection } from './lottie-section'
import { ShapeSection } from './shape-section'
import { ShapeModifiersSection } from './shape-modifiers-section'
import { Scene3DSection } from './scene3d-section'
import { ParticlesSection } from './particles-section'
import { VfxTrackingWarpSection } from './vfx-tracking-warp-section'
import { RotoKeyerSection } from './roto-keyer-section'
import { CornerPinSection } from './corner-pin-section'
import { TrackMatteSection } from '../../masks'
import { ExpressionControlsInspector } from '@/features/editor/deps/keyframes'
import { CompositionControlsSection } from './composition-controls-section'
import { MotionBlurRows } from '@/studio/motion-blur/ui/MotionBlurRows'
import { useEditorExtensions } from '@/extensions'

const LazyAudioSection = lazy(() =>
  import('./audio-section').then((module) => ({ default: module.AudioSection })),
)
const LazySubtitleSection = lazy(() =>
  import('./subtitle-section').then((module) => ({ default: module.SubtitleSection })),
)
const LazyTextContentSection = lazy(() =>
  import('./text-section').then((module) => ({ default: module.TextContentSection })),
)
const LazyTextEffectsSection = lazy(() =>
  import('./text-section').then((module) => ({ default: module.TextEffectsSection })),
)
const LazyTextStyleSection = lazy(() =>
  import('./text-section').then((module) => ({ default: module.TextStyleSection })),
)
const LazyAnimationPresetLibrary = lazy(() =>
  import('../../animate-workspace/animation-preset-library').then((module) => ({
    default: module.AnimationPresetLibrary,
  })),
)

function isGifItem(item: TimelineItem): boolean {
  return item.type === 'image' && (item.label?.toLowerCase().endsWith('.gif') ?? false)
}

function computeItemTypeInfo(items: TimelineItem[]) {
  const types = new Set(items.map((item) => item.type))
  const hasGifItems = items.some(isGifItem)

  return {
    hasVisualItems:
      types.has('video') ||
      types.has('image') ||
      types.has('text') ||
      types.has('shape') ||
      types.has('adjustment') ||
      types.has('composition') ||
      types.has('subtitle') ||
      types.has('lottie') ||
      types.has('controller'),
    hasVideoItems: types.has('video'),
    hasCompositionItems: types.has('composition'),
    hasLottieItems: types.has('lottie'),
    hasGifItems,
    hasAudioItems: types.has('video') || types.has('audio'),
    hasTextItems: types.has('text'),
    hasShapeItems: types.has('shape'),
    hasAdjustmentItems: types.has('adjustment'),
    hasSubtitleItems: types.has('subtitle'),
    hasVirtualSubtitleItems: items.some(
      (item) =>
        (item.type === 'video' || item.type === 'audio') &&
        item.isReversed !== true &&
        item.transcriptCaptions?.type === 'transcript' &&
        item.transcriptCaptions.cues.length > 0,
    ),
    isOnlyTextOrShape:
      items.length > 0 && items.every((item) => item.type === 'text' || item.type === 'shape'),
    isOnlyText: items.length > 0 && items.every((item) => item.type === 'text'),
    isOnlyShape: items.length > 0 && items.every((item) => item.type === 'shape'),
    isOnlyController: items.length > 0 && items.every((item) => item.type === 'controller'),
  }
}

export const ClipPanel = memo(function ClipPanel() {
  const selectedItemIds = useSelectionStore(
    (s: SelectionState & SelectionActions) => s.selectedItemIds,
  )
  const snapshotBridge = useMemo(
    () => createClipPanelSnapshotBridge(selectedItemIds),
    [selectedItemIds],
  )
  const snapshot = useSyncExternalStore(
    snapshotBridge.subscribe,
    snapshotBridge.getSnapshot,
    snapshotBridge.getSnapshot,
  )
  const selectionKey = selectedItemIds.join('\u001f')

  return <DeferredClipPanel key={selectionKey} snapshot={snapshot} />
})

interface ClipPanelSnapshot {
  selectedItems: TimelineItem[]
  audioPanelItems: TimelineItem[]
}

type ItemsStoreState = ReturnType<typeof useItemsStore.getState>
type GizmoStoreState = ReturnType<typeof useGizmoStore.getState>

function readClipPanelSnapshot(
  state: ItemsStoreState,
  selectedItemIds: readonly string[],
): ClipPanelSnapshot {
  const selectedItems = selectedItemIds.flatMap((itemId) => {
    const item = state.itemById[itemId]
    return item ? [item] : []
  })
  const audioPanelItems = selectedItemIds.flatMap((itemId) => {
    const item = state.itemById[itemId]
    if (!item || (item.type !== 'video' && item.type !== 'audio')) return []
    if (item.type === 'audio') return [item]
    return [getLinkedAudioCompanion(state.items, item) ?? item]
  })
  return { selectedItems, audioPanelItems }
}

function areItemListsReferentiallyEqual(
  previous: readonly TimelineItem[],
  next: readonly TimelineItem[],
): boolean {
  return previous.length === next.length && previous.every((item, index) => item === next[index])
}

function areRecordsEqualExceptKeys(
  previous: Readonly<Record<string, unknown>>,
  next: Readonly<Record<string, unknown>>,
  ignoredKeys: ReadonlySet<string>,
): boolean {
  const keys = new Set([...Object.keys(previous), ...Object.keys(next)])
  for (const key of keys) {
    if (!ignoredKeys.has(key) && previous[key] !== next[key]) return false
  }
  return true
}

const ITEM_TRANSFORM_KEY = new Set(['transform'])
const POSITION_TRANSFORM_KEYS = new Set(['x', 'y'])

function isTranslateOnlyItemChange(previous: TimelineItem, next: TimelineItem): boolean {
  if (previous.id !== next.id) return false
  if (previous === next) return true
  if (
    !areRecordsEqualExceptKeys(
      previous as unknown as Readonly<Record<string, unknown>>,
      next as unknown as Readonly<Record<string, unknown>>,
      ITEM_TRANSFORM_KEY,
    )
  ) {
    return false
  }

  return areRecordsEqualExceptKeys(
    (previous.transform ?? {}) as Readonly<Record<string, unknown>>,
    (next.transform ?? {}) as Readonly<Record<string, unknown>>,
    POSITION_TRANSFORM_KEYS,
  )
}

function isTranslateOnlyItemListChange(
  previous: readonly TimelineItem[],
  next: readonly TimelineItem[],
  activeItemId: string,
): { valid: boolean; changed: boolean } {
  if (previous.length !== next.length) return { valid: false, changed: false }

  let changed = false
  for (const [index, previousItem] of previous.entries()) {
    const nextItem = next[index]
    if (!nextItem || previousItem.id !== nextItem.id) {
      return { valid: false, changed: false }
    }
    if (previousItem === nextItem) continue
    if (previousItem.id !== activeItemId || !isTranslateOnlyItemChange(previousItem, nextItem)) {
      return { valid: false, changed: false }
    }
    changed = true
  }

  return { valid: true, changed }
}

function isTranslateOnlySnapshotChange(
  previous: ClipPanelSnapshot,
  next: ClipPanelSnapshot,
  activeItemId: string,
): boolean {
  const selectedChange = isTranslateOnlyItemListChange(
    previous.selectedItems,
    next.selectedItems,
    activeItemId,
  )
  if (!selectedChange.valid) return false

  const audioChange = isTranslateOnlyItemListChange(
    previous.audioPanelItems,
    next.audioPanelItems,
    activeItemId,
  )
  return audioChange.valid && (selectedChange.changed || audioChange.changed)
}

function areSnapshotsReferentiallyEqual(
  previous: ClipPanelSnapshot,
  next: ClipPanelSnapshot,
): boolean {
  return (
    areItemListsReferentiallyEqual(previous.selectedItems, next.selectedItems) &&
    areItemListsReferentiallyEqual(previous.audioPanelItems, next.audioPanelItems)
  )
}

function scheduleInspectorCatchUp(callback: () => void): () => void {
  if (typeof window.requestIdleCallback === 'function') {
    const idleId = window.requestIdleCallback(callback, { timeout: 120 })
    return () => window.cancelIdleCallback(idleId)
  }

  const animationFrameId = window.requestAnimationFrame(callback)
  return () => window.cancelAnimationFrame(animationFrameId)
}

function createClipPanelSnapshotBridge(selectedIds: readonly string[]): {
  subscribe: (listener: () => void) => () => void
  getSnapshot: () => ClipPanelSnapshot
} {
  const selectedItemIds = [...selectedIds]
  let observedSnapshot = readClipPanelSnapshot(useItemsStore.getState(), selectedItemIds)
  let renderedSnapshot = observedSnapshot
  let lastRetainedTranslateInteractionId: number | null = null
  let lastObservedHandoffInteractionId: number | null = null
  let cancelScheduledCatchUp: (() => void) | null = null
  let unsubscribeItems: (() => void) | null = null
  let unsubscribeGizmo: (() => void) | null = null
  const listeners = new Set<() => void>()

  const emit = () => {
    for (const listener of listeners) listener()
  }
  const publishCanonicalSnapshot = () => {
    cancelScheduledCatchUp = null
    if (useGizmoStore.getState().activeGizmo) return

    const nextSnapshot = readClipPanelSnapshot(useItemsStore.getState(), selectedItemIds)
    observedSnapshot = nextSnapshot
    if (areSnapshotsReferentiallyEqual(renderedSnapshot, nextSnapshot)) return
    renderedSnapshot = nextSnapshot
    emit()
  }
  const handleItemsChange = (state: ItemsStoreState) => {
    const nextObserved = readClipPanelSnapshot(state, selectedItemIds)
    if (areSnapshotsReferentiallyEqual(observedSnapshot, nextObserved)) return

    const gizmoState = useGizmoStore.getState()
    const translateInteraction =
      gizmoState.activeGizmo?.mode === 'translate'
        ? gizmoState.activeGizmo
        : gizmoState.presentationHandoff?.mode === 'translate'
          ? gizmoState.presentationHandoff
          : null
    const shouldRetain =
      translateInteraction !== null &&
      translateInteraction.interactionId !== lastRetainedTranslateInteractionId &&
      isTranslateOnlySnapshotChange(observedSnapshot, nextObserved, translateInteraction.itemId)

    observedSnapshot = nextObserved
    if (shouldRetain) {
      lastRetainedTranslateInteractionId = translateInteraction.interactionId
      return
    }
    if (areSnapshotsReferentiallyEqual(renderedSnapshot, nextObserved)) return
    renderedSnapshot = nextObserved
    emit()
  }
  const handleGizmoChange = (state: GizmoStoreState) => {
    if (state.activeGizmo) {
      cancelScheduledCatchUp?.()
      cancelScheduledCatchUp = null
    }

    const handoffInteractionId =
      state.presentationHandoff?.mode === 'translate'
        ? state.presentationHandoff.interactionId
        : null
    if (handoffInteractionId === lastObservedHandoffInteractionId) return
    lastObservedHandoffInteractionId = handoffInteractionId
    if (handoffInteractionId === null) return

    cancelScheduledCatchUp?.()
    cancelScheduledCatchUp = null

    if (handoffInteractionId === lastRetainedTranslateInteractionId) {
      cancelScheduledCatchUp = scheduleInspectorCatchUp(publishCanonicalSnapshot)
    }
  }

  return {
    getSnapshot: () => renderedSnapshot,
    subscribe: (listener) => {
      listeners.add(listener)
      if (listeners.size === 1) {
        unsubscribeItems = useItemsStore.subscribe(handleItemsChange)
        unsubscribeGizmo = useGizmoStore.subscribe(handleGizmoChange)
        handleItemsChange(useItemsStore.getState())
        handleGizmoChange(useGizmoStore.getState())
      }

      return () => {
        listeners.delete(listener)
        if (listeners.size > 0) return
        unsubscribeItems?.()
        unsubscribeItems = null
        unsubscribeGizmo?.()
        unsubscribeGizmo = null
        cancelScheduledCatchUp?.()
        cancelScheduledCatchUp = null
        lastObservedHandoffInteractionId = null
      }
    },
  }
}

const DeferredClipPanel = memo(function DeferredClipPanel({
  snapshot,
}: {
  snapshot: ClipPanelSnapshot
}) {
  const deferredSnapshot = useDeferredValue(snapshot)
  const textChanged = snapshot.selectedItems.some((item, index) => {
    const deferredItem = deferredSnapshot.selectedItems[index]
    return (
      item.type === 'text' &&
      deferredItem?.type === 'text' &&
      item.text !== deferredItem.text
    )
  })
  return (
    <ClipPanelCore
      selectedItems={textChanged ? snapshot.selectedItems : deferredSnapshot.selectedItems}
      audioPanelItems={deferredSnapshot.audioPanelItems}
    />
  )
})

const ClipPanelCore = memo(function ClipPanelCore({
  selectedItems,
  audioPanelItems,
}: {
  selectedItems: TimelineItem[]
  audioPanelItems: TimelineItem[]
}) {
  const { t } = useTranslation()
  const extensions = useEditorExtensions()
  const extraClipSections = extensions.clipPropertySections ?? []
  const clipInspectorTab = useEditorStore((s) => s.clipInspectorTab)
  const workspace = useEditorStore((s) => s.workspace)
  const setClipInspectorTab = useEditorStore((s) => s.setClipInspectorTab)
  const setWorkspace = useEditorStore((s) => s.setWorkspace)
  const handleEditInColor = useCallback(() => setWorkspace('color'), [setWorkspace])
  const projectWidth = useProjectStore(
    (s) => s.currentProject?.metadata.width ?? DEFAULT_PROJECT_WIDTH,
  )
  const projectHeight = useProjectStore(
    (s) => s.currentProject?.metadata.height ?? DEFAULT_PROJECT_HEIGHT,
  )
  const projectFps = useProjectStore((s) => s.currentProject?.metadata.fps ?? DEFAULT_PROJECT_FPS)
  const canvas = useMemo(
    () => ({
      width: projectWidth,
      height: projectHeight,
      fps: projectFps,
    }),
    [projectFps, projectHeight, projectWidth],
  )

  const itemTypeInfo = useMemo(() => computeItemTypeInfo(selectedItems), [selectedItems])

  const {
    hasVisualItems,
    hasVideoItems,
    hasCompositionItems,
    hasLottieItems,
    hasGifItems,
    hasAudioItems,
    hasTextItems,
    hasShapeItems,
    hasAdjustmentItems,
    hasSubtitleItems,
    hasVirtualSubtitleItems,
    isOnlyTextOrShape,
    isOnlyText,
    isOnlyShape,
    isOnlyController,
  } = itemTypeInfo

  const layoutFillItems = useMemo(
    () =>
      selectedItems.filter(
        (item: TimelineItem) => item.type !== 'audio' && item.type !== 'adjustment',
      ),
    [selectedItems],
  )

  const mediaTransformItems = useMemo(
    () =>
      selectedItems.filter(
        (item): item is VideoItem | CompositionItem =>
          item.type === 'video' || item.type === 'composition',
      ),
    [selectedItems],
  )

  const visualItems = useMemo(
    () =>
      selectedItems.filter(
        (item: TimelineItem) => item.type !== 'audio' && item.type !== 'controller',
      ),
    [selectedItems],
  )
  const paintableLayoutItems = useMemo(
    () => layoutFillItems.filter((item) => item.type !== 'controller'),
    [layoutFillItems],
  )

  const aspectLocked = useMemo(() => {
    if (selectedItems.length === 0) return true

    const firstWithExplicit = selectedItems.find(
      (item: TimelineItem) => item.transform?.aspectRatioLocked !== undefined,
    )
    if (firstWithExplicit) {
      return firstWithExplicit.transform!.aspectRatioLocked!
    }

    return !isOnlyTextOrShape
  }, [selectedItems, isOnlyTextOrShape])

  const handleAspectLockToggle = useCallback(() => {
    const newValue = !aspectLocked
    const itemIds = selectedItems.map((item: TimelineItem) => item.id)
    updateItemsTransform(itemIds, { aspectRatioLocked: newValue })
  }, [aspectLocked, selectedItems])

  const handleTransformChange = useCallback(
    (ids: string[], updates: Partial<TransformProperties>) => {
      updateItemsTransform(ids, updates)
    },
    [],
  )

  const showVideoTab = layoutFillItems.length > 0
  const showAudioTab = hasAudioItems
  const showFullMotionLibrary = workspace === 'motion' && hasVisualItems
  const showMotionTab = hasVisualItems
  const showSecondTab = showAudioTab
  const showEffectsTab = visualItems.length > 0
  const visualItemIds = useMemo(() => visualItems.map((item) => item.id), [visualItems])
  const primaryVisualItem = visualItems[0]
  const activeEffectsCount = useMemo(() => {
    if (!primaryVisualItem) return 0
    const enabledEffects = (primaryVisualItem.effects ?? []).filter((entry) => entry.enabled).length
    const mb = primaryVisualItem.type === 'video' ? primaryVisualItem.motionBlur : undefined
    const hasActiveMotionBlur =
      mb !== undefined && (mb.shutterDegrees > 0 || mb.smoothSlowMotion !== undefined) ? 1 : 0
    return enabledEffects + hasActiveMotionBlur
  }, [primaryVisualItem])
  const hasActiveMotionBlurInSelection = useMemo(
    () =>
      visualItems.some(
        (item) =>
          item.type === 'video' &&
          item.motionBlur !== undefined &&
          (item.motionBlur.shutterDegrees > 0 || item.motionBlur.smoothSlowMotion !== undefined),
      ),
    [visualItems],
  )

  const handleBrowseEffects = useCallback(() => {
    const { leftSidebarOpen, setLeftSidebarOpen, setActiveTab } = useEditorStore.getState()
    setActiveTab('effects')
    if (!leftSidebarOpen) {
      setLeftSidebarOpen(true)
    }
    prewarmEffectPreviews()
    if (typeof window !== 'undefined') {
      const focusSearch = (attemptsLeft: number) => {
        const input = document.querySelector<HTMLInputElement>('[data-testid="effects-search-input"]')
        if (input && !input.closest('[inert]')) {
          input.focus()
          input.select()
          return
        }
        if (attemptsLeft > 0) {
          window.requestAnimationFrame(() => focusSearch(attemptsLeft - 1))
        }
      }
      window.requestAnimationFrame(() => focusSearch(6))
    }
  }, [])

  const availableTabs = useMemo(() => {
    const tabs: ClipInspectorTab[] = []
    if (showVideoTab) tabs.push('video')
    if (showSecondTab) tabs.push('audio')
    if (workspace === 'motion') {
      if (showMotionTab) tabs.push('motion')
      if (showEffectsTab) tabs.push('effects')
    } else {
      if (showEffectsTab) tabs.push('effects')
      if (showMotionTab) tabs.push('motion')
    }
    return tabs
  }, [showMotionTab, showSecondTab, showEffectsTab, showVideoTab, workspace])

  const fallbackTab = availableTabs[0] ?? 'video'
  const activeTab = availableTabs.includes(clipInspectorTab) ? clipInspectorTab : fallbackTab

  useEffect(() => {
    if (selectedItems.length === 0) return
    if (clipInspectorTab !== activeTab) {
      setClipInspectorTab(activeTab)
    }
  }, [activeTab, clipInspectorTab, selectedItems.length, setClipInspectorTab])

  const handleTabChange = useCallback(
    (value: string) => {
      flushSync(() => {
        setClipInspectorTab(value as ClipInspectorTab)
      })
    },
    [setClipInspectorTab],
  )

  const getTabMeta = (value: ClipInspectorTab): { label: string; icon: LucideIcon } => {
    if (value === 'video') {
      if (workspace === 'motion') {
        return {
          label: t('editor.clipPanel.tabProperties', { defaultValue: 'Properties' }),
          icon: SlidersHorizontal,
        }
      }
      if (isOnlyText) return { label: t('editor.clipPanel.tabText'), icon: Type }
      if (isOnlyShape) return { label: t('editor.clipPanel.tabShape'), icon: Shapes }
      if (isOnlyController) {
        return {
          label: t('editor.clipPanel.tabController', { defaultValue: 'Null Object' }),
          icon: Crosshair,
        }
      }
      return { label: t('editor.clipPanel.tabVideo'), icon: Film }
    }
    if (value === 'audio') {
      return { label: t('editor.clipPanel.tabAudio'), icon: Volume2 }
    }
    if (value === 'motion') {
      return {
        label:
          workspace === 'motion'
            ? t('editor.clipPanel.tabAnimate', { defaultValue: 'Animate' })
            : t('editor.clipPanel.tabAnimation'),
        icon: WandSparkles,
      }
    }
    return { label: t('editor.clipPanel.tabEffects'), icon: Sparkles }
  }
  const tabGridColsClass =
    availableTabs.length <= 1
      ? 'grid-cols-1'
      : availableTabs.length === 2
        ? 'grid-cols-2'
        : availableTabs.length === 3
          ? 'grid-cols-3'
          : 'grid-cols-4'

  if (selectedItems.length === 0) {
    return null
  }

  const motionUsesFullHeight = activeTab === 'motion' && showFullMotionLibrary

  return (
    <div className={cn(motionUsesFullHeight ? 'h-full min-h-0' : 'space-y-2')}>
      {/* Tabbed sections */}
      <Tabs
        value={activeTab}
        onValueChange={handleTabChange}
        className={cn('w-full', motionUsesFullHeight && 'flex h-full min-h-0 flex-col')}
      >
        <TabsList className={cn('grid h-7 w-full shrink-0', tabGridColsClass)}>
          {availableTabs.map((value) => {
            const { label, icon: Icon } = getTabMeta(value)
            return (
              <TabsTrigger key={value} value={value} className="text-[11px] gap-1 px-1.5">
                <Icon className="h-3 w-3 shrink-0" />
                <span className="truncate">{label}</span>
                {value === 'effects' && activeEffectsCount > 0 && (
                  <span
                    data-testid="clip-effects-count-badge"
                    className="ml-0.5 inline-flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-sky-500/20 px-1 text-[9px] font-mono tabular-nums text-sky-400"
                  >
                    {activeEffectsCount}
                  </span>
                )}
              </TabsTrigger>
            )
          })}
        </TabsList>

        {/* Video Tab - visual layout, content, and clip-specific controls */}
        <TabsContent value="video" className="mt-2">
          {showVideoTab && (
            <div className="divide-y divide-border [&>*]:py-2.5 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
              {showVideoTab && (
                <LayoutSection
                  items={layoutFillItems}
                  mediaTransformItems={mediaTransformItems}
                  canvas={canvas}
                  onTransformChange={handleTransformChange}
                  aspectLocked={aspectLocked}
                  onAspectLockToggle={handleAspectLockToggle}
                />
              )}
              <CompositionControlsSection items={selectedItems} />
              {(hasVideoItems || hasCompositionItems) && <VideoSection items={selectedItems} />}
              {hasCompositionItems && <TimeRemapSection items={selectedItems} />}
              {extraClipSections.map((ExtraSection, index) => (
                <ExtraSection key={index} items={selectedItems} />
              ))}
              {paintableLayoutItems.length > 0 && (
                <FillSection
                  items={paintableLayoutItems}
                  canvas={canvas}
                  onTransformChange={handleTransformChange}
                />
              )}
              {paintableLayoutItems.length > 0 && <CornerPinSection items={paintableLayoutItems} />}
              <TrackMatteSection items={selectedItems} />
              <ExpressionControlsInspector items={selectedItems} />
              {hasTextItems && (
                <Suspense fallback={null}>
                  <LazyTextContentSection items={selectedItems} canvas={canvas} />
                </Suspense>
              )}
              {/* Text-only: Style (shadow/stroke) lives with the text, not on
                  the Effects tab. Mixed selections keep it under Effects. */}
              {isOnlyText && (
                <Suspense fallback={null}>
                  <LazyTextStyleSection items={selectedItems} canvas={canvas} />
                </Suspense>
              )}
              {hasShapeItems && <ShapeSection items={selectedItems} />}
              {hasVisualItems && <ShapeModifiersSection items={visualItems} />}
              {hasVisualItems && <Scene3DSection items={visualItems} />}
              {(hasSubtitleItems || hasVirtualSubtitleItems) && (
                <Suspense fallback={null}>
                  <LazySubtitleSection items={selectedItems} canvas={canvas} />
                </Suspense>
              )}
              {hasGifItems && <GifSection items={selectedItems} />}
              {hasLottieItems && <LottieSection items={selectedItems} />}
            </div>
          )}
        </TabsContent>

        {/* Motion Tab — the composition's single preset, procedural, text
            motion, bake, and saved-animation surface. */}
        <TabsContent value="motion" className="mt-2 min-h-0 flex-1 data-[state=inactive]:hidden">
          {showMotionTab && activeTab === 'motion' ? (
            <div className="flex h-full min-h-0 flex-col">
              <div className="min-h-0 flex-1">
                {showFullMotionLibrary ? (
                  <Suspense fallback={<div className="h-full rounded-md bg-muted/20" />}>
                    <LazyAnimationPresetLibrary canvas={canvas} embedded />
                  </Suspense>
                ) : (
                  <Suspense fallback={<div className="h-24 rounded-md bg-muted/20" />}>
                    <LazyAnimationPresetLibrary
                      canvas={canvas}
                      embedded
                      variant="edit"
                      itemIds={visualItemIds}
                    />
                  </Suspense>
                )}
              </div>
            </div>
          ) : null}
        </TabsContent>

        {/* Audio stays media-specific; text animation lives in Animation. */}
        <TabsContent value="audio" className="space-y-2.5 mt-2">
          {hasAudioItems && activeTab === 'audio' && (
            <Suspense fallback={null}>
              <LazyAudioSection items={audioPanelItems} />
            </Suspense>
          )}
        </TabsContent>

        {/* Effects Tab - clip effects plus text styling and animation */}
        <TabsContent value="effects" className="space-y-2.5 mt-2">
          {hasVisualItems && (
            <>
              <div className="flex items-center justify-between gap-2 pb-1.5 border-b border-border/60">
                <span className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                  {t('editor.clipPanel.effectControls', { defaultValue: 'Effect Controls' })}
                </span>
                <button
                  type="button"
                  data-testid="browse-effects-presets-button"
                  onClick={handleBrowseEffects}
                  className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium text-sky-400 hover:text-sky-300 hover:bg-sky-500/10 transition-colors cursor-pointer"
                >
                  <Search className="h-3 w-3" />
                  {t('editor.clipPanel.browseEffectsAndPresets', {
                    defaultValue: 'Browse Effects & Presets',
                  })}
                </button>
              </div>
              {/* Explanatory text for adjustment layers */}
              {hasAdjustmentItems && (
                <div className="px-2 py-1.5 text-xs text-muted-foreground bg-purple-500/10 rounded border border-purple-500/20">
                  {t('editor.clipPanel.adjustmentLayerHint')}
                </div>
              )}
              {activeTab === 'effects' && hasActiveMotionBlurInSelection && (
                <div
                  className="space-y-1.5 pb-2 border-b border-border/60"
                  data-testid="effects-tab-motion-blur"
                >
                  <div className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                    {t('editor.clipPanel.timeAndMotionBlur', {
                      defaultValue: 'Time & Motion Blur',
                    })}
                  </div>
                  <MotionBlurRows items={visualItems} />
                </div>
              )}
              <EffectsSection items={visualItems} onEditInColor={handleEditInColor} />
              <RotoKeyerSection items={visualItems} />
              <ParticlesSection items={visualItems} />
              <VfxTrackingWarpSection items={visualItems} canvas={canvas} />
              <LayerStylesSection items={selectedItems} />
              {/* Text style + animation only share the Effects tab for mixed
                  selections; a pure-text selection has dedicated Text /
                  Animation tabs. */}
              {hasTextItems && !isOnlyText && <Separator />}
              {hasTextItems && !isOnlyText && (
                <Suspense fallback={null}>
                  <LazyTextEffectsSection items={selectedItems} canvas={canvas} />
                </Suspense>
              )}
            </>
          )}
        </TabsContent>
      </Tabs>
    </div>
  )
})
