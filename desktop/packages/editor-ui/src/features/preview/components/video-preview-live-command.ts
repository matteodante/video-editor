import type { EditorCommand } from '@editor/host-bridge'
import { resolveCornerPinTargetRect, withCornerPinReferenceSize } from '@/features/preview/deps/composition-runtime'
import {
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
} from '@/features/preview/deps/timeline-store'
import { useProjectStore } from '@/features/preview/deps/projects-contract'
import { usePlaybackStore } from '@/shared/state/playback'
import { useCornerPinStore } from '@/features/preview/stores/corner-pin-store'
import { useGizmoStore } from '@/features/preview/stores/gizmo-store'
import { useMaskEditorStore } from '@/features/preview/stores/mask-editor-store'
import { resolveGizmoWorldPreviewAsLocal } from '@/features/preview/utils/gizmo-world-preview'
import { resolveVideoPreviewSeekFrame } from '../utils/preview-scrub'

const LIVE_TRANSFORM_KEYS = new Set([
  'x',
  'y',
  'width',
  'height',
  'anchorX',
  'anchorY',
  'rotation',
  'opacity',
  'cornerRadius',
])

const CROP_KEYFRAME_LANES = new Set([
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
])

export interface LivePreviewCommandResult {
  readonly command: EditorCommand
  readonly draggedAt: { readonly id: string; readonly x?: number; readonly y?: number } | null
}

/**
 * Builds a minimal typed `EditorCommand` (`patchItems` / `batch`) for active 60 Hz interactive
 * canvas drags (transform/group gizmos, crop, corner pin, mask vertices, spatial effect handles)
 * without assembling or diffing the full project document.
 */
export function buildLivePreviewCommand(
  compositionId: string | null | undefined,
): LivePreviewCommandResult | null {
  const project = useProjectStore.getState().currentProject
  if (!project) return null
  const gizmo = useGizmoStore.getState()
  const cornerPin = useCornerPinStore.getState()
  const mask = useMaskEditorStore.getState()

  const affectedIds = new Set<string>()
  if (gizmo.activeGizmo?.itemId && gizmo.previewTransform) {
    affectedIds.add(gizmo.activeGizmo.itemId)
  }
  if (gizmo.preview) {
    for (const id of Object.keys(gizmo.preview)) {
      affectedIds.add(id)
    }
  }
  if (cornerPin.editingItemId && cornerPin.previewCornerPin) {
    affectedIds.add(cornerPin.editingItemId)
  }
  if (mask.editingItemId && mask.previewVertices) {
    affectedIds.add(mask.editingItemId)
  }
  if (affectedIds.size === 0) return null

  const itemsState = useItemsStore.getState()
  const keyframesById = useKeyframesStore.getState().keyframesByItemId
  const activeComp = compositionId
    ? useCompositionsStore.getState().compositionById[compositionId]
    : undefined
  const metaWidth = activeComp?.width || project.metadata.width
  const metaHeight = activeComp?.height || project.metadata.height
  const metaFps = activeComp?.fps || project.metadata.fps
  const resolvedFrame = resolveVideoPreviewSeekFrame(usePlaybackStore.getState())

  const patches: Record<string, unknown>[] = []
  const preCommands: EditorCommand[] = []
  const activeId = gizmo.activeGizmo?.itemId
  let draggedAt: LivePreviewCommandResult['draggedAt'] = null

  for (const id of affectedIds) {
    const source = itemsState.itemById[id]
    if (!source) return null

    const preview = gizmo.preview?.[id]
    let transform = preview?.transform
    if (!transform && activeId === id && gizmo.previewTransform) {
      const resolved = resolveGizmoWorldPreviewAsLocal({
        itemId: id,
        worldPreviewTransform: gizmo.previewTransform,
        canvas: { width: metaWidth, height: metaHeight, fps: metaFps },
        frame: resolvedFrame,
        getItem: (lookupId) => itemsState.itemById[lookupId],
        getKeyframes: (lookupId) => keyframesById[lookupId],
        getLocalPreviewTransform: (lookupId) => useGizmoStore.getState().preview?.[lookupId]?.transform,
      })
      transform =
        gizmo.previewTransform.aspectRatioLocked !== undefined
          ? { ...resolved, aspectRatioLocked: gizmo.previewTransform.aspectRatioLocked }
          : resolved
    }

    const pin = cornerPin.editingItemId === id ? cornerPin.previewCornerPin : null
    const vertices = mask.editingItemId === id ? mask.previewVertices : null
    const effects = preview?.effects

    const entry: Record<string, unknown> = { id }
    const livePreview: Record<string, unknown> = {}

    if (preview?.properties) {
      for (const [k, v] of Object.entries(preview.properties)) {
        entry[k] = v === undefined ? null : v
      }
      if ('crop' in preview.properties) {
        const itemKf = keyframesById[id]
        if (itemKf) {
          for (const prop of itemKf.properties) {
            if (CROP_KEYFRAME_LANES.has(prop.property) && prop.keyframes.length > 0) {
              preCommands.push({
                op: 'clearKeyframeLane',
                composition_id: compositionId ?? null,
                item_id: id,
                property: prop.property,
              })
            }
          }
        }
      }
    }

    if (source.type === 'lottie' && preview?.lottie) {
      for (const [k, v] of Object.entries(preview.lottie)) {
        entry[k] = v === undefined ? null : v
      }
    }

    if (pin) {
      const baseW = transform?.width ?? source.transform?.width ?? metaWidth
      const baseH = transform?.height ?? source.transform?.height ?? metaHeight
      const effectiveCrop =
        preview?.properties && 'crop' in preview.properties
          ? preview.properties.crop
          : source.type === 'video' || source.type === 'image'
            ? source.crop
            : undefined
      const targetRect = resolveCornerPinTargetRect(
        baseW,
        baseH,
        source.type === 'video' || source.type === 'image'
          ? { sourceWidth: source.sourceWidth, sourceHeight: source.sourceHeight, crop: effectiveCrop }
          : undefined,
      )
      entry.cornerPin = withCornerPinReferenceSize(pin, targetRect.width, targetRect.height)
    }

    if (vertices) {
      entry.pathVertices = vertices
      livePreview.pathVertices = vertices
    }
    if (effects) {
      entry.effects = effects
      livePreview.effects = effects
    }
    if (transform) {
      const liveTransform: Record<string, unknown> = {}
      for (const [key, value] of Object.entries(transform)) {
        if (LIVE_TRANSFORM_KEYS.has(key) && typeof value === 'number') {
          liveTransform[key] = value
        }
      }
      if (typeof transform.aspectRatioLocked === 'boolean') {
        liveTransform.aspectRatioLocked = transform.aspectRatioLocked
      }
      livePreview.transform = liveTransform
      if (activeId === id || (!activeId && draggedAt === null)) {
        draggedAt = {
          id,
          x: typeof liveTransform.x === 'number' ? liveTransform.x : source.transform?.x,
          y: typeof liveTransform.y === 'number' ? liveTransform.y : source.transform?.y,
        }
      }
    }

    if (Object.keys(livePreview).length > 0) {
      entry.livePreview = livePreview
    }
    patches.push(entry)
  }

  const patchCommand: EditorCommand = {
    op: 'patchItems',
    composition_id: compositionId ?? null,
    patches_json: JSON.stringify(patches),
    repair_transitions: false,
  }
  const command: EditorCommand =
    preCommands.length > 0
      ? {
          op: 'batch',
          composition_id: compositionId ?? null,
          commands: [...preCommands, patchCommand],
        }
      : patchCommand

  return { command, draggedAt }
}
