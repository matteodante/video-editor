import { memo, useCallback, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Box, Camera, Plus, Sun } from 'lucide-react'
import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { Button } from '@/components/ui/button'
import { PropertySection } from '../components'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import { dispatchItemFieldPatch } from './item-patch'
import {
  Scene3DInspector,
  createDefaultCamera3D,
  createDefaultTransform3D,
  useScene3DViewportStore,
  type Camera3DState,
  type Transform3DState,
} from '@/features/editor/deps/preview'
import {
  ExtrusionInspector,
  GltfMaterialPanel,
  LightInspector,
  createDefaultGltfModel,
  createDefaultLight3D,
  type ExtrusionSettingsState,
  type GltfModelState,
  type Light3DState,
} from '../../scene3d'

const DEFAULT_LAYER_TRANSFORM_3D = createDefaultTransform3D(false)

interface Scene3DSectionProps {
  readonly items: readonly TimelineItem[]
}

export const Scene3DSection = memo(function Scene3DSection({ items }: Scene3DSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const itemId = primary?.id ?? ''

  const storedLayerTransform = useScene3DViewportStore((s) => s.layerTransformsByItemId[itemId])
  const layerTransform = storedLayerTransform ?? DEFAULT_LAYER_TRANSFORM_3D
  const activeCamera = useScene3DViewportStore((s) => s.activeCamera)
  const setLayerTransform = useScene3DViewportStore((s) => s.setLayerTransform)
  const setActiveCamera = useScene3DViewportStore((s) => s.setActiveCamera)

  const [extrusionsByItem, setExtrusionsByItem] = useState<
    Record<string, ExtrusionSettingsState | null>
  >({})
  const [lights, setLights] = useState<Light3DState[]>([])
  const [gltfModelsByItem, setGltfModelsByItem] = useState<Record<string, GltfModelState>>({})

  const isTextOrShape = primary?.type === 'text' || primary?.type === 'shape'
  const isGltfCandidate =
    primary?.label.toLowerCase().endsWith('.glb') || primary?.label.toLowerCase().endsWith('.gltf')
  const extrusion = extrusionsByItem[itemId] ?? null
  const gltfModel =
    gltfModelsByItem[itemId] ??
    createDefaultGltfModel(
      primary && 'mediaId' in primary && typeof primary.mediaId === 'string'
        ? primary.mediaId
        : itemId,
    )

  const handleLayerTransformChange = useCallback(
    (next: Transform3DState) => {
      if (!primary) return
      const prev =
        useScene3DViewportStore.getState().layerTransformsByItemId[primary.id] ??
        createDefaultTransform3D(false)
      setLayerTransform(primary.id, next)
      if (next.is3d !== prev.is3d) {
        const enableCmd: EditorCommand = {
          op: 'setLayer3d',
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
    [primary, setLayerTransform],
  )

  const handleAddCamera = useCallback(() => {
    const cam = createDefaultCamera3D(`cam-${Date.now().toString(36)}`, 'Camera 1')
    setActiveCamera(cam)
    const cmd: EditorCommand = {
      op: 'addCamera',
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
  }, [primary?.durationInFrames, primary?.from, setActiveCamera])

  const handleCameraChange = useCallback(
    (next: Camera3DState) => {
      setActiveCamera(next)
      const cmd: EditorCommand = {
        op: 'updateCamera',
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
    [setActiveCamera],
  )

  const handleAddLight = useCallback(() => {
    const nextLight = createDefaultLight3D(`light-${Date.now().toString(36)}`, 'point')
    setLights((prev) => [...prev, nextLight])
    const cmd: EditorCommand = {
      op: 'addLight3d',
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
      },
    }
    void useSessionStore.getState().dispatchCommand(cmd, { type: 'ADD_LIGHT_3D' })
  }, [primary?.durationInFrames, primary?.from])

  const handleLightChange = useCallback((updated: Light3DState) => {
    setLights((prev) => prev.map((entry) => (entry.id === updated.id ? updated : entry)))
    const cmd: EditorCommand = {
      op: 'updateLight3d',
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
        enabled: updated.enabled,
      },
    }
    void useSessionStore.getState().dispatchCommand(cmd, { type: 'UPDATE_LIGHT_3D' })
  }, [])

  const handleRemoveLight = useCallback((lightId: string) => {
    setLights((prev) => prev.filter((entry) => entry.id !== lightId))
    const cmd: EditorCommand = {
      op: 'removeLight3d',
      light_id: lightId,
    }
    void useSessionStore.getState().dispatchCommand(cmd, { type: 'REMOVE_LIGHT_3D' })
  }, [])

  const handleExtrusionChange = useCallback(
    (next: ExtrusionSettingsState | null) => {
      if (!primary) return
      setExtrusionsByItem((prev) => ({ ...prev, [primary.id]: next }))
      const cmd: EditorCommand = {
        op: 'setExtrusion',
        item_id: primary.id,
        extrusion: next
          ? {
              depth: next.depth,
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
      void useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_EXTRUSION' })
    },
    [primary],
  )

  const handleGltfChange = useCallback(
    (next: GltfModelState) => {
      if (!primary) return
      setGltfModelsByItem((prev) => ({ ...prev, [primary.id]: next }))
      void dispatchItemFieldPatch(
        primary.id,
        { gltfModel: next },
        { type: 'UPDATE_GLTF_MATERIAL', payload: { itemId: primary.id } },
        primary,
      )
    },
    [primary],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('scene3d.inspector.layerTitle')}
      icon={Box}
      defaultOpen={layerTransform.is3d || isGltfCandidate}
    >
      <div className="space-y-2.5 px-1 py-1" data-testid="clip-scene3d-section">
        <Scene3DInspector
          layerTransform={layerTransform}
          camera={activeCamera ?? undefined}
          onLayerTransformChange={handleLayerTransformChange}
          onCameraChange={handleCameraChange}
        />

        <div className="flex flex-wrap gap-1.5">
          {!activeCamera && (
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

        {isTextOrShape && layerTransform.is3d && (
          <ExtrusionInspector extrusion={extrusion} onChange={handleExtrusionChange} />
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
