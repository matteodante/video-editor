import { memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Axis3d, Camera, Plus, Sun } from 'lucide-react'
import type { EditorCommand } from '@editor/host-bridge'
import { Button } from '@/components/ui/button'
import {
  addNull3dOnNewTrack,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { getCachedSessionEvaluatedScalar } from '@/features/editor/deps/keyframes'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import { createOverlayLayerTrack } from '@/features/editor/deps/timeline-utils'
import { usePlaybackStore } from '@/shared/state/playback'
import { isNullLayer } from '@/shared/timeline/null-layer'
import { useSelectionStore } from '@/shared/state/selection'
import { useSentValue } from '../../hooks/use-sent-value'
import { CameraControls } from './camera-controls'
import { cameraAtFrame } from './camera-edit'
import { hydrateCamera3D, hydrateLight3D, isRecord, uniqueSceneId } from './hydrate-scene'
import { LightInspector } from './light-inspector'
import { Scene3DEnvironmentPanel } from './scene3d-environment-panel'
import {
  collectProjectSkyImages,
  createLightForCamera,
  hydrateScene3DEnvironment,
  type Light3DState,
  type Scene3DEnvironmentState,
} from './types'

type Mutable<T> = { -readonly [K in keyof T]: T[K] }
type Light3dPatch = Extract<EditorCommand, { op: 'updateLight3d' }>['patch']
type Scene3dSettingsPatch = Extract<EditorCommand, { op: 'setScene3dSettings' }>['patch']
type Sky3dPatch = NonNullable<Scene3dSettingsPatch['sky']>
type Fog3dPatch = NonNullable<Scene3dSettingsPatch['fog']>
type MotionBlur3dPatch = NonNullable<Scene3dSettingsPatch['motionBlur']>

function vec3Equal(a: readonly [number, number, number], b: readonly [number, number, number]): boolean {
  return a[0] === b[0] && a[1] === b[1] && a[2] === b[2]
}

const LIGHT_SCALAR_FIELDS = [
  'name',
  'from',
  'durationInFrames',
  'kind',
  'intensity',
  'falloff',
  'radius',
  'falloffDistance',
  'coneAngleDeg',
  'coneFeather',
  'castsShadows',
  'shadowDarkness',
  'shadowDiffusion',
  'shadowBias',
  'shadowResolution',
  'shadowLightSize',
  'shadowFitCamera',
  'parentId',
  'enabled',
] as const satisfies readonly (keyof Light3DState)[]

const LIGHT_VEC3_FIELDS = [
  'color',
  'position',
  'target',
  'direction',
] as const satisfies readonly (keyof Light3DState)[]

/** Only the fields that differ between the shown light and the edited one, or `null` when equal. */
export function lightDiffPatch(shown: Light3DState, next: Light3DState): Light3dPatch | null {
  const patch: Record<string, unknown> = {}
  for (const field of LIGHT_SCALAR_FIELDS) {
    if (next[field] !== shown[field]) {
      patch[field] =
        field === 'shadowResolution' && next.shadowResolution === 1024 ? 0 : next[field]
    }
  }
  for (const field of LIGHT_VEC3_FIELDS) {
    if (!vec3Equal(shown[field], next[field])) {
      patch[field] = [next[field][0], next[field][1], next[field][2]]
    }
  }
  return Object.keys(patch).length > 0 ? (patch as Light3dPatch) : null
}

function diffSkyPatch(
  prev: Scene3DEnvironmentState['sky'],
  next: Scene3DEnvironmentState['sky'],
): Sky3dPatch | null {
  if (!prev && !next) return null
  if (!next) return { enabled: false }
  if (!prev) return { ...next, enabled: true }
  const patch: Mutable<Sky3dPatch> = {}
  if (next.kind !== prev.kind) patch.kind = next.kind
  if (!vec3Equal(prev.color, next.color)) patch.color = [...next.color]
  if (!vec3Equal(prev.topColor, next.topColor)) patch.topColor = [...next.topColor]
  if (!vec3Equal(prev.bottomColor, next.bottomColor)) patch.bottomColor = [...next.bottomColor]
  if (next.mediaId !== prev.mediaId) patch.mediaId = next.mediaId
  if (next.intensity !== prev.intensity) patch.intensity = next.intensity
  if (next.rotationDeg !== prev.rotationDeg) patch.rotationDeg = next.rotationDeg
  return Object.keys(patch).length > 0 ? patch : null
}

function diffFogPatch(
  prev: Scene3DEnvironmentState['fog'],
  next: Scene3DEnvironmentState['fog'],
): Fog3dPatch | null {
  if (!prev && !next) return null
  if (!next) return { enabled: false }
  if (!prev) return { ...next, enabled: true }
  const patch: Mutable<Fog3dPatch> = {}
  if (next.mode !== prev.mode) patch.mode = next.mode
  if (!vec3Equal(prev.color, next.color)) patch.color = [...next.color]
  if (next.start !== prev.start) patch.start = next.start
  const droppedDensity = prev.density !== undefined && next.density === undefined
  if (next.end !== prev.end || droppedDensity) patch.end = next.end
  if (next.density !== undefined && next.density !== prev.density) patch.density = next.density
  return Object.keys(patch).length > 0 ? patch : null
}

function diffMotionBlurPatch(
  prev: Scene3DEnvironmentState['motionBlur'],
  next: Scene3DEnvironmentState['motionBlur'],
): MotionBlur3dPatch | null {
  if (!prev && !next) return null
  if (!next) return { enabled: false }
  if (!prev) return { ...next, enabled: true }
  const patch: Mutable<MotionBlur3dPatch> = {}
  if (next.shutterDegrees !== prev.shutterDegrees) patch.shutterDegrees = next.shutterDegrees
  if (next.shutterPhase !== prev.shutterPhase) patch.shutterPhase = next.shutterPhase
  if (next.samples !== prev.samples) patch.samples = next.samples
  if (next.previewSamples !== prev.previewSamples) patch.previewSamples = next.previewSamples
  if (next.accumulateDof !== prev.accumulateDof) patch.accumulateDof = next.accumulateDof
  return Object.keys(patch).length > 0 ? patch : null
}

export function sceneEnvironmentCommand(
  next: Scene3DEnvironmentState,
  compositionId: string | null,
): EditorCommand
export function sceneEnvironmentCommand(
  next: Scene3DEnvironmentState,
  compositionId: string | null,
  prev: Scene3DEnvironmentState,
): EditorCommand | null
export function sceneEnvironmentCommand(
  next: Scene3DEnvironmentState,
  compositionId: string | null,
  prev?: Scene3DEnvironmentState,
): EditorCommand | null {
  const scope = compositionId ? { composition_id: compositionId } : {}
  if (!prev) {
    return {
      op: 'setScene3dSettings',
      ...scope,
      patch: {
        linearShading: next.linearShading,
        sky: next.sky ? { ...next.sky, enabled: true } : { enabled: false },
        fog: next.fog ? { ...next.fog, enabled: true } : { enabled: false },
        motionBlur: next.motionBlur ? { ...next.motionBlur, enabled: true } : { enabled: false },
      },
    }
  }
  const patch: Mutable<Scene3dSettingsPatch> = {}
  if (next.linearShading !== prev.linearShading) patch.linearShading = next.linearShading
  const sky = diffSkyPatch(prev.sky, next.sky)
  if (sky) patch.sky = sky
  const fog = diffFogPatch(prev.fog, next.fog)
  if (fog) patch.fog = fog
  const motionBlur = diffMotionBlurPatch(prev.motionBlur, next.motionBlur)
  if (motionBlur) patch.motionBlur = motionBlur
  if (Object.keys(patch).length === 0) return null
  return { op: 'setScene3dSettings', ...scope, patch }
}

interface OpenScene {
  compositionId: string | null
  cameras: readonly unknown[]
  lights: readonly unknown[]
  settings: Record<string, unknown> | null
  hasScene: boolean
}

/** The cameras, lights and environment of the timeline that is open, whatever is selected. */
export function useOpenScene3d(): OpenScene {
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const rootCameras = useTimelineSettingsStore((s) => s.rootCameras)
  const rootLights = useTimelineSettingsStore((s) => s.rootLights)
  const rootScene3d = useTimelineSettingsStore((s) => s.rootScene3d)
  const composition = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId] : undefined,
  )
  return useMemo(() => {
    const cameras = (compositionId ? composition?.cameras : rootCameras) ?? []
    const lights = (compositionId ? composition?.lights : rootLights) ?? []
    const raw = compositionId ? composition?.scene3d : rootScene3d
    const settings = isRecord(raw) ? raw : null
    return {
      compositionId,
      cameras,
      lights,
      settings,
      hasScene: cameras.length > 0 || lights.length > 0 || settings !== null,
    }
  }, [composition, compositionId, rootCameras, rootLights, rootScene3d])
}

function useSceneDuration(compositionId: string | null): number {
  const composed = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId]?.durationInFrames : undefined,
  )
  const end = useItemsStore((s) =>
    s.items.reduce((last, item) => Math.max(last, item.from + item.durationInFrames), 1),
  )
  return composed ?? end
}

/** `collapsible`: a flat layer shows the add buttons, and the rest only when the scene has any. */
export const SceneControls = memo(function SceneControls({
  collapsible = false,
}: {
  collapsible?: boolean
}) {
  const { t } = useTranslation()
  const scene = useOpenScene3d()
  const { compositionId } = scene
  const duration = useSceneDuration(compositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const mediaItems = useMediaLibraryStore((s) => s.mediaItems)

  const cameras = useMemo(
    () => scene.cameras.map(hydrateCamera3D).filter((camera) => camera !== null),
    [scene.cameras],
  )
  const storedLights = useMemo(
    () => scene.lights.map(hydrateLight3D).filter((light) => light !== null),
    [scene.lights],
  )
  const storedEnvironment = useMemo(
    () => hydrateScene3DEnvironment(scene.settings),
    [scene.settings],
  )

  const items = useItemsStore((s) => s.items)
  const parents = useMemo(
    () =>
      items
        .filter((item) => isRecord((item as { transform3d?: unknown }).transform3d))
        .map(({ id, label }) => ({ id, label: label || id })),
    [items],
  )

  const sceneScope = compositionId ?? ''
  const [environment, sendEnvironment] = useSentValue(sceneScope, storedEnvironment)
  const [lights, sendLightList] = useSentValue(sceneScope, storedLights)

  const skyImages = useMemo(
    () =>
      collectProjectSkyImages(
        mediaItems,
        lastCommittedDoc?.media ?? null,
        environment.sky?.mediaId ?? null,
      ),
    [environment.sky?.mediaId, lastCommittedDoc?.media, mediaItems],
  )
  const scope = useMemo(
    () => (compositionId ? { composition_id: compositionId } : {}),
    [compositionId],
  )

  const handleAddCamera = useCallback(() => {
    // The engine puts a new camera where the default view is, so the picture does not jump.
    const cmd: EditorCommand = {
      op: 'addCamera',
      ...scope,
      id: uniqueSceneId('cam', new Set(cameras.map((camera) => camera.id))),
      name: `Camera ${cameras.length + 1}`,
      from: 0,
      duration_in_frames: duration,
    }
    void useSessionStore.getState().dispatchCommand(cmd, { type: 'ADD_CAMERA' })
  }, [cameras, duration, scope])

  const handleAddNull = useCallback(() => {
    const { activeTrackId, selectItems, setActiveTrack } = useSelectionStore.getState()
    const { tracks } = useItemsStore.getState()
    const track = createOverlayLayerTrack({ tracks, activeTrackId })
    if (!track) return
    const id = uniqueSceneId('null', new Set(items.map((item) => item.id)))
    const nulls = items.filter(isNullLayer).length
    const name = t('scene3d.inspector.nullTitle') + (nulls > 0 ? ` ${nulls + 1}` : '')
    addNull3dOnNewTrack({ id, name, ...track, durationInFrames: duration })
    setActiveTrack(track.trackId)
    selectItems([id])
  }, [duration, items, t])

  const sendLights = useCallback(
    (value: Light3DState[], cmd: EditorCommand, type: string) => {
      sendLightList(value, () =>
        useSessionStore.getState().dispatchCommand(cmd, { type }),
      )
    },
    [sendLightList],
  )

  const handleAddLight = useCallback(() => {
    const frame = usePlaybackStore.getState().currentFrame
    const camera = cameraAtFrame(cameras, frame) ?? cameras.find((entry) => entry.enabled)
    const at = (axis: 'x' | 'y' | 'z', stored: number) =>
      (camera && getCachedSessionEvaluatedScalar(camera.id, axis, frame)) ?? stored
    const light = createLightForCamera(
      uniqueSceneId('light', new Set(lights.map((entry) => entry.id))),
      camera && {
        position: [at('x', camera.position[0]), at('y', camera.position[1]), at('z', camera.position[2])],
        pointOfInterest: camera.pointOfInterest,
      },
    )
    light.durationInFrames = duration
    if (lights.length > 0) light.name += ` ${lights.length + 1}`
    sendLights(
      [...lights, light],
      {
        op: 'addLight3d',
        ...scope,
        id: light.id,
        name: light.name,
        from: 0,
        duration_in_frames: duration,
        kind: light.kind,
        patch: {
          color: light.color,
          intensity: light.intensity,
          position: light.position,
          target: light.target,
          direction: light.direction,
          falloffDistance: light.falloffDistance,
          castsShadows: light.castsShadows,
          shadowFitCamera: light.shadowFitCamera,
        },
      },
      'ADD_LIGHT_3D',
    )
  }, [cameras, duration, lights, scope, sendLights])

  const handleLightChange = useCallback(
    (updated: Light3DState) => {
      const current = lights.find((entry) => entry.id === updated.id)
      if (!current) return
      const patch = lightDiffPatch(current, updated)
      if (!patch) return
      sendLights(
        lights.map((entry) => (entry.id === updated.id ? updated : entry)),
        { op: 'updateLight3d', ...scope, light_id: updated.id, patch },
        'UPDATE_LIGHT_3D',
      )
    },
    [lights, scope, sendLights],
  )

  const handleRemoveLight = useCallback(
    (lightId: string) =>
      sendLights(
        lights.filter((entry) => entry.id !== lightId),
        { op: 'removeLight3d', ...scope, light_id: lightId },
        'REMOVE_LIGHT_3D',
      ),
    [lights, scope, sendLights],
  )

  const handleEnvironmentChange = useCallback(
    (value: Scene3DEnvironmentState) => {
      if (value.sky?.kind === 'image' && !value.sky.mediaId) return
      const cmd = sceneEnvironmentCommand(value, compositionId, environment)
      if (!cmd) return
      sendEnvironment(value, () =>
        useSessionStore.getState().dispatchCommand(cmd, { type: 'SET_SCENE3D_SETTINGS' }),
      )
    },
    [compositionId, environment, sendEnvironment],
  )

  return (
    <div className="space-y-2.5" data-testid="scene3d-controls">
      <CameraControls cameras={cameras} parents={parents} compositionId={compositionId} />
      <div className="flex flex-wrap gap-1.5">
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="h-6 gap-1 px-2 text-[11px]"
          data-testid="scene3d-add-camera-btn"
          onClick={handleAddCamera}
        >
          <Camera className="h-3 w-3" />
          <Plus className="h-2.5 w-2.5" />
          {t('scene3d.inspector.cameraTitle')}
        </Button>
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
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="h-6 gap-1 px-2 text-[11px]"
          data-testid="scene3d-add-null-btn"
          title={t('scene3d.inspector.nullHint')}
          onClick={handleAddNull}
        >
          <Axis3d className="h-3 w-3" />
          <Plus className="h-2.5 w-2.5" />
          {t('scene3d.inspector.nullTitle')}
        </Button>
      </div>
      {(!collapsible || scene.hasScene) && (
        <Scene3DEnvironmentPanel
          scope={compositionId ?? 'root'}
          environment={environment}
          onChange={handleEnvironmentChange}
          availableImages={skyImages}
        />
      )}
      {lights.map((light) => (
        <LightInspector
          key={light.id}
          light={light}
          parents={parents}
          onChange={handleLightChange}
          onRemove={handleRemoveLight}
        />
      ))}
    </div>
  )
})
