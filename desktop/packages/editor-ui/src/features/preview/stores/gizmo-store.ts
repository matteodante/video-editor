import { create } from 'zustand'
import type { BoundingBox, GizmoState, GizmoHandle, Transform, Point } from '../types/gizmo'
import type { ItemEffect } from '@/types/effects'
import type { ShapeItem, TimelineItem } from '@/types/timeline'
import type { CropSettings } from '@/types/transform'
import { calculateTransform, resizeAroundPivot } from '../utils/transform-calculations'
import { applySnapping, applyScaleSnapping, type SnapLine } from '../utils/canvas-snap-utils'

type ColorGradeComparisonMode = 'off' | 'before' | 'split'

const DEFAULT_COLOR_GRADE_SPLIT_POSITION = 0.5
const MIN_COLOR_GRADE_SPLIT_POSITION = 0.05
const MAX_COLOR_GRADE_SPLIT_POSITION = 0.95
let nextGizmoInteractionId = 1

function createGizmoInteractionId(): number {
  const interactionId = nextGizmoInteractionId
  nextGizmoInteractionId += 1
  return interactionId
}

function clampColorGradeSplitPosition(position: number): number {
  if (!Number.isFinite(position)) return DEFAULT_COLOR_GRADE_SPLIT_POSITION
  return Math.max(
    MIN_COLOR_GRADE_SPLIT_POSITION,
    Math.min(MAX_COLOR_GRADE_SPLIT_POSITION, position),
  )
}

interface LottiePreview {
  colorOverrides?: Record<string, string>
  textOverrides?: Record<string, string>
  slotOverrides?: Record<string, number | [number, number]>
}

type ShapePreviewProperty =
  | 'shapeType'
  | 'fillColor'
  | 'fillEnabled'
  | 'fillType'
  | 'gradientStartColor'
  | 'gradientEndColor'
  | 'gradientAngle'
  | 'strokeColor'
  | 'strokeWidth'
  | 'strokeEnabled'
  | 'strokeLineCap'
  | 'strokeLineJoin'
  | 'strokeMiterLimit'
  | 'trimPathStart'
  | 'trimPathEnd'
  | 'trimPathOffset'
  | 'taperStartWidth'
  | 'taperEndWidth'
  | 'taperStartLength'
  | 'taperEndLength'
  | 'cornerRadius'
  | 'direction'
  | 'points'
  | 'innerRadius'
  | 'pathClosed'
  | 'maskFeather'
  | 'maskOpacity'

export interface ItemPropertiesPreview extends Partial<Pick<ShapeItem, ShapePreviewProperty>> {
  fadeIn?: number
  fadeOut?: number
  crop?: CropSettings
  volume?: number
  audioFadeIn?: number
  audioFadeOut?: number
  audioFadeInCurve?: number
  audioFadeOutCurve?: number
  audioFadeInCurveX?: number
  audioFadeOutCurveX?: number
  audioPitchSemitones?: number
  audioPitchCents?: number
  audioEqOutputGainDb?: number
  audioEqBand1Enabled?: boolean
  audioEqBand1Type?: import('@/types/audio').AudioEqBand1Type
  audioEqBand1FrequencyHz?: number
  audioEqBand1GainDb?: number
  audioEqBand1Q?: number
  audioEqBand1SlopeDbPerOct?: 6 | 12 | 18 | 24
  audioEqLowCutEnabled?: boolean
  audioEqLowCutFrequencyHz?: number
  audioEqLowCutSlopeDbPerOct?: 6 | 12 | 18 | 24
  audioEqLowEnabled?: boolean
  audioEqLowType?: import('@/types/audio').AudioEqInnerBandType
  audioEqLowGainDb?: number
  audioEqLowFrequencyHz?: number
  audioEqLowQ?: number
  audioEqLowMidEnabled?: boolean
  audioEqLowMidType?: import('@/types/audio').AudioEqInnerBandType
  audioEqLowMidGainDb?: number
  audioEqLowMidFrequencyHz?: number
  audioEqLowMidQ?: number
  audioEqMidGainDb?: number
  audioEqHighMidEnabled?: boolean
  audioEqHighMidType?: import('@/types/audio').AudioEqInnerBandType
  audioEqHighMidGainDb?: number
  audioEqHighMidFrequencyHz?: number
  audioEqHighMidQ?: number
  audioEqHighEnabled?: boolean
  audioEqHighType?: import('@/types/audio').AudioEqInnerBandType
  audioEqHighGainDb?: number
  audioEqHighFrequencyHz?: number
  audioEqHighQ?: number
  audioEqBand6Enabled?: boolean
  audioEqBand6Type?: import('@/types/audio').AudioEqBand6Type
  audioEqBand6FrequencyHz?: number
  audioEqBand6GainDb?: number
  audioEqBand6Q?: number
  audioEqBand6SlopeDbPerOct?: 6 | 12 | 18 | 24
  audioEqHighCutEnabled?: boolean
  audioEqHighCutFrequencyHz?: number
  audioEqHighCutSlopeDbPerOct?: 6 | 12 | 18 | 24
  text?: string
  textSpans?: import('@/types/timeline').TextSpan[]
  fontSize?: number
  letterSpacing?: number
  lineHeight?: number
  color?: string
  backgroundColor?: string
  backgroundRadius?: number
  textPadding?: number
  textShadow?: {
    offsetX: number
    offsetY: number
    blur: number
    color: string
  }
  stroke?: {
    width: number
    color: string
  }
}

export interface ItemPreview {
  transform?: Partial<Transform>
  properties?: ItemPropertiesPreview
  effects?: ItemEffect[]
  lottie?: LottiePreview
}

interface GizmoPresentationHandoff {
  interactionId: number
  mode: GizmoState['mode']
  itemId: string
  startTransform: Transform
  finalTransform: Transform
}

interface GizmoStoreState {
  activeGizmo: GizmoState | null
  previewTransform: Transform | null
  presentationHandoff: GizmoPresentationHandoff | null
  canvasSize: { width: number; height: number }
  canvasScale: number
  snapLines: SnapLine[]
  snappingEnabled: boolean
  otherItemBounds: BoundingBox[]
  preview: Record<string, ItemPreview> | null
  canvasBackgroundPreview: string | null
  colorGradeBypassed: boolean
  colorGradeComparisonMode: ColorGradeComparisonMode
  colorGradeSplitPosition: number
}

interface GizmoStoreActions {
  setCanvasSize: (width: number, height: number) => void

  setCanvasScale: (scale: number) => void

  setSnappingEnabled: (enabled: boolean) => void

  setOtherItemBounds: (bounds: BoundingBox[]) => void

  startTranslate: (
    itemId: string,
    startPoint: Point,
    transform: Transform,
    strokeWidth?: number,
    itemType?: TimelineItem['type'],
  ) => number

  startScale: (
    itemId: string,
    handle: GizmoHandle,
    startPoint: Point,
    transform: Transform,
    itemType?: TimelineItem['type'],
    aspectRatioLocked?: boolean,
    strokeWidth?: number,
  ) => number

  startAnchor: (itemId: string, startPoint: Point, transform: Transform) => number

  startRotate: (
    itemId: string,
    startPoint: Point,
    transform: Transform,
    strokeWidth?: number,
    itemType?: TimelineItem['type'],
  ) => number

  updateInteraction: (
    currentPoint: Point,
    shiftKey: boolean,
    ctrlKey?: boolean,
    altKey?: boolean,
  ) => void

  endInteraction: () => Transform | null

  clearInteraction: (expectedInteractionId?: number) => void

  completePresentationHandoff: (interactionId: number) => void

  cancelInteraction: () => void

  setSnapLines: (lines: SnapLine[]) => void

  setPreview: (previews: Record<string, ItemPreview>) => void

  replaceItemPreview: (itemId: string, preview: ItemPreview | null) => void

  setTransformPreview: (transforms: Record<string, Partial<Transform>>) => void

  setPropertiesPreviewNew: (properties: Record<string, ItemPropertiesPreview>) => void

  setEffectsPreviewNew: (effects: Record<string, ItemEffect[]>) => void

  setLottiePreviewNew: (itemId: string, lottie: LottiePreview | null) => void

  toggleColorGradeBypass: () => void

  setColorGradeComparisonMode: (mode: ColorGradeComparisonMode) => void

  setColorGradeSplitPosition: (position: number) => void

  clearPreview: () => void

  clearPreviewForItems: (itemIds: string[]) => void

  setCanvasBackgroundPreview: (color: string) => void

  clearCanvasBackgroundPreview: () => void
}

export const useGizmoStore = create<GizmoStoreState & GizmoStoreActions>((set, get) => ({
  activeGizmo: null,
  previewTransform: null,
  presentationHandoff: null,
  canvasSize: { width: 1920, height: 1080 },
  canvasScale: 1,
  snapLines: [],
  snappingEnabled: true,
  otherItemBounds: [],
  preview: null,
  canvasBackgroundPreview: null,
  colorGradeBypassed: false,
  colorGradeComparisonMode: 'off',
  colorGradeSplitPosition: DEFAULT_COLOR_GRADE_SPLIT_POSITION,

  setCanvasSize: (width, height) => set({ canvasSize: { width, height } }),

  setCanvasScale: (scale) => set({ canvasScale: scale > 0 ? scale : 1 }),

  setSnappingEnabled: (enabled) => set({ snappingEnabled: enabled }),

  setOtherItemBounds: (bounds) => set({ otherItemBounds: bounds }),

  startTranslate: (itemId, startPoint, transform, strokeWidth, itemType) => {
    const interactionId = createGizmoInteractionId()
    set({
      activeGizmo: {
        interactionId,
        mode: 'translate',
        activeHandle: null,
        startPoint,
        startTransform: { ...transform },
        currentPoint: startPoint,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        itemId,
        itemType,
        strokeWidth,
      },
      previewTransform: { ...transform },
      presentationHandoff: null,
      snapLines: [],
    })
    return interactionId
  },

  startScale: (itemId, handle, startPoint, transform, itemType, aspectRatioLocked, strokeWidth) => {
    const interactionId = createGizmoInteractionId()
    set({
      activeGizmo: {
        interactionId,
        mode: 'scale',
        activeHandle: handle,
        startPoint,
        startTransform: { ...transform },
        currentPoint: startPoint,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        itemId,
        itemType,
        aspectRatioLocked,
        strokeWidth,
      },
      previewTransform: { ...transform },
      presentationHandoff: null,
      snapLines: [],
    })
    return interactionId
  },

  startAnchor: (itemId, startPoint, transform) => {
    const interactionId = createGizmoInteractionId()
    set({
      activeGizmo: {
        interactionId,
        mode: 'anchor',
        activeHandle: null,
        startPoint,
        startTransform: { ...transform },
        currentPoint: startPoint,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        itemId,
      },
      previewTransform: { ...transform },
      presentationHandoff: null,
      snapLines: [],
    })
    return interactionId
  },

  startRotate: (itemId, startPoint, transform, strokeWidth, itemType) => {
    const interactionId = createGizmoInteractionId()
    set({
      activeGizmo: {
        interactionId,
        mode: 'rotate',
        activeHandle: 'rotate',
        startPoint,
        startTransform: { ...transform },
        currentPoint: startPoint,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        itemId,
        itemType,
        strokeWidth,
      },
      previewTransform: { ...transform },
      presentationHandoff: null,
      snapLines: [],
    })
    return interactionId
  },

  updateInteraction: (currentPoint, shiftKey, ctrlKey = false, altKey = false) => {
    const { activeGizmo, canvasSize, canvasScale, snappingEnabled, otherItemBounds } = get()
    if (!activeGizmo) return
    const { startPoint, startTransform } = activeGizmo
    const previousRotation = get().previewTransform?.rotation ?? startTransform.rotation
    if (currentPoint.x === startPoint.x && currentPoint.y === startPoint.y &&
        (activeGizmo.mode !== 'rotate' || Math.abs(previousRotation - startTransform.rotation) < 180)) {
      set({ previewTransform: { ...startTransform }, snapLines: [] })
      return
    }

    const isEdgeHandle =
      activeGizmo.mode === 'scale' &&
      (activeGizmo.activeHandle === 'n' ||
        activeGizmo.activeHandle === 's' ||
        activeGizmo.activeHandle === 'e' ||
        activeGizmo.activeHandle === 'w')
    let aspectLocked: boolean
    if (isEdgeHandle) {
      aspectLocked = false
    } else if (activeGizmo.aspectRatioLocked !== undefined) {
      aspectLocked = activeGizmo.aspectRatioLocked
    } else {
      const isTextOrShape = activeGizmo.itemType === 'text' || activeGizmo.itemType === 'shape'
      aspectLocked = !isTextOrShape
    }
    const effectiveAspectLocked = shiftKey ? !aspectLocked : aspectLocked

    let newTransform = calculateTransform(
      activeGizmo,
      currentPoint,
      !effectiveAspectLocked,
      canvasSize.width,
      canvasSize.height,
      ctrlKey,
      previousRotation,
    )

    if (activeGizmo.mode === 'anchor') {
      // The centre correction keeps the image stationary. Snapping either component
      // of it independently would translate the image as the pivot is dragged.
      set({ activeGizmo: { ...activeGizmo, currentPoint }, previewTransform: newTransform })
      return
    }

    const { snapLines: currentSnapLines } = get()
    const raw = newTransform
    const resize = (width: number, height: number) => resizeAroundPivot(
      startTransform,
      activeGizmo.activeHandle!,
      raw.width === startTransform.width ? raw.width : width,
      raw.height === startTransform.height ? raw.height : height,
      ctrlKey,
    )
    let snapLines: SnapLine[] = []
    const strokeExpansion = activeGizmo.strokeWidth ?? 0
    if (snappingEnabled && !altKey && activeGizmo.mode === 'rotate') {
      const step = 15
      const snapped = Math.round(newTransform.rotation / step) * step
      newTransform = { ...newTransform, rotation: snapped }
    } else if (snappingEnabled && !altKey && activeGizmo.mode !== 'rotate') {
      const snapResult =
        activeGizmo.mode === 'translate'
          ? applySnapping(
              newTransform,
              canvasSize.width,
              canvasSize.height,
              currentSnapLines,
              strokeExpansion,
              canvasScale,
              otherItemBounds,
            )
          : applyScaleSnapping(
              newTransform,
              canvasSize.width,
              canvasSize.height,
              currentSnapLines,
              strokeExpansion,
              canvasScale,
              effectiveAspectLocked,
              resize,
            )
      newTransform = snapResult.transform
      snapLines = snapResult.snapLines
      if (activeGizmo.mode === 'translate') {
        if (raw.x === startTransform.x) {
          newTransform.x = raw.x
          snapLines = snapLines.filter((line) => line.type !== 'vertical')
        }
        if (raw.y === startTransform.y) {
          newTransform.y = raw.y
          snapLines = snapLines.filter((line) => line.type !== 'horizontal')
        }
      }
    } else if (activeGizmo.mode === 'scale') {
      newTransform = resize(Math.round(raw.width), Math.round(raw.height))
    } else if (activeGizmo.mode !== 'rotate') {
      newTransform = {
        ...newTransform,
        x: newTransform.x === startTransform.x ? startTransform.x : Math.round(newTransform.x),
        y: newTransform.y === startTransform.y ? startTransform.y : Math.round(newTransform.y),
      }
    }

    if (activeGizmo.mode === 'scale' && !effectiveAspectLocked) {
      newTransform = { ...newTransform, aspectRatioLocked: false }
    }

    set({
      activeGizmo: { ...activeGizmo, currentPoint, shiftKey, ctrlKey, altKey },
      previewTransform: newTransform,
      snapLines,
    })
  },

  endInteraction: () => {
    const { previewTransform } = get()
    return previewTransform
  },

  clearInteraction: (expectedInteractionId) => {
    const state = get()
    if (
      expectedInteractionId !== undefined &&
      state.activeGizmo?.interactionId !== expectedInteractionId
    ) {
      return
    }
    const activeGizmo = state.activeGizmo
    const finalTransform = state.previewTransform
    set({
      activeGizmo: null,
      previewTransform: null,
      presentationHandoff:
        activeGizmo && finalTransform
          ? {
              interactionId: activeGizmo.interactionId,
              mode: activeGizmo.mode,
              itemId: activeGizmo.itemId,
              startTransform: activeGizmo.startTransform,
              finalTransform,
            }
          : null,
      snapLines: [],
    })
  },

  completePresentationHandoff: (interactionId) => {
    if (get().presentationHandoff?.interactionId !== interactionId) return
    set({ presentationHandoff: null })
  },

  cancelInteraction: () =>
    set({
      activeGizmo: null,
      previewTransform: null,
      presentationHandoff: null,
      snapLines: [],
    }),

  setSnapLines: (lines) => set({ snapLines: lines }),

  setPreview: (previews) => {
    const current = get().preview ?? {}
    const merged: Record<string, ItemPreview> = { ...current }
    for (const [itemId, itemPreview] of Object.entries(previews)) {
      merged[itemId] = {
        ...merged[itemId],
        ...itemPreview,
        transform: itemPreview.transform
          ? { ...merged[itemId]?.transform, ...itemPreview.transform }
          : merged[itemId]?.transform,
        properties: itemPreview.properties
          ? { ...merged[itemId]?.properties, ...itemPreview.properties }
          : merged[itemId]?.properties,
      }
    }
    set({ preview: merged })
  },

  replaceItemPreview: (itemId, itemPreview) => {
    const next = { ...(get().preview ?? {}) }
    if (itemPreview) next[itemId] = itemPreview
    else delete next[itemId]
    set({ preview: Object.keys(next).length > 0 ? next : null })
  },

  setTransformPreview: (transforms) => {
    const current = get().preview ?? {}
    const merged: Record<string, ItemPreview> = { ...current }
    for (const [itemId, transform] of Object.entries(transforms)) {
      merged[itemId] = {
        ...merged[itemId],
        transform: { ...merged[itemId]?.transform, ...transform },
      }
    }
    set({ preview: merged })
  },

  setPropertiesPreviewNew: (properties) => {
    const current = get().preview ?? {}
    const merged: Record<string, ItemPreview> = { ...current }
    for (const [itemId, props] of Object.entries(properties)) {
      merged[itemId] = {
        ...merged[itemId],
        properties: { ...merged[itemId]?.properties, ...props },
      }
    }
    set({ preview: merged })
  },

  setEffectsPreviewNew: (effects) => {
    const current = get().preview ?? {}
    const merged: Record<string, ItemPreview> = { ...current }
    for (const [itemId, effectList] of Object.entries(effects)) {
      merged[itemId] = {
        ...merged[itemId],
        effects: effectList,
      }
    }
    set({ preview: merged })
  },

  setLottiePreviewNew: (itemId, lottie) => {
    const current = get().preview ?? {}
    const existing = current[itemId]
    if (lottie === null) {
      if (!existing?.lottie) return
      const { lottie: _dropped, ...rest } = existing
      set({ preview: { ...current, [itemId]: rest } })
      return
    }
    set({ preview: { ...current, [itemId]: { ...existing, lottie } } })
  },

  toggleColorGradeBypass: () =>
    set((state) => {
      const nextMode: ColorGradeComparisonMode =
        state.colorGradeComparisonMode === 'before' || state.colorGradeBypassed ? 'off' : 'before'
      return {
        colorGradeBypassed: nextMode !== 'off',
        colorGradeComparisonMode: nextMode,
      }
    }),

  setColorGradeComparisonMode: (mode) =>
    set({
      colorGradeBypassed: mode !== 'off',
      colorGradeComparisonMode: mode,
    }),

  setColorGradeSplitPosition: (position) =>
    set({ colorGradeSplitPosition: clampColorGradeSplitPosition(position) }),

  clearPreview: () => set({ preview: null }),

  clearPreviewForItems: (itemIds) => {
    const current = get().preview
    if (!current) return
    const updated = { ...current }
    for (const id of itemIds) {
      delete updated[id]
    }
    set({ preview: Object.keys(updated).length > 0 ? updated : null })
  },

  setCanvasBackgroundPreview: (color) => set({ canvasBackgroundPreview: color }),

  clearCanvasBackgroundPreview: () => set({ canvasBackgroundPreview: null }),
}))
