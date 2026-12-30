import { useInsertedLayer } from '@/shared/timeline/inserted-layer'
import { isNullLayer } from '@/shared/timeline/null-layer'
import {
  useMemo,
  useCallback,
  useDeferredValue,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  memo,
  lazy,
  Suspense,
  type ComponentType,
} from 'react'
import { flushSync } from 'react-dom'
import { useTranslation } from 'react-i18next'
import {
  Activity,
  Box,
  Film,
  Grid2x2,
  Move,
  Search,
  SlidersHorizontal,
  Subtitles,
  Volume2,
  Type,
  Shapes,
} from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import { Tabs, TabsList, TabsTrigger, TabsContent } from '@/components/ui/tabs'
import { Separator } from '@/components/ui/separator'
import { Button } from '@/components/ui/button'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import {
  updateItemsTransform,
  useCompositionNavigationStore,
  useItemsStore,
  useKeyframesStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import {
  EffectsSection,
  LayerStylesSection,
  prewarmEffectPreviews,
} from '@/features/editor/deps/effects-contract'
import type { ClipInspectorTab } from '@/shared/state/editor'
import type { SelectionState, SelectionActions } from '@/shared/state/selection'
import type { TransformProperties } from '@/types/transform'
import type { TimelineItem, VideoItem, CompositionItem } from '@/types/timeline'
import { getLinkedAudioCompanion } from '@/shared/utils/linked-media'
import { useGizmoStore, usePuppetWarpStore } from '@/features/editor/deps/preview'
import {
  useMulticamStore,
  type MulticamAngle,
  type MulticamAudioMode,
  type MulticamCut,
  type MulticamSequence,
  type MulticamSyncMethod,
} from '@/features/multicam'

import { CompositionSettingsSection } from '../composition-settings-section'
import { AutoOrientSection, parseAutoOrientMode } from './auto-orient-section'
import { ClipLockNote } from './clip-lock-note'
import { getClipLocks } from './clip-locks'
import { ClipTimingSection } from './clip-timing-section'
import { isLayer3d } from './composition-3d'
import { LayoutSection } from './layout-section'
import { useOpenCanvas } from './use-open-canvas'
import { FillSection } from './fill-section'
import { FollowSection } from './follow-section'
import { VideoSection } from './video-section'
import { TimeRemapSection } from './time-remap-section'
import { GifSection, isAnimatedImageItem } from './gif-section'
import { LottieSection } from './lottie-section'
import { ShapeSection } from './shape-section'
import { ShapeModifiersSection } from './shape-modifiers-section'
import { Scene3DSection, isGltfTimelineItem } from './scene3d-section'
import { ParticlesSection } from './particles-section'
import { VfxTrackingWarpSection } from './vfx-tracking-warp-section'
import { RotoKeyerSection } from './roto-keyer-section'
import { CornerPinSection } from './corner-pin-section'
import { TrackMatteSection } from '../../masks'
import { ExpressionControlsInspector } from '@/features/editor/deps/keyframes'
import { CompositionControlsSection } from './composition-controls-section'
import { MotionBlurRows } from '@/studio/motion-blur/ui/MotionBlurRows'
import { LooksSection } from '@/studio/looks/LooksSection'
import { useEditorExtensions } from '@/extensions'
import {
  insertExtensionTabs,
  isExtensionTab,
  mapIconTabToStoreTab,
  mapStoreTabToIconTab,
  resolveActiveClipTab,
  resolveTimingTab,
  shouldSyncStoreTab,
  tabTestIdSuffix,
  toExtensionTabValue,
  visibleExtensionTabs,
  type BuiltinInspectorIconTab,
  type InspectorIconTab,
} from './extension-tabs'
import {
  readItemFieldFromDoc,
  readItemMetadataRecord,
  resolveLatestItemRecord,
} from './item-patch'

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

export interface ClipTabActiveDots {
  readonly transform: boolean
  readonly content: boolean
  readonly effects: boolean
  readonly vfx3d: boolean
  readonly motion: boolean
  readonly audio: boolean
}

const WARP_EFFECT_KINDS = new Set([
  'gpu-puppet',
  'gpu-puppet-pin',
  'gpu-mesh-warp',
  'gpu-bezier-warp',
  'gpu-liquify',
])

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

export function parseMulticamSequenceFromMetadata(raw: unknown): MulticamSequence | null {
  if (!isPlainObject(raw)) return null
  if (typeof raw.id !== 'string' || !Array.isArray(raw.angles) || raw.angles.length === 0) {
    return null
  }
  const angles: MulticamAngle[] = []
  for (let idx = 0; idx < raw.angles.length; idx += 1) {
    const a = raw.angles[idx]
    if (!isPlainObject(a) || typeof a.mediaId !== 'string') continue
    angles.push({
      angleIndex: typeof a.angleIndex === 'number' ? a.angleIndex : idx,
      label: typeof a.label === 'string' && a.label.length > 0 ? a.label : `Cam ${idx + 1}`,
      mediaId: a.mediaId,
      syncOffsetFrames: typeof a.syncOffsetFrames === 'number' ? a.syncOffsetFrames : 0,
      sourceStartFrames: typeof a.sourceStartFrames === 'number' ? a.sourceStartFrames : 0,
      sourceDurationFrames:
        typeof a.sourceDurationFrames === 'number' ? a.sourceDurationFrames : undefined,
      sourceFps: typeof a.sourceFps === 'number' ? a.sourceFps : undefined,
      audioEnabled: typeof a.audioEnabled === 'boolean' ? a.audioEnabled : true,
      confidence: typeof a.confidence === 'number' ? a.confidence : undefined,
      timecode: typeof a.timecode === 'string' ? a.timecode : undefined,
    })
  }
  if (angles.length === 0) return null

  const cuts: MulticamCut[] = Array.isArray(raw.cuts)
    ? raw.cuts
        .filter(
          (c): c is { timelineFrame: number; angleIndex: number } =>
            isPlainObject(c) &&
            typeof c.timelineFrame === 'number' &&
            typeof c.angleIndex === 'number',
        )
        .map((c) => ({ timelineFrame: c.timelineFrame, angleIndex: c.angleIndex }))
    : []

  let audioMode: MulticamAudioMode = { mode: 'followVideo' }
  if (isPlainObject(raw.audioMode) && raw.audioMode.mode === 'lockedAngle') {
    audioMode = {
      mode: 'lockedAngle',
      angleIndex: typeof raw.audioMode.angleIndex === 'number' ? raw.audioMode.angleIndex : 0,
    }
  }

  const syncMethod: MulticamSyncMethod =
    raw.syncMethod === 'audio' || raw.syncMethod === 'timecode' || raw.syncMethod === 'manual'
      ? raw.syncMethod
      : 'manual'

  return {
    id: raw.id,
    name: typeof raw.name === 'string' && raw.name.length > 0 ? raw.name : 'Multicam',
    angles,
    cuts,
    audioMode,
    syncMethod,
    activeAngle: typeof raw.activeAngle === 'number' ? raw.activeAngle : 0,
  }
}

export function computeClipTabActiveDots(params: {
  readonly selectedItems: readonly TimelineItem[]
  readonly audioPanelItems: readonly TimelineItem[]
  readonly hasKeyframes: boolean
  readonly activeCompositionId?: string | null
}): ClipTabActiveDots {
  const { selectedItems, audioPanelItems, hasKeyframes, activeCompositionId = null } = params

  let transform = false
  let content = false
  let effects = false
  let vfx3d = false
  let motion = hasKeyframes
  let audio = false

  for (const item of selectedItems) {
    const { item: docRecord } = resolveLatestItemRecord(item.id, item, activeCompositionId)
    const meta = readItemMetadataRecord(item.id, item, activeCompositionId)
    const hasAutoOrient =
      parseAutoOrientMode(readItemFieldFromDoc(item.id, 'autoOrient', item, activeCompositionId)) !==
      'off'

    const crop = item.crop
    const hasCrop =
      crop !== undefined &&
      ((crop.top ?? 0) !== 0 ||
        (crop.bottom ?? 0) !== 0 ||
        (crop.left ?? 0) !== 0 ||
        (crop.right ?? 0) !== 0)
    const hasSpeed =
      (item.speed !== undefined && Math.abs(item.speed - 1) > 1e-4) ||
      item.speedCurve !== undefined ||
      (item.type === 'composition' && item.timeRemap !== undefined)
    const hasMulticam = parseMulticamSequenceFromMetadata(meta.multicam) !== null
    const hasTrackMatte = 'trackMatte' in item && Boolean(item.trackMatte)
    if (hasCrop || hasSpeed || item.cornerPin || hasTrackMatte || hasAutoOrient || hasMulticam) {
      transform = true
    }

    if (item.type === 'text' && ((item.textAnimators?.length ?? 0) > 0 || Boolean(item.textPath))) {
      content = true
    }
    if (
      item.type === 'shape' &&
      Array.isArray(meta.shapeModifiers) &&
      meta.shapeModifiers.length > 0
    ) {
      content = true
    }
    if (
      item.type === 'composition' &&
      item.compositionControlOverrides &&
      Object.keys(item.compositionControlOverrides).length > 0
    ) {
      content = true
    }
    if (item.type === 'subtitle' && item.cues.length > 0) {
      content = true
    }

    const enabledEffects = (item.effects ?? []).filter((e) => e.enabled)
    const hasNonWarpEffects = enabledEffects.some(
      (e) => e.effect.type !== 'gpu-effect' || !WARP_EFFECT_KINDS.has(e.effect.gpuEffectType),
    )
    const hasWarpEffects = enabledEffects.some(
      (e) => e.effect.type === 'gpu-effect' && WARP_EFFECT_KINDS.has(e.effect.gpuEffectType),
    )
    const hasMotionBlur =
      item.type === 'video' &&
      item.motionBlur !== undefined &&
      (item.motionBlur.shutterDegrees > 0 || item.motionBlur.smoothSlowMotion !== undefined)
    const hasLook = item.type === 'video' && Boolean(item.look?.id)
    if (hasNonWarpEffects || hasMotionBlur || hasLook || (item.layerStyles?.length ?? 0) > 0) {
      effects = true
    }

    const is3dLayer = isLayer3d(docRecord)
    const hasExtrusion = isPlainObject(docRecord?.extrusion)
    const hasParticles = isPlainObject(meta.particleSystem)
    const hasExpressions =
      isPlainObject(docRecord?.expressionControls) &&
      Object.keys(docRecord.expressionControls).length > 0
    if (is3dLayer || hasExtrusion || isGltfTimelineItem(item, docRecord) || hasParticles || hasWarpEffects || hasExpressions) {
      vfx3d = true
    }

    if ((item.motionLayers?.length ?? 0) > 0 || (item.motionModifiers?.length ?? 0) > 0) {
      motion = true
    }
  }

  for (const item of audioPanelItems) {
    if (
      (item.volume !== undefined && Math.abs(item.volume) > 1e-4) ||
      (item.audioFadeIn !== undefined && item.audioFadeIn > 0) ||
      (item.audioFadeOut !== undefined && item.audioFadeOut > 0) ||
      (item.audioPitchSemitones !== undefined && item.audioPitchSemitones !== 0) ||
      (item.audioPitchCents !== undefined && item.audioPitchCents !== 0) ||
      Boolean(item.audioEqEnabled)
    ) {
      audio = true
      break
    }
  }

  return { transform, content, effects, vfx3d, motion, audio }
}

function computeItemTypeInfo(items: TimelineItem[]) {
  const types = new Set(items.map((item) => item.type))
  const hasGifItems = items.some(isAnimatedImageItem)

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
      types.has('gltf') ||
      items.some(isNullLayer),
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
    isOnlyController: items.length > 0 && items.every(isNullLayer),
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

/** The composition the selected clips show, when they all show the same one. */
function getSharedCompositionId(items: readonly TimelineItem[]): string | null {
  const id = items[0]?.compositionId ?? null
  return items.every((item) => item.compositionId === id) ? id : null
}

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
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const revision = useSessionStore((s) => s.revision)
  const keyframesByItemId = useKeyframesStore((s) => s.keyframesByItemId)
  const handleEditInColor = useCallback(() => setWorkspace('color'), [setWorkspace])
  const canvas = useOpenCanvas()

  const itemTypeInfo = useMemo(() => computeItemTypeInfo(selectedItems), [selectedItems])

  const {
    hasVisualItems,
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
        (item: TimelineItem) => item.type !== 'audio' && !isNullLayer(item),
      ),
    [selectedItems],
  )
  const videoItems = useMemo(
    () => visualItems.filter((item): item is VideoItem => item.type === 'video'),
    [visualItems],
  )
  // A null has no picture, but it has a place in the 3D scene.
  const sceneItems = useMemo(
    () => selectedItems.filter((item) => item.type !== 'audio'),
    [selectedItems],
  )
  const paintableLayoutItems = useMemo(
    () => layoutFillItems.filter((item) => !isNullLayer(item)),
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

  const showTransformTab = layoutFillItems.length > 0
  const showContentTab =
    hasTextItems ||
    hasShapeItems ||
    hasSubtitleItems ||
    hasVirtualSubtitleItems ||
    hasGifItems ||
    hasLottieItems ||
    hasCompositionItems
  const showEffectsTab = visualItems.length > 0
  const showVfx3dTab = sceneItems.length > 0
  const showAudioTab = hasAudioItems
  const showFullMotionLibrary = workspace === 'motion' && hasVisualItems
  const showMotionTab = hasVisualItems
  const visualItemIds = useMemo(() => visualItems.map((item) => item.id), [visualItems])
  const primaryVisualItem = visualItems[0]
  const primaryItem = selectedItems[0]
  const selectedCompositionId = getSharedCompositionId(selectedItems)

  const primaryMulticamSequence = useMemo(() => {
    if (!primaryItem) return null
    const meta = readItemMetadataRecord(primaryItem.id, primaryItem, activeCompositionId)
    return parseMulticamSequenceFromMetadata(meta.multicam)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, lastCommittedDoc, primaryItem, revision])

  const hasSelectionKeyframes = useMemo(
    () =>
      selectedItems.some((item) => {
        const kf = keyframesByItemId[item.id]
        return kf !== undefined && kf.properties.some((prop) => prop.keyframes.length > 0)
      }),
    [keyframesByItemId, selectedItems],
  )

  const activeDots = useMemo(
    () =>
      computeClipTabActiveDots({
        selectedItems,
        audioPanelItems,
        hasKeyframes: hasSelectionKeyframes,
        activeCompositionId,
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [activeCompositionId, audioPanelItems, hasSelectionKeyframes, lastCommittedDoc, revision, selectedItems],
  )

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

  const extensionTabs = useMemo(
    () => visibleExtensionTabs(extensions.clipInspectorTabs, selectedItems),
    [extensions.clipInspectorTabs, selectedItems],
  )
  const extensionTabByValue = useMemo(
    () => new Map(extensionTabs.map((tab) => [toExtensionTabValue(tab.id), tab])),
    [extensionTabs],
  )

  const availableTabs = useMemo<InspectorIconTab[]>(() => {
    const builtinTabs: BuiltinInspectorIconTab[] = []
    if (showTransformTab) builtinTabs.push('transform')
    if (showContentTab) builtinTabs.push('content')
    if (workspace === 'motion') {
      if (showMotionTab) builtinTabs.push('motion')
      if (showEffectsTab) builtinTabs.push('effects')
      if (showVfx3dTab) builtinTabs.push('vfx3d')
    } else {
      if (showEffectsTab) builtinTabs.push('effects')
      if (showVfx3dTab) builtinTabs.push('vfx3d')
      if (showMotionTab) builtinTabs.push('motion')
    }
    if (showAudioTab) builtinTabs.push('audio')
    return insertExtensionTabs(builtinTabs, extensionTabs)
  }, [
    extensionTabs,
    showAudioTab,
    showContentTab,
    showEffectsTab,
    showMotionTab,
    showTransformTab,
    showVfx3dTab,
    workspace,
  ])

  const focusNewTitle = useInsertedLayer()?.titleFocus
  const [selectedIconTab, setSelectedIconTab] = useState<InspectorIconTab>(() =>
    focusNewTitle?.current ? 'content' : mapStoreTabToIconTab(clipInspectorTab),
  )
  const prevStoreTabRef = useRef<ClipInspectorTab>(clipInspectorTab)

  useEffect(() => {
    if (prevStoreTabRef.current !== clipInspectorTab) {
      prevStoreTabRef.current = clipInspectorTab
      setSelectedIconTab((current) => {
        if (mapIconTabToStoreTab(current) === clipInspectorTab) return current
        return mapStoreTabToIconTab(clipInspectorTab)
      })
    }
  }, [clipInspectorTab])

  const activeTab: InspectorIconTab = resolveActiveClipTab(selectedIconTab, availableTabs)

  useEffect(() => {
    if (selectedItems.length === 0) return
    if (!shouldSyncStoreTab(clipInspectorTab, activeTab, selectedIconTab, availableTabs)) return
    const expectedStoreTab = mapIconTabToStoreTab(activeTab)
    prevStoreTabRef.current = expectedStoreTab
    setClipInspectorTab(expectedStoreTab)
  }, [activeTab, availableTabs, clipInspectorTab, selectedIconTab, selectedItems.length, setClipInspectorTab])

  const tracks = useItemsStore((s) => s.tracks)
  const locks = useMemo(() => {
    const seenItems = selectedItems.filter((item) => item.type !== 'audio')
    const isAudioTab = activeTab === 'audio' || seenItems.length === 0
    return getClipLocks(isAudioTab ? audioPanelItems : seenItems, tracks)
  }, [activeTab, audioPanelItems, selectedItems, tracks])
  const locked = locks.length > 0

  const handleTabChange = useCallback(
    (value: string) => {
      const nextTab = value as InspectorIconTab
      const mappedStoreTab = mapIconTabToStoreTab(nextTab)
      flushSync(() => {
        setSelectedIconTab(nextTab)
        prevStoreTabRef.current = mappedStoreTab
        setClipInspectorTab(mappedStoreTab)
      })
    },
    [setClipInspectorTab],
  )

  const handleOpenMulticamMonitor = useCallback(() => {
    if (!primaryItem || !primaryMulticamSequence) return
    useMulticamStore.getState().openMonitor(primaryItem.id, primaryMulticamSequence)
  }, [primaryItem, primaryMulticamSequence])

  const handleEditInWarp = useCallback(
    (gpuEffectType: string) => {
      handleTabChange('vfx3d')
      if (!primaryVisualItem) return
      const mode =
        gpuEffectType === 'gpu-mesh-warp'
          ? 'mesh-warp'
          : gpuEffectType === 'gpu-bezier-warp'
            ? 'bezier-warp'
            : gpuEffectType === 'gpu-liquify'
              ? 'liquify'
              : 'puppet'
      usePuppetWarpStore.getState().startSession(primaryVisualItem.id, mode)
    },
    [handleTabChange, primaryVisualItem],
  )

  const getTabMeta = (
    value: InspectorIconTab,
  ): { label: string; icon: ComponentType<{ className?: string }> } => {
    if (isExtensionTab(value)) {
      const extTab = extensionTabByValue.get(value)
      if (extTab) {
        return {
          label: t(extTab.labelKey, { defaultValue: extTab.id }),
          icon: extTab.icon,
        }
      }
      return {
        label: t('editor.layoutSection.transform', { defaultValue: 'Transform' }),
        icon: Move,
      }
    }
    switch (value) {
      case 'transform':
        return {
          label: t('editor.layoutSection.transform', { defaultValue: 'Transform' }),
          icon: Move,
        }
      case 'content':
        if (hasTextItems) {
          return { label: t('editor.clipPanel.tabText', { defaultValue: 'Text' }), icon: Type }
        }
        if (hasShapeItems) {
          return { label: t('editor.clipPanel.tabShape', { defaultValue: 'Shape' }), icon: Shapes }
        }
        if (hasSubtitleItems || hasVirtualSubtitleItems) {
          return {
            label: t('editor.clipPanel.tabSubtitles', { defaultValue: 'Subtitles' }),
            icon: Subtitles,
          }
        }
        return {
          label: t('editor.clipPanel.content', { defaultValue: 'Content' }),
          icon: Film,
        }
      case 'effects':
        return {
          label: t('editor.clipPanel.tabEffects', { defaultValue: 'Effects' }),
          icon: SlidersHorizontal,
        }
      case 'vfx3d':
        return {
          label: t('scene3d.inspector.layerTitle', { defaultValue: '3D & VFX' }),
          icon: Box,
        }
      case 'motion':
        return {
          label:
            workspace === 'motion'
              ? t('editor.clipPanel.tabAnimate', { defaultValue: 'Animate' })
              : t('editor.clipPanel.tabAnimation', { defaultValue: 'Animation' }),
          icon: Activity,
        }
      case 'audio':
        return {
          label: t('editor.clipPanel.tabAudio', { defaultValue: 'Audio' }),
          icon: Volume2,
        }
    }
  }

  if (selectedItems.length === 0) {
    return null
  }

  const motionUsesFullHeight = activeTab === 'motion' && showFullMotionLibrary
  // At the top of the Transform tab, or of the first tab of a clip that has none.
  const timingTab = resolveTimingTab(availableTabs)
  const timing = <ClipTimingSection items={selectedItems} fps={canvas.fps} disabled={locked} />

  return (
    <div className={cn(motionUsesFullHeight ? 'h-full min-h-0' : 'space-y-2')}>
      <Tabs
        value={activeTab}
        onValueChange={handleTabChange}
        className={cn('w-full', motionUsesFullHeight && 'flex h-full min-h-0 flex-col')}
      >
        {/* Compact Icon-Tab Rail (2A — DaVinci/Blender style) */}
        <TabsList
          data-testid="clip-inspector-icon-tabs"
          className="grid h-8 w-full shrink-0 gap-0.5 p-0.5"
          style={{ gridTemplateColumns: `repeat(${Math.max(1, availableTabs.length)}, minmax(0, 1fr))` }}
        >
          {availableTabs.map((value) => {
            const { label, icon: Icon } = getTabMeta(value)
            const testIdSuffix = tabTestIdSuffix(value)
            const hasDot = isExtensionTab(value)
              ? Boolean(extensionTabByValue.get(value)?.isActive?.(selectedItems))
              : activeDots[value]
            return (
              <TabsTrigger
                key={value}
                value={value}
                data-testid={`clip-tab-${testIdSuffix}`}
                aria-label={label}
                data-tooltip={label}
                data-tooltip-side="bottom"
                className="relative flex h-7 items-center justify-center px-1"
              >
                <Icon className="h-4 w-4 shrink-0" />
                {value === 'effects' && activeEffectsCount > 0 && (
                  <span
                    data-testid="clip-effects-count-badge"
                    className={cn(
                      'ml-0.5 inline-flex h-3.5 min-w-3.5 items-center justify-center px-0.5 text-[9px] font-mono tabular-nums text-muted-foreground',
                      hasDot && 'mr-1',
                    )}
                  >
                    {activeEffectsCount}
                  </span>
                )}
                {hasDot && (
                  <span
                    data-testid={`clip-tab-dot-${testIdSuffix}`}
                    aria-hidden="true"
                    className="absolute right-1 top-1 h-1.5 w-1.5 rounded-full bg-primary"
                  />
                )}
              </TabsTrigger>
            )
          })}
        </TabsList>

        {locked && <ClipLockNote locks={locks} />}
        <fieldset
          disabled={locked}
          inert={locked ? true : undefined}
          className={cn(
            'min-w-0',
            motionUsesFullHeight && 'flex min-h-0 flex-1 flex-col',
            locked && 'opacity-50',
          )}
        >
          {/* 1. Transform Tab */}
          <TabsContent value="transform" className="mt-2">
            {showTransformTab && (
              <div className="divide-y divide-border [&>*]:py-2.5 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
                {timingTab === 'transform' && timing}
                {primaryMulticamSequence && (
                  <div className="pb-2">
                    <Button
                      type="button"
                      variant="secondary"
                      size="sm"
                      className="h-7 w-full gap-1.5 text-xs"
                      data-testid="open-multicam-monitor-btn"
                      onClick={handleOpenMulticamMonitor}
                    >
                      <Grid2x2 className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                      <span className="truncate">{t('multicam.monitor.title')}</span>
                    </Button>
                  </div>
                )}
                <LayoutSection
                  items={layoutFillItems}
                  mediaTransformItems={mediaTransformItems}
                  canvas={canvas}
                  onTransformChange={handleTransformChange}
                  aspectLocked={aspectLocked}
                  onAspectLockToggle={handleAspectLockToggle}
                />
                <FollowSection items={layoutFillItems} canvas={canvas} />
                {hasVisualItems && <VideoSection items={selectedItems} />}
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
                {primaryVisualItem && <AutoOrientSection item={primaryVisualItem} />}
              </div>
            )}
          </TabsContent>

          {/* 2. Content Tab (contextual: Text, Shape, Subtitle, Gif, Lottie, Comp Controls) */}
          <TabsContent value="content" className="mt-2">
            {showContentTab && (
              <div className="divide-y divide-border [&>*]:py-2.5 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
                {selectedCompositionId && (
                  <CompositionSettingsSection compositionId={selectedCompositionId} />
                )}
                {hasCompositionItems && <CompositionControlsSection items={selectedItems} />}
                {hasTextItems && (
                  <Suspense fallback={null}>
                    <LazyTextContentSection
                      items={selectedItems} canvas={canvas} focusNewTitle={focusNewTitle}
                    />
                  </Suspense>
                )}
                {hasTextItems && (
                  <Suspense fallback={null}>
                    {isOnlyText ? (
                      <LazyTextStyleSection items={selectedItems} canvas={canvas} />
                    ) : (
                      <LazyTextEffectsSection items={selectedItems} canvas={canvas} />
                    )}
                  </Suspense>
                )}
                {hasShapeItems && <ShapeSection items={selectedItems} />}
                {hasShapeItems && <ShapeModifiersSection items={visualItems} />}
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

          {/* 3. Effects Tab */}
          <TabsContent value="effects" className="mt-2">
            {showEffectsTab && (
              <div className="space-y-2">
                {timingTab === 'effects' && timing}
                <div className="flex items-center justify-between gap-2 pb-1.5 border-b border-border/60">
                  <span className="min-w-0 truncate text-xs font-medium text-muted-foreground">
                    {t('editor.clipPanel.effectControls', { defaultValue: 'Effect Controls' })}
                  </span>
                  <button
                    type="button"
                    data-testid="browse-effects-presets-button"
                    onClick={handleBrowseEffects}
                    title={t('editor.clipPanel.browseEffectsAndPresets')}
                    className="inline-flex min-w-0 max-w-[65%] items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground hover:text-foreground hover:bg-secondary/60 transition-colors cursor-pointer"
                  >
                    <Search className="h-3 w-3 shrink-0" />
                    <span className="truncate">{t('editor.clipPanel.browseEffectsAndPresets')}</span>
                  </button>
                </div>
                {hasAdjustmentItems && (
                  <div className="px-2 py-1.5 text-xs text-muted-foreground bg-secondary/60 rounded border border-border">
                    {t('editor.clipPanel.adjustmentLayerHint')}
                  </div>
                )}
                {activeTab === 'effects' && hasActiveMotionBlurInSelection && (
                  <div
                    className="space-y-1.5 pb-2 border-b border-border/60"
                    data-testid="effects-tab-motion-blur"
                  >
                    <div className="text-xs font-medium text-muted-foreground">
                      {t('editor.clipPanel.timeAndMotionBlur', {
                        defaultValue: 'Time & Motion Blur',
                      })}
                    </div>
                    <MotionBlurRows items={visualItems} />
                  </div>
                )}
                <div className="divide-y divide-border [&>*]:py-2.5 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
                  <EffectsSection
                    items={visualItems}
                    onEditInColor={handleEditInColor}
                    onEditInWarp={handleEditInWarp}
                  />
                  <LooksSection items={videoItems} />
                  <LayerStylesSection items={selectedItems} />
                  <RotoKeyerSection items={visualItems} hideLumaKey />
                </div>
                {hasTextItems && !isOnlyText && <Separator />}
              </div>
            )}
          </TabsContent>

          {/* 4. 3D & VFX Tab (collapsible cards for compact <1x scroll) */}
          <TabsContent value="vfx3d" className="mt-2">
            {showVfx3dTab && (
              <div className="divide-y divide-border [&>*]:py-2.5 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
                <Scene3DSection items={sceneItems} />
                <ParticlesSection items={visualItems} />
                <VfxTrackingWarpSection items={visualItems} canvas={canvas} />
                <ExpressionControlsInspector items={selectedItems} />
              </div>
            )}
          </TabsContent>

          {/* Extension Tabs (after 3D & VFX) */}
          {extensionTabs.map((extTab) => (
            <TabsContent key={extTab.id} value={toExtensionTabValue(extTab.id)} className="mt-2">
              <div className="divide-y divide-border [&>*]:py-2.5 [&>*:first-child]:pt-0 [&>*:last-child]:pb-0">
                {extTab.sections.map((Section, index) => (
                  <Section key={index} items={selectedItems} />
                ))}
              </div>
            </TabsContent>
          ))}

          {/* 5. Motion Tab */}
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

          {/* 6. Audio Tab */}
          <TabsContent value="audio" className="space-y-2.5 mt-2">
            {showAudioTab && activeTab === 'audio' && (
              <Suspense fallback={null}>
                {timingTab === 'audio' && timing}
                <LazyAudioSection items={audioPanelItems} />
              </Suspense>
            )}
          </TabsContent>
        </fieldset>
      </Tabs>
    </div>
  )
})
