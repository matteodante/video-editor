import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Crop, RotateCcw, Video } from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { Button } from '@/components/ui/button'
import { useSpeedCurvePanelStore } from '@/studio/speed/panel'
import { MotionBlurRows } from '@/studio/motion-blur/ui/MotionBlurRows'
import { useSelectionStore } from '@/shared/state/selection'
import type {
  TimelineItem,
  VideoItem,
  AudioItem,
  CompositionItem,
  ImageItem,
  TextItem,
  ShapeItem,
} from '@/types/timeline'
import type { CropSettings } from '@/types/transform'
import type { ItemKeyframes } from '@/types/keyframe'
import {
  applyAutoKeyframeOperations,
  resetSpeedWithRipple,
  resolveEffectiveItemSpeed,
  setItemsSpeed,
  updateItem,
  updateItems,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { KeyedField } from '@/features/editor/deps/timeline-ui'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { clearCropPreview, useGizmoStore, useThrottledFrame } from '@/features/editor/deps/preview'
import {
  getAutoKeyframeOperation,
  getCropPropertyValue,
  type AutoKeyframeOperation,
  KeyframeToggle,
  resolveAnimatedCrop,
  useSessionEvaluatedItems,
} from '@/features/editor/deps/keyframes'
import { PropertySection, PropertyRow, SliderInput } from '../components'
import { demixValue, getMixedValue } from '../utils'
import {
  clampCropEdgePixels,
  cropPixelsToRatio,
  cropSignedPixelsToRatio,
  getCropSoftnessReferenceDimension,
  normalizeCropSettings,
} from '@/shared/utils/media-crop'

const MIN_SPEED = 0.1
const MAX_SPEED = 10.0
const CROP_STEP = 1
const CROP_TOLERANCE = 0.01
const CROP_EVAL_PROPERTIES = [
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
] as const

interface VideoSectionProps {
  items: TimelineItem[]
}

type CropEdge = 'left' | 'right' | 'top' | 'bottom'
type CropProperty = 'cropLeft' | 'cropRight' | 'cropTop' | 'cropBottom' | 'cropSoftness'
type CropDimensions = { width: number; height: number }
type PlaybackItem = VideoItem | CompositionItem
type CropItem = VideoItem | ImageItem | CompositionItem | TextItem | ShapeItem
type ResolvedCropState = {
  crop: CropSettings | undefined
  dimensions: CropDimensions
}

type CropControl = CropEdge | 'softness'

const CROP_EDGE_PROPERTY: Record<CropControl, CropProperty> = {
  left: 'cropLeft',
  right: 'cropRight',
  top: 'cropTop',
  bottom: 'cropBottom',
  softness: 'cropSoftness',
}

const OPPOSITE = { left: 'right', right: 'left', top: 'bottom', bottom: 'top' } as const

function getCropDimensions(item: CropItem): CropDimensions {
  if (item.type === 'composition') {
    return {
      width: Math.max(1, item.compositionWidth),
      height: Math.max(1, item.compositionHeight),
    }
  }
  if (item.type === 'video' || item.type === 'image') {
    return {
      width: Math.max(1, item.sourceWidth ?? item.transform?.width ?? DEFAULT_PROJECT_WIDTH),
      height: Math.max(1, item.sourceHeight ?? item.transform?.height ?? DEFAULT_PROJECT_HEIGHT),
    }
  }
  return {
    width: Math.max(1, item.transform?.width ?? DEFAULT_PROJECT_WIDTH),
    height: Math.max(1, item.transform?.height ?? DEFAULT_PROJECT_HEIGHT),
  }
}

function getSharedCropDimension(items: CropItem[], dimension: keyof CropDimensions): number {
  if (items.length === 0) return 1
  return Math.min(...items.map((item) => getCropDimensions(item)[dimension]))
}

function cropEdit(state: ResolvedCropState, edge: CropControl, value: number) {
  const { width, height } = state.dimensions
  if (edge === 'softness') {
    const dimension = Math.max(1, getCropSoftnessReferenceDimension(width, height))
    const pixels = Number.isFinite(value) ? Math.round(value) : 0
    return { pixels, ratio: cropSignedPixelsToRatio(pixels, dimension) }
  }
  const dimension = edge === 'left' || edge === 'right' ? width : height
  const pixels = clampCropEdgePixels(value, dimension, state.crop?.[OPPOSITE[edge]] ?? 0)
  return { pixels, ratio: cropPixelsToRatio(pixels, dimension) }
}

function getResolvedCropState(
  item: CropItem,
  currentFrame: number,
  itemKeyframes: ItemKeyframes | null | undefined,
): ResolvedCropState {
  const dimensions = getCropDimensions(item)
  return {
    dimensions,
    crop: resolveAnimatedCrop(
      item.crop,
      itemKeyframes ?? undefined,
      currentFrame - item.from,
      dimensions,
      currentFrame,
    ),
  }
}

function formatCropValue(value: number): string {
  return value.toFixed(0)
}

function getResolvedCropPropertyValue(
  state: ResolvedCropState | undefined,
  property: CropProperty,
): number | undefined {
  if (!state) return undefined
  return getCropPropertyValue(state.crop, property, state.dimensions)
}

function getCropPropertyValuesByItemId(
  items: CropItem[],
  statesByItem: ReadonlyMap<string, ResolvedCropState>,
  property: CropProperty,
): Record<string, number> {
  return Object.fromEntries(
    items.map((item) => [
      item.id,
      getResolvedCropPropertyValue(statesByItem.get(item.id), property) ?? 0,
    ]),
  )
}

export function VideoSection({ items }: VideoSectionProps) {
  const { t } = useTranslation()
  const currentFrame = useThrottledFrame()

  const setPropertiesPreviewNew = useGizmoStore((s) => s.setPropertiesPreviewNew)
  const clearPreview = useGizmoStore((s) => s.clearPreview)

  const videoItems = useMemo(
    () => items.filter((item): item is VideoItem => item.type === 'video'),
    [items],
  )

  const playbackItems = useMemo(
    () =>
      items.filter(
        (item): item is PlaybackItem => item.type === 'video' || item.type === 'composition',
      ),
    [items],
  )

  const cropItems = useMemo(
    () =>
      items.filter(
        (item): item is CropItem =>
          item.type === 'video' ||
          item.type === 'image' ||
          item.type === 'composition' ||
          item.type === 'text' ||
          (item.type === 'shape' && !item.isMask),
      ),
    [items],
  )
  const videoItemIds = useMemo(() => videoItems.map((item) => item.id), [videoItems])
  const cropItemIds = useMemo(() => cropItems.map((item) => item.id), [cropItems])

  const rateStretchableIds = useMemo(
    () =>
      items
        .filter(
          (item): item is VideoItem | AudioItem | CompositionItem =>
            item.type === 'video' || item.type === 'audio' || item.type === 'composition',
        )
        .map((item) => item.id),
    [items],
  )
  const compositionById = useCompositionsStore((s) => s.compositionById)
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const timelineFps = useTimelineSettingsStore((s) => s.fps)
  const allTimelineItems = useItemsStore((s) => s.items)

  const itemKeyframes = useKeyframesStore(
    useShallow(
      useCallback(
        (s) => cropItemIds.map((itemId) => s.keyframesByItemId[itemId] ?? null),
        [cropItemIds],
      ),
    ),
  )
  const keyframesByItemId = useMemo(() => {
    const map = new Map<string, (typeof itemKeyframes)[number]>()
    for (const [index, itemId] of cropItemIds.entries()) {
      map.set(itemId, itemKeyframes[index] ?? null)
    }
    return map
  }, [cropItemIds, itemKeyframes])

  const sessionEvaluatedById = useSessionEvaluatedItems(
    cropItemIds,
    currentFrame,
    CROP_EVAL_PROPERTIES,
  )

  const resolvedCropStatesByItem = useMemo(() => {
    void sessionEvaluatedById
    const map = new Map<string, ResolvedCropState>()
    for (const item of cropItems) {
      map.set(item.id, getResolvedCropState(item, currentFrame, keyframesByItemId.get(item.id)))
    }
    return map
  }, [cropItems, currentFrame, keyframesByItemId, sessionEvaluatedById])

  const speed = getMixedValue(
    playbackItems,
    (item) =>
      resolveEffectiveItemSpeed(item, compositionById, keyframesByItemId, {
        activeCompositionId,
        timelineFps,
        items: allTimelineItems,
      }),
    1,
  )
  const openSpeedCurvePanel = useSpeedCurvePanelStore((s) => s.open)
  const speedCurveTarget = items.length === 1 ? (items[0] ?? null) : null
  const speedCurveDisabledReason =
    items.length !== 1
      ? t('editor.speedCurve.selectOneClip', {
          defaultValue: 'Select one clip to edit its speed curve.',
        })
      : speedCurveTarget?.type === 'composition'
        ? t('editor.speedCurve.unsupportedComposition', {
            defaultValue: 'A compound clip cannot have a speed curve.',
          })
        : speedCurveTarget?.type !== 'video'
          ? t('editor.speedCurve.unsupportedKind', {
              defaultValue: 'This clip cannot have a speed curve.',
            })
          : speedCurveTarget.isReversed === true
            ? t('editor.speedCurve.unsupportedReversed', {
                defaultValue: 'A reversed clip cannot have a speed curve.',
              })
            : null
  const fadeIn = getMixedValue(videoItems, (item) => item.fadeIn, 0)
  const fadeOut = getMixedValue(videoItems, (item) => item.fadeOut, 0)
  const cropLeft = getMixedValue(
    cropItems,
    (item) => getResolvedCropPropertyValue(resolvedCropStatesByItem.get(item.id), 'cropLeft'),
    0,
  )
  const cropRight = getMixedValue(
    cropItems,
    (item) => getResolvedCropPropertyValue(resolvedCropStatesByItem.get(item.id), 'cropRight'),
    0,
  )
  const cropTop = getMixedValue(
    cropItems,
    (item) => getResolvedCropPropertyValue(resolvedCropStatesByItem.get(item.id), 'cropTop'),
    0,
  )
  const cropBottom = getMixedValue(
    cropItems,
    (item) => getResolvedCropPropertyValue(resolvedCropStatesByItem.get(item.id), 'cropBottom'),
    0,
  )
  const cropSoftness = getMixedValue(
    cropItems,
    (item) => getResolvedCropPropertyValue(resolvedCropStatesByItem.get(item.id), 'cropSoftness'),
    0,
  )
  const cropValuesByProperty = useMemo(
    () => ({
      cropLeft: getCropPropertyValuesByItemId(cropItems, resolvedCropStatesByItem, 'cropLeft'),
      cropRight: getCropPropertyValuesByItemId(cropItems, resolvedCropStatesByItem, 'cropRight'),
      cropTop: getCropPropertyValuesByItemId(cropItems, resolvedCropStatesByItem, 'cropTop'),
      cropBottom: getCropPropertyValuesByItemId(cropItems, resolvedCropStatesByItem, 'cropBottom'),
      cropSoftness: getCropPropertyValuesByItemId(
        cropItems,
        resolvedCropStatesByItem,
        'cropSoftness',
      ),
    }),
    [cropItems, resolvedCropStatesByItem],
  )

  const sharedSourceWidth = useMemo(() => getSharedCropDimension(cropItems, 'width'), [cropItems])
  const sharedSourceHeight = useMemo(() => getSharedCropDimension(cropItems, 'height'), [cropItems])
  const maxCropSoftness = useMemo(
    () =>
      Math.max(
        1,
        ...cropItems.map((item) => {
          const dimensions = getCropDimensions(item)
          return Math.max(1, getCropSoftnessReferenceDimension(dimensions.width, dimensions.height))
        }),
      ),
    [cropItems],
  )
  const [draftSpeed, setDraftSpeed] = useState<number | null>(null)

  const commitSpeedChange = useCallback(
    (newSpeed: number) => {
      setDraftSpeed(null)
      void setItemsSpeed(rateStretchableIds, newSpeed)
    },
    [rateStretchableIds],
  )

  const handleSpeedLiveChange = useCallback((newSpeed: number) => {
    const roundedSpeed = Math.round(newSpeed * 100) / 100
    setDraftSpeed(Math.max(MIN_SPEED, Math.min(MAX_SPEED, roundedSpeed)))
  }, [])

  const commitPreviewClear = useCallback(() => {
    queueMicrotask(() => clearPreview())
  }, [clearPreview])

  const handleFadeInLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { fadeIn: number }> = {}
      videoItemIds.forEach((id) => {
        previews[id] = { fadeIn: value }
      })
      setPropertiesPreviewNew(previews)
    },
    [setPropertiesPreviewNew, videoItemIds],
  )

  const handleFadeInChange = useCallback(
    (value: number) => {
      updateItems(videoItemIds.map((id) => ({ id, updates: { fadeIn: value } })))
      commitPreviewClear()
    },
    [videoItemIds, commitPreviewClear],
  )

  const handleFadeOutLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { fadeOut: number }> = {}
      videoItemIds.forEach((id) => {
        previews[id] = { fadeOut: value }
      })
      setPropertiesPreviewNew(previews)
    },
    [setPropertiesPreviewNew, videoItemIds],
  )

  const handleFadeOutChange = useCallback(
    (value: number) => {
      updateItems(videoItemIds.map((id) => ({ id, updates: { fadeOut: value } })))
      commitPreviewClear()
    },
    [videoItemIds, commitPreviewClear],
  )

  const liveCrops = useRef<Record<string, { crop: CropSettings }>>({})
  useEffect(
    () => () => {
      for (const [id, { crop }] of Object.entries(liveCrops.current)) clearCropPreview(id, crop)
    },
    [],
  )

  const previewCropEdge = useCallback(
    (edge: CropControl, value: number) => {
      const previews: typeof liveCrops.current = {}
      for (const item of cropItems) {
        const state = resolvedCropStatesByItem.get(item.id)
        if (!state) continue
        const { ratio } = cropEdit(state, edge, value)
        // Keep a concrete override even when dragging the last inset back to zero.
        previews[item.id] = { crop: { ...state.crop, [edge]: ratio, refit: item.crop?.refit } }
      }
      liveCrops.current = previews
      setPropertiesPreviewNew(previews)
    },
    [cropItems, resolvedCropStatesByItem, setPropertiesPreviewNew],
  )

  const commitCropEdge = useCallback(
    (edge: CropControl, value: number) => {
      const previews = liveCrops.current
      liveCrops.current = {}
      const apply = () => {
        const autoOps: AutoKeyframeOperation[] = []
        for (const item of cropItems) {
          const state = resolvedCropStatesByItem.get(item.id)
          if (!state) continue
          const { pixels, ratio } = cropEdit(state, edge, value)
          const operation = getAutoKeyframeOperation(
            item,
            keyframesByItemId.get(item.id) ?? undefined,
            CROP_EDGE_PROPERTY[edge],
            pixels,
            currentFrame,
          )
          if (operation) autoOps.push(operation)
          else updateItem(item.id, { crop: normalizeCropSettings({ ...item.crop, [edge]: ratio }) })
        }
        if (autoOps.length) applyAutoKeyframeOperations(autoOps)
      }
      try {
        if (cropItems.length > 1) {
          useSessionStore.getState().runInTransaction('crop-selection', { type: 'UPDATE_ITEM' }, apply)
        } else {
          apply()
        }
      } finally {
        for (const [id, { crop }] of Object.entries(previews)) clearCropPreview(id, crop)
      }
    },
    [cropItems, currentFrame, keyframesByItemId, resolvedCropStatesByItem],
  )

  const resetCropEdge = useCallback(
    (edge: CropEdge) => {
      const property = CROP_EDGE_PROPERTY[edge]
      const needsUpdate = cropItems.some((item) => {
        const cropState = resolvedCropStatesByItem.get(item.id)
        return Math.abs(getResolvedCropPropertyValue(cropState, property) ?? 0) > CROP_TOLERANCE
      })
      if (!needsUpdate) return
      commitCropEdge(edge, 0)
    },
    [commitCropEdge, cropItems, resolvedCropStatesByItem],
  )

  const resetCropSoftness = useCallback(() => {
    const needsUpdate = cropItems.some((item) => {
      const cropState = resolvedCropStatesByItem.get(item.id)
      return Math.abs(getResolvedCropPropertyValue(cropState, 'cropSoftness') ?? 0) > CROP_TOLERANCE
    })
    if (!needsUpdate) return
    commitCropEdge('softness', 0)
  }, [commitCropEdge, cropItems, resolvedCropStatesByItem])

  const handleResetSpeed = useCallback(() => {
    setDraftSpeed(null)
    void resetSpeedWithRipple(rateStretchableIds)
  }, [rateStretchableIds])

  const handleResetFadeIn = useCallback(() => {
    const tolerance = 0.01
    const currentItems = useItemsStore.getState().items
    const needsUpdate = currentItems.some(
      (item: TimelineItem) =>
        videoItemIds.includes(item.id) && ((item as VideoItem).fadeIn ?? 0) > tolerance,
    )
    if (needsUpdate) {
      updateItems(videoItemIds.map((id) => ({ id, updates: { fadeIn: 0 } })))
    }
  }, [videoItemIds])

  const handleResetFadeOut = useCallback(() => {
    const tolerance = 0.01
    const currentItems = useItemsStore.getState().items
    const needsUpdate = currentItems.some(
      (item: TimelineItem) =>
        videoItemIds.includes(item.id) && ((item as VideoItem).fadeOut ?? 0) > tolerance,
    )
    if (needsUpdate) {
      updateItems(videoItemIds.map((id) => ({ id, updates: { fadeOut: 0 } })))
    }
  }, [videoItemIds])

  if (cropItems.length === 0 && playbackItems.length === 0) return null

  return (
    <>
      {playbackItems.length > 0 && (
      <PropertySection title={t('editor.videoSection.playback')} icon={Video} defaultOpen={true}>
        <PropertyRow label={t('editor.videoSection.speed')}>
          <div className="flex items-center gap-1 w-full">
            <SliderInput
              data-testid="video-speed-slider"
              value={draftSpeed ?? speed}
              onChange={commitSpeedChange}
              onLiveChange={handleSpeedLiveChange}
              min={MIN_SPEED}
              max={MAX_SPEED}
              step={0.01}
              unit="x"
              className="flex-1 min-w-0"
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetSpeed}
              title={t('editor.videoSection.resetSpeed')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </div>
        </PropertyRow>

        <div className="pb-1">
          <Button
            variant="secondary"
            size="sm"
            className="h-6 w-full px-2 text-[11px]"
            disabled={speedCurveDisabledReason !== null}
            title={speedCurveDisabledReason ?? undefined}
            onClick={() => {
              if (!speedCurveTarget) return
              useSelectionStore.getState().setEditKeyframePanelOpen(false)
              openSpeedCurvePanel(speedCurveTarget.id)
            }}
          >
            {t('editor.videoSection.speedCurve', { defaultValue: 'Curve…' })}
          </Button>
        </div>

        <MotionBlurRows items={items} />

        {videoItems.length > 0 && (
          <>
            <PropertyRow label={t('editor.videoSection.fadeIn')}>
              <div className="flex items-center gap-1 w-full">
                <SliderInput
                  value={fadeIn}
                  onChange={handleFadeInChange}
                  onLiveChange={handleFadeInLiveChange}
                  min={0}
                  max={5}
                  step={0.1}
                  unit="s"
                  className="flex-1 min-w-0"
                />
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-7 w-7 flex-shrink-0"
                  onClick={handleResetFadeIn}
                  title={t('editor.videoSection.resetToZero')}
                >
                  <RotateCcw className="w-3.5 h-3.5" />
                </Button>
              </div>
            </PropertyRow>

            <PropertyRow label={t('editor.videoSection.fadeOut')}>
              <div className="flex items-center gap-1 w-full">
                <SliderInput
                  value={fadeOut}
                  onChange={handleFadeOutChange}
                  onLiveChange={handleFadeOutLiveChange}
                  min={0}
                  max={5}
                  step={0.1}
                  unit="s"
                  className="flex-1 min-w-0"
                />
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-7 w-7 flex-shrink-0"
                  onClick={handleResetFadeOut}
                  title={t('editor.videoSection.resetToZero')}
                >
                  <RotateCcw className="w-3.5 h-3.5" />
                </Button>
              </div>
            </PropertyRow>
          </>
        )}
      </PropertySection>
      )}

      {cropItems.length > 0 && (
      <PropertySection title={t('editor.videoSection.cropping')} icon={Crop} defaultOpen={true}>
        <PropertyRow label={t('editor.videoSection.cropLeft')}>
          <KeyedField itemIds={cropItemIds} property="cropLeft">
            <SliderInput
              value={cropLeft}
              onChange={(value) => commitCropEdge('left', value)}
              onLiveChange={(value) => previewCropEdge('left', value)}
              min={0}
              max={sharedSourceWidth}
              step={CROP_STEP}
              unit="px"
              formatValue={formatCropValue}
              formatInputValue={formatCropValue}
              className="flex-1 min-w-0"
            />
            <KeyframeToggle
              itemIds={cropItemIds}
              property="cropLeft"
              currentValue={demixValue(cropLeft, 0)}
              currentValuesByItemId={cropValuesByProperty.cropLeft}
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={() => resetCropEdge('left')}
              title={t('editor.videoSection.resetCropLeft')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </PropertyRow>

        <PropertyRow label={t('editor.videoSection.cropRight')}>
          <KeyedField itemIds={cropItemIds} property="cropRight">
            <SliderInput
              value={cropRight}
              onChange={(value) => commitCropEdge('right', value)}
              onLiveChange={(value) => previewCropEdge('right', value)}
              min={0}
              max={sharedSourceWidth}
              step={CROP_STEP}
              unit="px"
              formatValue={formatCropValue}
              formatInputValue={formatCropValue}
              className="flex-1 min-w-0"
            />
            <KeyframeToggle
              itemIds={cropItemIds}
              property="cropRight"
              currentValue={demixValue(cropRight, 0)}
              currentValuesByItemId={cropValuesByProperty.cropRight}
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={() => resetCropEdge('right')}
              title={t('editor.videoSection.resetCropRight')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </PropertyRow>

        <PropertyRow label={t('editor.videoSection.cropTop')}>
          <KeyedField itemIds={cropItemIds} property="cropTop">
            <SliderInput
              value={cropTop}
              onChange={(value) => commitCropEdge('top', value)}
              onLiveChange={(value) => previewCropEdge('top', value)}
              min={0}
              max={sharedSourceHeight}
              step={CROP_STEP}
              unit="px"
              formatValue={formatCropValue}
              formatInputValue={formatCropValue}
              className="flex-1 min-w-0"
            />
            <KeyframeToggle
              itemIds={cropItemIds}
              property="cropTop"
              currentValue={demixValue(cropTop, 0)}
              currentValuesByItemId={cropValuesByProperty.cropTop}
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={() => resetCropEdge('top')}
              title={t('editor.videoSection.resetCropTop')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </PropertyRow>

        <PropertyRow label={t('editor.videoSection.cropBottom')}>
          <KeyedField itemIds={cropItemIds} property="cropBottom">
            <SliderInput
              value={cropBottom}
              onChange={(value) => commitCropEdge('bottom', value)}
              onLiveChange={(value) => previewCropEdge('bottom', value)}
              min={0}
              max={sharedSourceHeight}
              step={CROP_STEP}
              unit="px"
              formatValue={formatCropValue}
              formatInputValue={formatCropValue}
              className="flex-1 min-w-0"
            />
            <KeyframeToggle
              itemIds={cropItemIds}
              property="cropBottom"
              currentValue={demixValue(cropBottom, 0)}
              currentValuesByItemId={cropValuesByProperty.cropBottom}
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={() => resetCropEdge('bottom')}
              title={t('editor.videoSection.resetCropBottom')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </PropertyRow>

        <PropertyRow label={t('editor.videoSection.softness')}>
          <KeyedField itemIds={cropItemIds} property="cropSoftness">
            <SliderInput
              value={cropSoftness}
              onChange={(value) => commitCropEdge('softness', value)}
              onLiveChange={(value) => previewCropEdge('softness', value)}
              min={-maxCropSoftness}
              max={maxCropSoftness}
              step={CROP_STEP}
              unit="px"
              formatValue={formatCropValue}
              formatInputValue={formatCropValue}
              className="flex-1 min-w-0"
            />
            <KeyframeToggle
              itemIds={cropItemIds}
              property="cropSoftness"
              currentValue={demixValue(cropSoftness, 0)}
              currentValuesByItemId={cropValuesByProperty.cropSoftness}
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={resetCropSoftness}
              title={t('editor.videoSection.resetSoftness')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </PropertyRow>
      </PropertySection>
      )}
    </>
  )
}
