import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Box, Camera, Plus, Sun } from 'lucide-react'
import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { Button } from '@/components/ui/button'
import { PropertySection } from '../components'
import {
  useCompositionNavigationStore,
  useCompositionsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import { dispatchItemFieldPatch, resolveLatestItemRecord } from './item-patch'
import {
  Scene3DInspector,
  createDefaultCamera3D,
  hydrateTransform3DFromRecord,
  useScene3DViewportStore,
  type Camera3DState,
  type Transform3DState,
} from '@/features/editor/deps/preview'
import {
  LIGHT3D_KINDS,
  LIGHT_FALLOFF_MODES,
  ExtrusionInspector,
  GltfMaterialPanel,
  LayerMaterialInspector,
  LightInspector,
  Scene3DEnvironmentPanel,
  collectProjectSkyImages,
  createDefaultGltfModel,
  createDefaultLight3D,
  hydrateExtrusionFromRecord,
  hydrateLayerMaterial3DFromRecord,
  hydrateScene3DEnvironment,
  normalizeGltfModel,
  normalizeLight3D,
  supportsLayerMaterial3D,
  type ExtrusionSettingsState,
  type GltfModelState,
  type LayerMaterial3DState,
  type Light3DKind,
  type Light3DState,
  type LightFalloffMode,
  type RgbaColor,
  type Scene3DEnvironmentState,
  type Vec3,
} from '../../scene3d'

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function asVec3(raw: unknown, fallback: Vec3): [number, number, number] {
  if (
    Array.isArray(raw) &&
    raw.length >= 3 &&
    typeof raw[0] === 'number' &&
    typeof raw[1] === 'number' &&
    typeof raw[2] === 'number' &&
    Number.isFinite(raw[0]) &&
    Number.isFinite(raw[1]) &&
    Number.isFinite(raw[2])
  ) {
    return [raw[0], raw[1], raw[2]]
  }
  return [fallback[0], fallback[1], fallback[2]]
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

function hydrateCamera3D(raw: unknown): Camera3DState | null {
  if (!isRecord(raw) || typeof raw.id !== 'string') return null
  const name = typeof raw.name === 'string' && raw.name.length > 0 ? raw.name : 'Camera'
  const base = createDefaultCamera3D(raw.id, name)
  const dofRaw = isRecord(raw.dof) ? raw.dof : null
  return {
    id: raw.id,
    name,
    mode: raw.mode === 'oneNode' || raw.mode === 'twoNode' ? raw.mode : base.mode,
    position: asVec3(raw.position, base.position),
    pointOfInterest: asVec3(raw.pointOfInterest, base.pointOfInterest),
    orientation: asVec3(raw.orientation, base.orientation),
    rotation: asVec3(raw.rotation, base.rotation),
    focalLengthMm: asFiniteNumber(raw.focalLengthMm, base.focalLengthMm),
    filmSizeMm: asFiniteNumber(raw.filmSizeMm, base.filmSizeMm),
    nearPlane: asFiniteNumber(raw.nearPlane, base.nearPlane),
    farPlane: asFiniteNumber(raw.farPlane, base.farPlane),
    dof: {
      enabled: dofRaw && typeof dofRaw.enabled === 'boolean' ? dofRaw.enabled : base.dof.enabled,
      focusDistance: dofRaw
        ? asFiniteNumber(dofRaw.focusDistance, base.dof.focusDistance)
        : base.dof.focusDistance,
      aperture: dofRaw ? asFiniteNumber(dofRaw.aperture, base.dof.aperture) : base.dof.aperture,
      blurLevel: dofRaw ? asFiniteNumber(dofRaw.blurLevel, base.dof.blurLevel) : base.dof.blurLevel,
      fStop: dofRaw ? asFiniteNumber(dofRaw.fStop, base.dof.fStop) : base.dof.fStop,
    },
    enabled: typeof raw.enabled === 'boolean' ? raw.enabled : base.enabled,
  }
}

function hydrateLight3D(raw: unknown): Light3DState | null {
  if (!isRecord(raw) || typeof raw.id !== 'string') return null
  const kind: Light3DKind = LIGHT3D_KINDS.includes(raw.kind as Light3DKind)
    ? (raw.kind as Light3DKind)
    : 'point'
  const base = createDefaultLight3D(raw.id, kind)
  const falloff: LightFalloffMode = LIGHT_FALLOFF_MODES.includes(raw.falloff as LightFalloffMode)
    ? (raw.falloff as LightFalloffMode)
    : base.falloff
  return normalizeLight3D({
    id: raw.id,
    name: typeof raw.name === 'string' && raw.name.length > 0 ? raw.name : base.name,
    kind,
    color: asVec3(raw.color, base.color),
    intensity: asFiniteNumber(raw.intensity, base.intensity),
    falloff,
    radius: asFiniteNumber(raw.radius, base.radius),
    falloffDistance: asFiniteNumber(raw.falloffDistance, base.falloffDistance),
    coneAngleDeg: asFiniteNumber(raw.coneAngleDeg, base.coneAngleDeg),
    coneFeather: asFiniteNumber(raw.coneFeather, base.coneFeather),
    castsShadows: typeof raw.castsShadows === 'boolean' ? raw.castsShadows : base.castsShadows,
    shadowDarkness: asFiniteNumber(raw.shadowDarkness, base.shadowDarkness),
    shadowDiffusion: asFiniteNumber(raw.shadowDiffusion, base.shadowDiffusion),
    shadowBias: asFiniteNumber(raw.shadowBias, base.shadowBias),
    shadowResolution: asFiniteNumber(raw.shadowResolution, base.shadowResolution),
    shadowLightSize: asFiniteNumber(raw.shadowLightSize, base.shadowLightSize),
    shadowFitCamera: typeof raw.shadowFitCamera === 'boolean' ? raw.shadowFitCamera : false,
    position: asVec3(raw.position, base.position),
    target: asVec3(raw.target, base.target),
    direction: asVec3(raw.direction, base.direction),
    enabled: typeof raw.enabled === 'boolean' ? raw.enabled : base.enabled,
  })
}

function uniqueSceneId(prefix: string, existingIds: ReadonlySet<string>): string {
  for (let attempt = 0; attempt < 8; attempt += 1) {
    const candidate = `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`
    if (!existingIds.has(candidate)) return candidate
  }
  return `${prefix}-${Date.now().toString(36)}-${existingIds.size + 1}`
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

export function buildGltfFlatFieldPatch(model: GltfModelState): Record<string, unknown> {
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

interface PendingEnvironment {
  revision: number
  compId: string | null
  value: Scene3DEnvironmentState
}

export async function dispatchSceneEnvironment(
  pending: PendingEnvironment,
  setPending: React.Dispatch<React.SetStateAction<PendingEnvironment | null>>,
) {
  const { compId, value: next } = pending
  if (next.sky?.kind === 'image' && !next.sky.mediaId) return
  const cmd: EditorCommand = {
    op: 'setScene3dSettings',
    ...(compId ? { composition_id: compId } : {}),
    patch: {
      linearShading: next.linearShading,
      sky: next.sky ? { ...next.sky, enabled: true } : { enabled: false },
      fog: next.fog ? { ...next.fog, enabled: true } : { enabled: false },
      motionBlur: next.motionBlur ? { ...next.motionBlur, enabled: true } : { enabled: false },
    },
  }
  return dispatchOptimistic(pending, setPending, () =>
    useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_SCENE3D_SETTINGS' }),
  )
}

async function dispatchOptimistic<T extends object>(
  pending: T,
  setPending: React.Dispatch<React.SetStateAction<T | null>>,
  send: () => Promise<unknown>,
) {
  setPending(pending)
  const delta = await send().catch(() => null)
  // Refused or dropped commands may leave the revision unchanged. Keep newer edits intact.
  if (!delta) setPending((current) => current === pending ? null : current)
}

interface Scene3DSectionProps {
  readonly items: readonly TimelineItem[]
}

export const Scene3DSection = memo(function Scene3DSection({ items }: Scene3DSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const itemId = primary?.id ?? ''

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const rootCameras = useTimelineSettingsStore((s) => s.rootCameras)
  const rootLights = useTimelineSettingsStore((s) => s.rootLights)
  const rootScene3d = useTimelineSettingsStore((s) => s.rootScene3d)
  const activeComp = useCompositionsStore((s) =>
    activeCompositionId ? s.compositionById[activeCompositionId] : undefined,
  )
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const revision = useSessionStore((s) => s.revision)
  const mediaItems = useMediaLibraryStore((s) => s.mediaItems)

  const storedLayerTransform = useScene3DViewportStore((s) => s.layerTransformsByItemId[itemId])
  const activeCamera = useScene3DViewportStore((s) => s.activeCamera)
  const setLayerTransform = useScene3DViewportStore((s) => s.setLayerTransform)
  const setActiveCamera = useScene3DViewportStore((s) => s.setActiveCamera)

  const latestItemRecord = useMemo(() => {
    if (!primary) return null
    return resolveLatestItemRecord(primary.id, primary, activeCompositionId).item
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, lastCommittedDoc, primary, revision])

  const hydratedCameras = useMemo(() => {
    const rawList = activeCompositionId ? (activeComp?.cameras ?? []) : rootCameras
    const list: Camera3DState[] = []
    for (const entry of rawList) {
      const parsed = hydrateCamera3D(entry)
      if (parsed) list.push(parsed)
    }
    return list
  }, [activeComp?.cameras, activeCompositionId, rootCameras])

  const hydratedLights = useMemo(() => {
    const rawList = activeCompositionId ? (activeComp?.lights ?? []) : rootLights
    const list: Light3DState[] = []
    for (const entry of rawList) {
      const parsed = hydrateLight3D(entry)
      if (parsed) list.push(parsed)
    }
    return list
  }, [activeComp?.lights, activeCompositionId, rootLights])

  const hydratedScene3d = useMemo(() => {
    const raw = activeCompositionId ? activeComp?.scene3d : rootScene3d
    return isRecord(raw) ? raw : null
  }, [activeComp?.scene3d, activeCompositionId, rootScene3d])
  const hydratedEnvironment = useMemo(
    () => hydrateScene3DEnvironment(hydratedScene3d),
    [hydratedScene3d],
  )
  const hydratedLayerTransform = useMemo(
    () => hydrateTransform3DFromRecord(latestItemRecord),
    [latestItemRecord],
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

  const [optimisticEnvironment, setOptimisticEnvironment] = useState<PendingEnvironment | null>(null)
  const [optimisticLights, setOptimisticLights] = useState<{
    revision: number
    compId: string | null
    value: Light3DState[]
  } | null>(null)
  const [optimisticExtrusion, setOptimisticExtrusion] = useState<{
    itemId: string
    revision: number
    value: ExtrusionSettingsState | null
  } | null>(null)
  const [optimisticLayerMaterial, setOptimisticLayerMaterial] = useState<{
    itemId: string
    revision: number
    value: LayerMaterial3DState | null
  } | null>(null)
  const [optimisticGltf, setOptimisticGltf] = useState<{
    itemId: string
    revision: number
    value: GltfModelState
  } | null>(null)

  useEffect(() => {
    if (!primary) return
    setLayerTransform(primary.id, hydratedLayerTransform)
  }, [hydratedLayerTransform, primary, setLayerTransform])

  useEffect(() => {
    setActiveCamera(hydratedCameras[0] ?? null)
  }, [hydratedCameras, setActiveCamera])

  useEffect(() => {
    setOptimisticEnvironment(null)
    setOptimisticLights(null)
    setOptimisticExtrusion(null)
    setOptimisticLayerMaterial(null)
    setOptimisticGltf(null)
  }, [activeCompositionId, itemId, lastCommittedDoc, revision])

  const layerTransform = storedLayerTransform ?? hydratedLayerTransform
  const resolvedActiveCamera = activeCamera ?? hydratedCameras[0] ?? null
  const environment =
    optimisticEnvironment &&
    optimisticEnvironment.revision === revision &&
    optimisticEnvironment.compId === activeCompositionId
      ? optimisticEnvironment.value
      : hydratedEnvironment
  const lights =
    optimisticLights &&
    optimisticLights.revision === revision &&
    optimisticLights.compId === activeCompositionId
      ? optimisticLights.value
      : hydratedLights
  const extrusion =
    optimisticExtrusion &&
    optimisticExtrusion.itemId === itemId &&
    optimisticExtrusion.revision === revision
      ? optimisticExtrusion.value
      : hydratedExtrusion
  const layerMaterial =
    optimisticLayerMaterial &&
    optimisticLayerMaterial.itemId === itemId &&
    optimisticLayerMaterial.revision === revision
      ? optimisticLayerMaterial.value
      : hydratedLayerMaterial
  const gltfModel =
    optimisticGltf &&
    optimisticGltf.itemId === itemId &&
    optimisticGltf.revision === revision
      ? optimisticGltf.value
      : hydratedGltfModel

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
  const availableSkyImages = useMemo(
    () =>
      collectProjectSkyImages(
        mediaItems,
        lastCommittedDoc?.media ?? null,
        environment.sky?.mediaId ?? null,
      ),
    [environment.sky?.mediaId, lastCommittedDoc?.media, mediaItems],
  )
  const compositionIdOpt = activeCompositionId ?? undefined

  const handleLayerTransformChange = useCallback(
    (next: Transform3DState) => {
      if (!primary) return
      const prev =
        useScene3DViewportStore.getState().layerTransformsByItemId[primary.id] ??
        hydratedLayerTransform
      setLayerTransform(primary.id, next)
      if (next.is3d !== prev.is3d) {
        const enableCmd: EditorCommand = {
          op: 'setLayer3d',
          ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
          item_id: primary.id,
          is_3d: next.is3d,
        }
        void useSessionStore
          .getState()
          .dispatchCommand(enableCmd, { type: 'SET_LAYER_3D', payload: { itemId: primary.id } })
      }
      if (next.is3d) {
        const patchCmd: EditorCommand = {
          op: 'setTransform3d',
          ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
          item_id: primary.id,
          patch: {
            position: next.position,
            anchor: next.anchor,
            scale: next.scale,
            rotation: next.rotation,
            orientation: next.orientation,
            collapseTransformations: next.collapseTransformations,
          },
        }
        void useSessionStore
          .getState()
          .dispatchCommand(patchCmd, { type: 'SET_TRANSFORM_3D', payload: { itemId: primary.id } })
      }
    },
    [compositionIdOpt, hydratedLayerTransform, primary, setLayerTransform],
  )

  const handleAddCamera = useCallback(() => {
    const existingIds = new Set(hydratedCameras.map((c) => c.id))
    const camId = uniqueSceneId('cam', existingIds)
    const cam = createDefaultCamera3D(camId, `Camera ${existingIds.size + 1}`)
    setActiveCamera(cam)
    const cmd: EditorCommand = {
      op: 'addCamera',
      ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
      id: cam.id,
      name: cam.name,
      from: primary?.from ?? 0,
      duration_in_frames: Math.max(1, primary?.durationInFrames ?? 300),
      mode: cam.mode,
      focal_length_mm: cam.focalLengthMm,
      position: cam.position,
      point_of_interest: cam.pointOfInterest,
    }
    void useSessionStore.getState().dispatchCommand(cmd, { type: 'ADD_CAMERA' })
  }, [compositionIdOpt, hydratedCameras, primary?.durationInFrames, primary?.from, setActiveCamera])

  const handleCameraChange = useCallback(
    (next: Camera3DState) => {
      setActiveCamera(next)
      const cmd: EditorCommand = {
        op: 'updateCamera',
        ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
        camera_id: next.id,
        patch: {
          name: next.name,
          mode: next.mode,
          position: next.position,
          pointOfInterest: next.pointOfInterest,
          orientation: next.orientation,
          rotation: next.rotation,
          focalLengthMm: next.focalLengthMm,
          filmSizeMm: next.filmSizeMm,
          nearPlane: next.nearPlane,
          farPlane: next.farPlane,
          dof: next.dof,
          enabled: next.enabled,
        },
      }
      void useSessionStore.getState().dispatchCommand(cmd, { type: 'UPDATE_CAMERA' })
    },
    [compositionIdOpt, setActiveCamera],
  )

  const handleAddLight = useCallback(() => {
    const existingIds = new Set(lights.map((l) => l.id))
    const lightId = uniqueSceneId('light', existingIds)
    const nextLight = createDefaultLight3D(lightId, 'point')
    const pending = {
      revision,
      compId: activeCompositionId,
      value: [...lights, nextLight],
    }
    const cmd: EditorCommand = {
      op: 'addLight3d',
      ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
      id: nextLight.id,
      name: nextLight.name,
      from: primary?.from ?? 0,
      duration_in_frames: Math.max(1, primary?.durationInFrames ?? 300),
      kind: nextLight.kind,
      patch: {
        color: nextLight.color,
        intensity: nextLight.intensity,
        position: nextLight.position,
        target: nextLight.target,
        direction: nextLight.direction,
        castsShadows: nextLight.castsShadows,
        shadowFitCamera: nextLight.shadowFitCamera,
      },
    }
    void dispatchOptimistic(pending, setOptimisticLights, () =>
      useSessionStore.getState().dispatchCommand(cmd, { type: 'ADD_LIGHT_3D' }),
    )
  }, [activeCompositionId, compositionIdOpt, lights, primary?.durationInFrames, primary?.from, revision])

  const handleLightChange = useCallback(
    (updated: Light3DState) => {
      const pending = {
        revision,
        compId: activeCompositionId,
        value: lights.map((entry) => (entry.id === updated.id ? updated : entry)),
      }
      const cmd: EditorCommand = {
        op: 'updateLight3d',
        ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
        light_id: updated.id,
        patch: {
          name: updated.name,
          kind: updated.kind,
          color: updated.color,
          intensity: updated.intensity,
          position: updated.position,
          target: updated.target,
          direction: updated.direction,
          coneAngleDeg: updated.coneAngleDeg,
          coneFeather: updated.coneFeather,
          falloff: updated.falloff,
          radius: updated.radius,
          falloffDistance: updated.falloffDistance,
          castsShadows: updated.castsShadows,
          shadowDarkness: updated.shadowDarkness,
          shadowDiffusion: updated.shadowDiffusion,
          shadowBias: updated.shadowBias,
          shadowResolution: updated.shadowResolution === 1024 ? 0 : updated.shadowResolution,
          shadowLightSize: updated.shadowLightSize,
          shadowFitCamera: updated.shadowFitCamera,
          enabled: updated.enabled,
        },
      }
      void dispatchOptimistic(pending, setOptimisticLights, () =>
        useSessionStore.getState().dispatchCommand(cmd, { type: 'UPDATE_LIGHT_3D' }),
      )
    },
    [activeCompositionId, compositionIdOpt, lights, revision],
  )

  const handleRemoveLight = useCallback(
    (lightId: string) => {
      const pending = {
        revision,
        compId: activeCompositionId,
        value: lights.filter((entry) => entry.id !== lightId),
      }
      const cmd: EditorCommand = {
        op: 'removeLight3d',
        ...(compositionIdOpt ? { composition_id: compositionIdOpt } : {}),
        light_id: lightId,
      }
      void dispatchOptimistic(pending, setOptimisticLights, () =>
        useSessionStore.getState().dispatchCommand(cmd, { type: 'REMOVE_LIGHT_3D' }),
      )
    },
    [activeCompositionId, compositionIdOpt, lights, revision],
  )

  const handleExtrusionChange = useCallback(
    (next: ExtrusionSettingsState | null) => {
      if (!primary) return
      const pending = { itemId: primary.id, revision, value: next }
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
      void dispatchOptimistic(pending, setOptimisticExtrusion, () =>
        useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_EXTRUSION' }),
      )
    },
    [compositionIdOpt, primary, revision],
  )

  const handleLayerMaterialChange = useCallback(
    (next: LayerMaterial3DState | null) => {
      if (!primary || !canEditLayerMaterial) return
      const pending = { itemId: primary.id, revision, value: next }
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
      void dispatchOptimistic(pending, setOptimisticLayerMaterial, () =>
        useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_MATERIAL_3D' }),
      )
    },
    [canEditLayerMaterial, compositionIdOpt, primary, revision],
  )

  const handleEnvironmentChange = useCallback(
    (next: Scene3DEnvironmentState) => {
      void dispatchSceneEnvironment(
        { revision, compId: activeCompositionId, value: next },
        setOptimisticEnvironment,
      )
    },
    [activeCompositionId, revision],
  )

  const handleGltfChange = useCallback(
    (next: GltfModelState) => {
      if (!primary) return
      void dispatchOptimistic({ itemId: primary.id, revision, value: next }, setOptimisticGltf, () =>
        dispatchItemFieldPatch(
          primary.id,
          buildGltfFlatFieldPatch(next),
          { type: 'UPDATE_GLTF_MATERIAL', payload: { itemId: primary.id } },
          primary,
        ),
      )
    },
    [primary, revision],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('scene3d.inspector.layerTitle')}
      icon={Box}
      defaultOpen={layerTransform.is3d || isGltfCandidate || lights.length > 0 || resolvedActiveCamera !== null}
    >
      <div className="space-y-2.5 px-1 py-1" data-testid="clip-scene3d-section">
        <Scene3DInspector
          layerTransform={layerTransform}
          camera={resolvedActiveCamera ?? undefined}
          onLayerTransformChange={handleLayerTransformChange}
          onCameraChange={handleCameraChange}
        />

        <div className="flex flex-wrap gap-1.5">
          {!resolvedActiveCamera && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="h-6 gap-1 px-2 text-[11px]"
              data-testid="scene3d-add-camera-btn"
              onClick={handleAddCamera}
            >
              <Camera className="h-3 w-3" />
              {t('scene3d.inspector.cameraTitle')}
            </Button>
          )}
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="h-6 gap-1 px-2 text-[11px]"
            data-testid="scene3d-add-light-btn"
            onClick={handleAddLight}
          >
            <Sun className="h-3 w-3" />
            <Plus className="h-2.5 w-2.5" />
            {t('scene3dLights.light.title')}
          </Button>
        </div>

        {(layerTransform.is3d ||
          lights.length > 0 ||
          environment.linearShading ||
          environment.sky !== null ||
          environment.fog !== null ||
          environment.motionBlur !== null) && (
          <Scene3DEnvironmentPanel
            scope={activeCompositionId ?? 'root'}
            environment={environment}
            onChange={handleEnvironmentChange}
            availableImages={availableSkyImages}
          />
        )}

        {isTextOrShape && layerTransform.is3d && (
          <ExtrusionInspector scope={primary.id} extrusion={extrusion} onChange={handleExtrusionChange} />
        )}

        {canEditLayerMaterial && (
          <LayerMaterialInspector material={layerMaterial} onChange={handleLayerMaterialChange} />
        )}

        {isGltfCandidate && <GltfMaterialPanel model={gltfModel} onChange={handleGltfChange} />}

        {lights.map((light) => (
          <LightInspector
            key={light.id}
            light={light}
            onChange={handleLightChange}
            onRemove={handleRemoveLight}
          />
        ))}
      </div>
    </PropertySection>
  )
})
