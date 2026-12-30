import { memo, useCallback, useEffect, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Box } from 'lucide-react'
import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import type { AnimatableProperty } from '@/types/keyframe'
import { usePlaybackStore } from '@/shared/state/playback'
import { PropertySection } from '../components'
import {
  serializeItemPatchesForSession,
  useCompositionNavigationStore,
  useKeyframesStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { useSentValue } from '../../../hooks/use-sent-value'
import { KeyframeToggle } from '@/features/editor/deps/keyframes'
import { compositionHas3d } from './composition-3d'
import { applySceneCommand } from '../../scene3d/scene-number'
import { resolveLatestItemRecord } from './item-patch'
import {
  Scene3DInspector,
  transform3dEdit,
  showSceneEdit,
  storeSceneEdit,
  rotationZProperty,
  transform3dAtPlayhead,
  useIsLayoutOutdated,
  useScene3DViewportStore,
  type Transform3DState,
} from '@/features/editor/deps/preview'
import {
  ExtrusionInspector,
  GltfMaterialPanel,
  LayerMaterialInspector,
  SceneControls,
  createDefaultGltfModel,
  hydrateExtrusionFromRecord,
  hydrateLayerMaterial3DFromRecord,
  normalizeGltfModel,
  supportsLayerMaterial3D,
  type ExtrusionSettingsState,
  type GltfModelState,
  type LayerMaterial3DState,
  type RgbaColor,
} from '../../scene3d'

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function asRgba(raw: unknown, fallback: RgbaColor): [number, number, number, number] {
  if (
    Array.isArray(raw) &&
    raw.length >= 4 &&
    typeof raw[0] === 'number' &&
    typeof raw[1] === 'number' &&
    typeof raw[2] === 'number' &&
    typeof raw[3] === 'number'
  ) {
    return [raw[0], raw[1], raw[2], raw[3]]
  }
  return [fallback[0], fallback[1], fallback[2], fallback[3]]
}

function asFiniteNumber(raw: unknown, fallback: number): number {
  return typeof raw === 'number' && Number.isFinite(raw) ? raw : fallback
}

function hydrateGltfFromRecord(
  record: Record<string, unknown> | null,
  fallbackMediaId: string,
): GltfModelState {
  const mediaId =
    record && typeof record.mediaId === 'string' && record.mediaId.length > 0
      ? record.mediaId
      : fallbackMediaId
  const defaults = createDefaultGltfModel(mediaId)
  if (!record) return defaults
  const source = isRecord(record.gltfModel) ? { ...record.gltfModel, ...record } : record
  return normalizeGltfModel({
    mediaId,
    scale: asFiniteNumber(source.scale, defaults.scale),
    iblIntensity: asFiniteNumber(source.iblIntensity, defaults.iblIntensity),
    castsShadows:
      typeof source.castsShadows === 'boolean' ? source.castsShadows : defaults.castsShadows,
    receivesShadows:
      typeof source.receivesShadows === 'boolean'
        ? source.receivesShadows
        : defaults.receivesShadows,
    metallicOverride:
      typeof source.metallicOverride === 'number' && Number.isFinite(source.metallicOverride)
        ? source.metallicOverride
        : null,
    roughnessOverride:
      typeof source.roughnessOverride === 'number' && Number.isFinite(source.roughnessOverride)
        ? source.roughnessOverride
        : null,
    baseColorTint: asRgba(source.baseColorTint, defaults.baseColorTint),
  })
}

export function isGltfTimelineItem(
  item: TimelineItem | undefined,
  docRecord?: Record<string, unknown> | null,
): boolean {
  if (!item) return false
  const rawType = String(docRecord?.type ?? item.type)
  if (rawType === 'gltf' || rawType === 'gltfModel') return true
  const label = item.label.toLowerCase()
  return label.endsWith('.glb') || label.endsWith('.gltf')
}

export function buildGltfFlatFieldPatch(
  model: GltfModelState,
  prev?: GltfModelState,
): Record<string, unknown> {
  if (!prev) {
    return {
      scale: model.scale,
      iblIntensity: model.iblIntensity,
      castsShadows: model.castsShadows,
      receivesShadows: model.receivesShadows,
      metallicOverride: model.metallicOverride,
      roughnessOverride: model.roughnessOverride,
      baseColorTint: [...model.baseColorTint],
    }
  }
  const patch: Record<string, unknown> = {}
  if (model.scale !== prev.scale) patch.scale = model.scale
  if (model.iblIntensity !== prev.iblIntensity) patch.iblIntensity = model.iblIntensity
  if (model.castsShadows !== prev.castsShadows) patch.castsShadows = model.castsShadows
  if (model.receivesShadows !== prev.receivesShadows) patch.receivesShadows = model.receivesShadows
  if (model.metallicOverride !== prev.metallicOverride) patch.metallicOverride = model.metallicOverride
  if (model.roughnessOverride !== prev.roughnessOverride) patch.roughnessOverride = model.roughnessOverride
  if (
    model.baseColorTint[0] !== prev.baseColorTint[0] ||
    model.baseColorTint[1] !== prev.baseColorTint[1] ||
    model.baseColorTint[2] !== prev.baseColorTint[2] ||
    model.baseColorTint[3] !== prev.baseColorTint[3]
  ) {
    patch.baseColorTint = [...model.baseColorTint]
  }
  return patch
}

interface Scene3DSectionProps {
  readonly items: readonly TimelineItem[]
}

export const Scene3DSection = memo(function Scene3DSection({ items }: Scene3DSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const itemId = primary?.id ?? ''

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const revision = useSessionStore((s) => s.revision)

  const storedLayerTransform = useScene3DViewportStore((s) => s.layerTransformsByItemId[itemId])
  const setLayerTransform = useScene3DViewportStore((s) => s.setLayerTransform)

  const latestItemRecord = useMemo(() => {
    if (!primary) return null
    return resolveLatestItemRecord(primary.id, primary, activeCompositionId).item
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, lastCommittedDoc, primary, revision])

  const layout = useScene3DViewportStore((s) => s.layoutsByItemId[itemId])
  const isLayoutOutdated = useIsLayoutOutdated(itemId)
  const hydratedLayerTransform = useMemo(
    () => transform3dAtPlayhead(latestItemRecord, layout),
    [latestItemRecord, layout],
  )
  const hydratedExtrusion = useMemo(
    () => hydrateExtrusionFromRecord(latestItemRecord),
    [latestItemRecord],
  )
  const hydratedLayerMaterial = useMemo(
    () => hydrateLayerMaterial3DFromRecord(latestItemRecord),
    [latestItemRecord],
  )
  const fallbackMediaId =
    primary && 'mediaId' in primary && typeof primary.mediaId === 'string'
      ? primary.mediaId
      : itemId
  const hydratedGltfModel = useMemo(
    () => hydrateGltfFromRecord(latestItemRecord, fallbackMediaId),
    [fallbackMediaId, latestItemRecord],
  )

  const scope = `${activeCompositionId ?? ''}/${itemId}`
  const [extrusion, sendExtrusion] = useSentValue(scope, hydratedExtrusion)
  const [layerMaterial, sendLayerMaterial] = useSentValue(scope, hydratedLayerMaterial)
  const [gltfModel, sendGltfModel] = useSentValue(scope, hydratedGltfModel)

  useEffect(() => {
    if (!primary || isLayoutOutdated) return
    setLayerTransform(primary.id, hydratedLayerTransform)
  }, [hydratedLayerTransform, isLayoutOutdated, primary, setLayerTransform])

  const layerTransform = storedLayerTransform ?? hydratedLayerTransform

  const rawItemType =
    typeof latestItemRecord?.type === 'string' ? latestItemRecord.type : (primary?.type ?? '')
  const isMaskLayer =
    rawItemType === 'shape' &&
    Boolean(
      typeof latestItemRecord?.isMask === 'boolean'
        ? latestItemRecord.isMask
        : primary?.type === 'shape' && primary.isMask,
    )
  const isTextOrShape = rawItemType === 'text' || (rawItemType === 'shape' && !isMaskLayer)
  const isGltfCandidate = isGltfTimelineItem(primary, latestItemRecord)
  const canEditLayerMaterial = supportsLayerMaterial3D({
    type: rawItemType,
    isMask: isMaskLayer,
    isGltf: isGltfCandidate,
    is3d: layerTransform.is3d,
    hasExtrusion: extrusion !== null,
  })
  const compositionIdOpt = activeCompositionId ?? undefined
  const shownCompositionId = primary?.type === 'composition' ? primary.compositionId : undefined
  const canCollapseFlat = useMemo(
    () =>
      shownCompositionId !== undefined &&
      compositionHas3d(lastCommittedDoc?.timeline.compositions ?? [], shownCompositionId),
    [lastCommittedDoc, shownCompositionId],
  )

  const frame = usePlaybackStore((s) => s.currentFrame)
  const handleLayerTransformChange = useCallback(
    (next: Transform3DState, preview = false) => {
      if (!primary) return
      // The inspector receives its own live layout while dragging. Compare with the
      // transform at pointer-down, not with that already-previewed layout.
      const edit = transform3dEdit({
        item: primary,
        record: latestItemRecord,
        shown: layerTransform,
        next,
        frame,
        compositionId: compositionIdOpt,
      })
      if (preview) return showSceneEdit(edit, activeCompositionId)
      setLayerTransform(primary.id, next)
      storeSceneEdit(edit)
    },
    [activeCompositionId, compositionIdOpt, frame, layerTransform, latestItemRecord, primary, setLayerTransform],
  )

  const itemLanes = useKeyframesStore((state) => state.keyframesByItemId[itemId]?.properties)
  const renderKeyframeToggle = useCallback(
    (property: AnimatableProperty, value: number) => (
      <KeyframeToggle itemIds={[itemId]} property={property} currentValue={value} className="h-4 w-4" />
    ),
    [itemId],
  )

  const handleExtrusionChange = useCallback(
    (next: ExtrusionSettingsState | null, preview = false) => {
      if (!primary) return
      const cmd: EditorCommand = {
        op: 'setExtrusion',
        ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
        item_id: primary.id,
        extrusion: next
          ? {
              depth: next.depth,
              direction: next.direction,
              bevelStyle: next.bevelStyle,
              bevelDepth: next.bevelDepth,
              bevelSegments: next.bevelSegments,
              frontMaterial: {
                baseColor: next.frontMaterial.baseColor,
                metallic: next.frontMaterial.metallic,
                roughness: next.frontMaterial.roughness,
                emissive: next.frontMaterial.emissive,
              },
              bevelMaterial: {
                baseColor: next.bevelMaterial.baseColor,
                metallic: next.bevelMaterial.metallic,
                roughness: next.bevelMaterial.roughness,
                emissive: next.bevelMaterial.emissive,
              },
              sideMaterial: {
                baseColor: next.sideMaterial.baseColor,
                metallic: next.sideMaterial.metallic,
                roughness: next.sideMaterial.roughness,
                emissive: next.sideMaterial.emissive,
              },
            }
          : null,
      }
      applySceneCommand(cmd, activeCompositionId, preview, () => {
        sendExtrusion(next, () => useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_EXTRUSION' }))
      })
    },
    [activeCompositionId, compositionIdOpt, primary, sendExtrusion],
  )

  const handleLayerMaterialChange = useCallback(
    (next: LayerMaterial3DState | null, preview = false) => {
      if (!primary || !canEditLayerMaterial) return
      const cmd: EditorCommand = {
        op: 'setMaterial3d',
        ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
        item_id: primary.id,
        material: next
          ? {
              acceptsLights: next.acceptsLights,
              receivesShadows: next.receivesShadows,
              shadowStrength: next.shadowStrength,
              castsShadows: next.castsShadows,
              metallic: next.metallic,
              roughness: next.roughness,
              reflection: next.reflection,
            }
          : null,
      }
      applySceneCommand(cmd, activeCompositionId, preview, () => {
        sendLayerMaterial(next, () => useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_MATERIAL_3D' }))
      })
    },
    [activeCompositionId, canEditLayerMaterial, compositionIdOpt, primary, sendLayerMaterial],
  )

  const handleGltfChange = useCallback(
    (next: GltfModelState, preview = false) => {
      if (!primary) return
      const patch = buildGltfFlatFieldPatch(next, gltfModel)
      const cmd: EditorCommand | null = Object.keys(patch).length === 0 ? null : {
        op: 'patchItems',
        ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
        patches_json: serializeItemPatchesForSession([{ ...patch, id: primary.id }]),
        repair_transitions: false,
      }
      applySceneCommand(cmd, activeCompositionId, preview, (command) => {
        sendGltfModel(next, () => useSessionStore.getState().dispatchCommand(command, {
          type: 'UPDATE_GLTF_MATERIAL', payload: { itemId: primary.id },
        }))
      })
    },
    [activeCompositionId, compositionIdOpt, gltfModel, primary, sendGltfModel],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('scene3d.inspector.layerTitle')}
      icon={Box}
      defaultOpen
    >
      <div className="space-y-2" data-testid="clip-scene3d-section">
        <Scene3DInspector
          layerTransform={layerTransform}
          onLayerTransformChange={handleLayerTransformChange}
          rotationZProperty={rotationZProperty(itemLanes)}
          renderKeyframeToggle={renderKeyframeToggle}
          hideLayerTitle
        />

        {/* The inspector offers the same for a 3D layer. */}
        {!layerTransform.is3d && (canCollapseFlat || layerTransform.collapseTransformations) && (
          <label className="flex items-center gap-1.5 text-xs">
            <input
              type="checkbox"
              data-testid="clip-collapse-transformations"
              checked={layerTransform.collapseTransformations}
              onChange={(event) =>
                handleLayerTransformChange({
                  ...layerTransform,
                  collapseTransformations: event.target.checked,
                })
              }
            />
            <span>{t('scene3d.inspector.collapseTransformations')}</span>
          </label>
        )}

        {isTextOrShape && layerTransform.is3d && (
          <ExtrusionInspector scope={primary.id} extrusion={extrusion} onChange={handleExtrusionChange} />
        )}

        {canEditLayerMaterial && (
          <LayerMaterialInspector scope={primary.id} material={layerMaterial} onChange={handleLayerMaterialChange} />
        )}

        {isGltfCandidate && <GltfMaterialPanel scope={primary.id} model={gltfModel} onChange={handleGltfChange} />}

        <SceneControls collapsible={!layerTransform.is3d} />
      </div>
    </PropertySection>
  )
})
