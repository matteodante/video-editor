import type { CompositionSpace } from '../contexts/composition-space-context'

export interface ShapeSequenceContext {
  from: number
  parentFrom: number
  localFrame: number
}

export interface ShapeRenderScale {
  scaleX: number
  scaleY: number
  scale: number
}

export function resolveRenderScale(space: CompositionSpace | null | undefined): ShapeRenderScale {
  return {
    scaleX: space?.scaleX ?? 1,
    scaleY: space?.scaleY ?? 1,
    scale: space?.scale ?? 1,
  }
}

export function resolveShapeRelativeFrame(
  item: { from: number; _sequenceFrameOffset?: number },
  sequenceContext: ShapeSequenceContext | null | undefined,
): number {
  const sequenceFrameOffset =
    item._sequenceFrameOffset ??
    (sequenceContext ? item.from - (sequenceContext.from - sequenceContext.parentFrom) : 0)
  return (sequenceContext?.localFrame ?? 0) - sequenceFrameOffset
}

export interface ShapeTransformSize {
  width?: number
  height?: number
  aspectRatioLocked?: boolean
}

export interface ShapeGizmoSize {
  width: number
  height: number
  aspectRatioLocked?: boolean
}

export interface ShapeLayoutInput {
  item: { id: string; transform?: ShapeTransformSize | undefined }
  visualTransform: { width: number; height: number } | null
  itemPreviewTransform: ShapeTransformSize | undefined
  previewTransform: ShapeGizmoSize | null
  isGizmoPreviewActive: boolean
  renderScaleX: number
  renderScaleY: number
}

export interface ShapeSize {
  width: number
  height: number
}

function resolveBaseShapeSize(input: ShapeLayoutInput): ShapeSize {
  return {
    width:
      (input.visualTransform?.width ?? input.item.transform?.width ?? 200) * input.renderScaleX,
    height:
      (input.visualTransform?.height ?? input.item.transform?.height ?? 200) * input.renderScaleY,
  }
}

function resolvePreviewedShapeSize(
  preview: ShapeTransformSize,
  base: ShapeSize,
  renderScaleX: number,
  renderScaleY: number,
): ShapeSize {
  return {
    width: (preview.width ?? base.width / renderScaleX) * renderScaleX,
    height: (preview.height ?? base.height / renderScaleY) * renderScaleY,
  }
}

function resolveShapeSize(input: ShapeLayoutInput): ShapeSize {
  const base = resolveBaseShapeSize(input)
  if (input.visualTransform) return base

  if (input.itemPreviewTransform) {
    return resolvePreviewedShapeSize(
      input.itemPreviewTransform,
      base,
      input.renderScaleX,
      input.renderScaleY,
    )
  }

  if (input.isGizmoPreviewActive && input.previewTransform) {
    return {
      width: input.previewTransform.width * input.renderScaleX,
      height: input.previewTransform.height * input.renderScaleY,
    }
  }

  return base
}

function resolveShapeAspectLocked(input: ShapeLayoutInput): boolean {
  if (input.itemPreviewTransform?.aspectRatioLocked !== undefined) {
    return input.itemPreviewTransform.aspectRatioLocked
  }

  if (input.isGizmoPreviewActive && input.previewTransform?.aspectRatioLocked !== undefined) {
    return input.previewTransform.aspectRatioLocked
  }

  return input.item.transform?.aspectRatioLocked ?? true
}

export interface ShapeScaleStyle {
  baseSize: number
  scaleStyle: React.CSSProperties
}

function resolveShapeScaleStyle(
  width: number,
  height: number,
  aspectLocked: boolean,
): ShapeScaleStyle {
  const baseSize = Math.min(width, height)
  const scaleX = aspectLocked ? 1 : width / baseSize
  const scaleY = aspectLocked ? 1 : height / baseSize
  if (scaleX === 1 && scaleY === 1) return { baseSize, scaleStyle: {} }

  return { baseSize, scaleStyle: { transform: `scale(${scaleX}, ${scaleY})` } }
}

export interface ShapeLayout extends ShapeSize, ShapeScaleStyle {}

export function resolveShapeLayout(
  input: Omit<ShapeLayoutInput, 'isGizmoPreviewActive'> & {
    activeGizmo: { itemId: string } | null
  },
): ShapeLayout {
  const isGizmoPreviewActive =
    input.activeGizmo?.itemId === input.item.id && input.previewTransform !== null
  const layoutInput: ShapeLayoutInput = { ...input, isGizmoPreviewActive }
  const { width, height } = resolveShapeSize(layoutInput)
  const { baseSize, scaleStyle } = resolveShapeScaleStyle(
    width,
    height,
    resolveShapeAspectLocked(layoutInput),
  )
  return { width, height, baseSize, scaleStyle }
}
