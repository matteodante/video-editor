import type { PointerEvent as ReactPointerEvent, ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Camera, Crosshair, Flashlight, Lightbulb, Sun, type LucideIcon } from 'lucide-react'
import type { CameraLayout3d, LightLayout3d } from '@editor/host-bridge'
import { cn } from '@/shared/ui/cn'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useSelectionStore, type SelectedSceneObject } from '@/shared/state/selection'
import { movePointInPicture, type CameraViewPreset, type GizmoMode3D, type Vec3 } from './math3d'
import { changedAxes, moveLightEdit, steerEdit } from './scene-commands'
import { editGesture, useSceneGesture, type Gesture, type SceneEdit } from './scene-edit'
import { useScene3DViewportStore } from './scene3d-viewport-store'
import { ViewportGizmo3D, type GizmoPose } from './viewport-gizmo-3d'

const LIGHT_ICONS: Record<LightLayout3d['kind'], LucideIcon> = {
  point: Lightbulb,
  spot: Flashlight,
  directional: Sun,
}

const COLORS = {
  camera: { text: 'text-amber-300', stroke: 'stroke-amber-300/80' },
  light: { text: 'text-yellow-100', stroke: 'stroke-yellow-100/80' },
} as const satisfies Record<SelectedSceneObject['kind'], unknown>
const NO_TURN: Vec3 = [0, 0, 0]
const FULL_SIZE: Vec3 = [100, 100, 100]

/** Moves the playhead, also out of a skim of the timeline. */
function goToFrame(frame: number): void {
  const playback = usePlaybackStore.getState()
  playback.setPreviewFrame(null)
  playback.setCurrentFrame(frame)
  usePreviewBridgeStore.getState().setDisplayedFrame(null)
}

/** An object and the edits that put it, its target or its turn somewhere else. */
interface MovableObject {
  readonly kind: SelectedSceneObject['kind']
  readonly Icon: LucideIcon
  readonly layout: CameraLayout3d | LightLayout3d
  readonly rotation: Vec3
  readonly moveTo: (position: Vec3) => SceneEdit
  readonly aimAt: (target: Vec3) => SceneEdit
  readonly turnTo: ((rotation: Vec3) => SceneEdit) | null
}

function movableCamera(
  camera: CameraLayout3d,
  frame: number,
  compositionId: string | null,
): MovableObject {
  const at = { cameraId: camera.id, frame, compositionId }
  return {
    kind: 'camera',
    Icon: Camera,
    layout: camera,
    rotation: camera.rotation,
    moveTo: (position) =>
      steerEdit(at, { type: 'place', position: changedAxes(position, camera.position) }),
    aimAt: (target) =>
      steerEdit(at, {
        type: 'place',
        pointOfInterest: changedAxes(target, camera.target ?? camera.position),
      }),
    turnTo: (rotation) =>
      steerEdit(at, { type: 'place', rotation: changedAxes(rotation, camera.rotation) }),
  }
}

function movableLight(
  light: LightLayout3d,
  frame: number,
  compositionId: string | null,
): MovableObject {
  return {
    kind: 'light',
    Icon: LIGHT_ICONS[light.kind],
    layout: light,
    rotation: NO_TURN,
    moveTo: (position) => moveLightEdit(light, compositionId, { position }, frame),
    aimAt: (target) => moveLightEdit(light, compositionId, { target }, frame),
    turnTo: null,
  }
}

interface HandleProps {
  testId: string
  objectId: string
  /** Canvas pixels. */
  at: readonly [number, number]
  scale: number
  label: string
  isSelected: boolean
  isMovable: boolean
  className: string
  onPress: (event: ReactPointerEvent) => void
  onSelect: () => void
  children: ReactNode
}

function Handle({
  testId,
  objectId,
  at,
  scale,
  label,
  isSelected,
  isMovable,
  className,
  onPress,
  onSelect,
  children,
}: HandleProps) {
  return (
    <button
      type="button"
      data-testid={testId}
      data-object-id={objectId}
      data-gizmo="3d"
      aria-label={label}
      aria-pressed={isSelected}
      style={{ left: at[0] * scale, top: at[1] * scale }}
      className={cn(
        'group pointer-events-auto absolute flex -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-ring',
        isMovable ? 'cursor-grab active:cursor-grabbing' : 'cursor-pointer',
        isSelected ? 'z-10' : 'hover:z-10',
        className,
      )}
      onPointerDown={onPress}
      onClick={(event) => {
        event.stopPropagation()
        onSelect()
      }}
    >
      {children}
      <span
        aria-hidden="true"
        className="pointer-events-none absolute top-full left-1/2 mt-1 hidden -translate-x-1/2 rounded bg-black/75 px-1.5 py-0.5 text-[11px] font-medium whitespace-nowrap text-white group-hover:block group-focus-visible:block"
      >
        {label}
      </span>
    </button>
  )
}

/** Dark under light, so a line shows on any picture. */
function SceneLine({ points, className }: { points: string; className: string }) {
  return (
    <>
      <polyline points={points} className="fill-none stroke-black/50" strokeWidth={3.5} />
      <polyline points={points} className={cn('fill-none', className)} strokeWidth={1.5} />
    </>
  )
}

interface SceneObjectsProps {
  viewportSize: readonly [number, number]
  /** Player pixels for one canvas pixel. */
  scale: number
  viewPreset: CameraViewPreset
  gizmoMode: GizmoMode3D
  /** The frame in the picture. */
  frame: number
  compositionId: string | null
  names: Readonly<Record<string, string>>
  /** Objects on a locked track: they can be selected and nothing else. */
  lockedIds: ReadonlySet<string>
}

/** The cameras and lights of the scene as things to grab, for the views that look at them. */
export function SceneObjects({
  viewportSize,
  scale,
  viewPreset,
  gizmoMode,
  frame,
  compositionId,
  names,
  lockedIds,
}: SceneObjectsProps) {
  const { t } = useTranslation()
  const cameras = useScene3DViewportStore((s) => s.cameras)
  const lights = useScene3DViewportStore((s) => s.lights)
  const selected = useSelectionStore((s) => s.selectedSceneObject)
  const playhead = usePlaybackStore((s) => s.currentFrame)
  const startGesture = useSceneGesture()

  const nameOf = (id: string) => names[id] || id
  const isSelected = (kind: SelectedSceneObject['kind'], id: string) =>
    selected?.kind === kind && selected.id === id
  const select = (kind: SelectedSceneObject['kind'], id: string) =>
    useSelectionStore.getState().selectSceneObject({ kind, id })
  const points = (line: readonly (readonly [number, number])[]) =>
    line.map(([x, y]) => `${x * scale},${y * scale}`).join(' ')

  /** A click selects. A drag selects too, and moves the point along the picture. */
  const press = (
    event: ReactPointerEvent,
    { kind, layout }: MovableObject,
    from: Vec3,
    editTo: (point: Vec3) => SceneEdit,
  ) => {
    if (event.button !== 0) return
    event.preventDefault()
    event.stopPropagation()
    const drag: Gesture = lockedIds.has(layout.id)
      ? { move: () => {}, finish: () => {}, cancel: () => {} }
      : editGesture(
          (dx, dy) => editTo(movePointInPicture(layout.viewProj, from, [dx, dy], viewportSize)),
          compositionId,
        )
    startGesture(event.nativeEvent, {
      ...drag,
      finish: (moved) => {
        if (!isSelected(kind, layout.id)) select(kind, layout.id)
        drag.finish(moved)
      },
    })
  }

  const targetHandle = (object: MovableObject) => {
    const { layout, kind, aimAt } = object
    if (!layout.target || !layout.targetAt) return null
    const { target } = layout
    return (
      <Handle
        key={`${kind}-${layout.id}-target`}
        testId={`scene3d-${kind}-target`}
        objectId={layout.id}
        at={layout.targetAt}
        scale={scale}
        label={t('scene3d.viewport.targetOf', { name: nameOf(layout.id) })}
        isSelected={isSelected(kind, layout.id)}
        isMovable={!lockedIds.has(layout.id)}
        className={cn(
          'h-5 w-5',
          isSelected(kind, layout.id) ? 'text-primary' : COLORS[kind].text,
        )}
        onPress={(event) => press(event, object, target, aimAt)}
        onSelect={() => select(kind, layout.id)}
      >
        <Crosshair className="h-4 w-4 drop-shadow-[0_0_2px_rgb(0_0_0/0.9)]" aria-hidden="true" />
      </Handle>
    )
  }

  const bodyHandle = (object: MovableObject) => {
    const { layout, kind, moveTo, Icon } = object
    if (!layout.at) return null
    return (
      <Handle
        key={`${kind}-${layout.id}`}
        testId={`scene3d-${kind}-handle`}
        objectId={layout.id}
        at={layout.at}
        scale={scale}
        label={nameOf(layout.id)}
        isSelected={isSelected(kind, layout.id)}
        isMovable={!lockedIds.has(layout.id)}
        className={cn(
          'h-6 w-6 border bg-black/65 shadow-sm',
          isSelected(kind, layout.id)
            ? 'border-primary text-primary'
            : ['border-current', COLORS[kind].text],
        )}
        onPress={(event) => press(event, object, layout.position, moveTo)}
        onSelect={() => select(kind, layout.id)}
      >
        <Icon className="h-3.5 w-3.5" aria-hidden="true" />
      </Handle>
    )
  }

  const movable = [
    ...lights.map((light) => movableLight(light, playhead, compositionId)),
    ...cameras.map((camera) => movableCamera(camera, playhead, compositionId)),
  ]
  const held = movable.find(
    ({ kind, layout }) => isSelected(kind, layout.id) && !lockedIds.has(layout.id),
  )
  const pose: GizmoPose | undefined = held && {
    position: held.layout.position,
    rotation: held.rotation,
    scale: FULL_SIZE,
  }

  return (
    <>
      <div className="pointer-events-none absolute inset-0 z-[41] overflow-hidden">
        <svg className="absolute inset-0 h-full w-full" aria-hidden="true">
          {cameras.map((camera) =>
            camera.path.map((line, index) => (
              <SceneLine
                key={`${camera.id}-path-${index}`}
                points={points(line)}
                className={
                  isSelected('camera', camera.id)
                    ? 'stroke-primary'
                    : camera.active
                      ? 'stroke-amber-300'
                      : 'stroke-amber-300/50'
                }
              />
            )),
          )}
          {movable.map(({ kind, layout }) =>
            layout.at && layout.targetAt ? (
              <polyline
                key={`${kind}-${layout.id}-aim`}
                points={points([layout.at, layout.targetAt])}
                strokeDasharray="4 4"
                strokeWidth={1.25}
                className={cn(
                  'fill-none drop-shadow-[0_0_1px_rgb(0_0_0/0.9)]',
                  isSelected(kind, layout.id) ? 'stroke-primary' : COLORS[kind].stroke,
                )}
              />
            ) : null,
          )}
        </svg>

        {cameras.flatMap((camera) =>
          camera.keys.map((key) => {
            const isAtPlayhead = key.frame === frame
            return (
              <button
                key={`${camera.id}-${key.frame}`}
                type="button"
                tabIndex={-1}
                data-testid="scene3d-camera-path-key"
                data-object-id={camera.id}
                data-frame={key.frame}
                data-gizmo="3d"
                aria-label={t('scene3d.viewport.pathKey', {
                  name: nameOf(camera.id),
                  frame: key.frame,
                })}
                aria-current={isAtPlayhead || undefined}
                style={{ left: key.at[0] * scale, top: key.at[1] * scale }}
                className={cn(
                  'pointer-events-auto absolute h-2.5 w-2.5 -translate-x-1/2 -translate-y-1/2 cursor-pointer rounded-full border border-black/70 bg-amber-300 hover:scale-125 focus-visible:ring-2 focus-visible:ring-ring',
                  // Around the camera, which stands on its key here.
                  isAtPlayhead ? 'bg-white outline-2 outline-offset-[10px] outline-white' : 'outline-none',
                )}
                onPointerDown={(event) => {
                  event.preventDefault()
                  event.stopPropagation()
                }}
                onClick={(event) => {
                  event.stopPropagation()
                  select('camera', camera.id)
                  goToFrame(key.frame)
                }}
              />
            )
          }),
        )}
      </div>

      {held && pose && (
        <div className="pointer-events-none absolute inset-0 z-[42]">
          <ViewportGizmo3D
            key={held.layout.id}
            viewportSize={viewportSize}
            viewPreset={viewPreset}
            gizmoMode={gizmoMode === 'rotate' && held.turnTo ? 'rotate' : 'translate'}
            viewProj={held.layout.viewProj}
            pose={pose}
            beginDrag={(poseAt) =>
              editGesture((dx, dy) => {
                const next = poseAt(dx, dy)
                return next.rotation !== pose.rotation && held.turnTo
                  ? held.turnTo(next.rotation)
                  : held.moveTo(next.position)
              }, compositionId)
            }
          />
        </div>
      )}

      {/* Over the arrows, which start under the icon: the icon itself moves along the picture. */}
      <div className="pointer-events-none absolute inset-0 z-[43] overflow-hidden">
        {movable.map(targetHandle)}
        {movable.map(bodyHandle)}
      </div>
    </>
  )
}
