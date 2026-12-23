import { useEffect } from 'react'
import type { EditorCommand, LayerLayout3d } from '@editor/host-bridge'
import { getHostBridge } from '@/studio/desktop/bridge'
import {
  getAutoKeyframeOperation,
  getVectorAutoKeyframeOperation,
  type AutoKeyframeOperation,
} from '@/features/preview/deps/keyframes'
import {
  applyAutoKeyframeOperations,
  serializeItemPatchesForSession,
  useKeyframesStore,
  useSessionStore,
} from '@/features/preview/deps/timeline-store'
import type { AnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type { CameraViewPreset, CustomCameraOrbit, Transform3DState, Vec3 } from './math3d'
import { hydrateTransform3DFromRecord, useScene3DViewportStore } from './scene3d-viewport-store'
import { latestAxes, rememberSentAxes } from './sent-axes'

/** Keeps the store on the engine's layout of the frame the paused preview shows. */
export function useScene3dLayouts(options: {
  enabled: boolean
  paused: boolean
  frame: number
  compositionId: string | null
  viewPreset: CameraViewPreset
  customOrbit: CustomCameraOrbit
}): void {
  const { enabled, paused, frame, compositionId, viewPreset, customOrbit } = options
  const revision = useSessionStore((s) => s.revision)
  // An orbit only moves the custom views.
  const orbit = viewPreset.startsWith('customView') ? customOrbit : undefined

  useEffect(() => {
    const { setLayouts, layoutsByItemId } = useScene3DViewportStore.getState()
    const query = getHostBridge()?.session?.scene3dLayout
    if (!enabled || !query) {
      if (Object.keys(layoutsByItemId).length > 0) setLayouts([], revision)
      return
    }
    if (!paused) return
    let current = true
    query(frame, { viewPreset, customOrbit: orbit }, compositionId).then(
      (layouts) => current && setLayouts(layouts, revision),
      () => current && setLayouts([], revision),
    )
    return () => {
      current = false
    }
  }, [compositionId, enabled, frame, orbit, paused, revision, viewPreset])

  // Without a preview nobody keeps the layouts up to date.
  useEffect(() => () => useScene3DViewportStore.getState().setLayouts([], 0), [])
}

/**
 * True from an edit of the layer until the engine has placed it again: its layout still has the
 * values from before the edit, and showing them would make the edit jump back for a moment.
 */
export function useIsLayoutOutdated(itemId: string | null): boolean {
  const revision = useSessionStore((s) => s.revision)
  return useScene3DViewportStore(
    (s) => itemId !== null && s.layoutsByItemId[itemId] !== undefined && s.layoutsRevision !== revision,
  )
}

/** The engine answers in single precision: 0.1 comes back as 0.10000000149. */
function rounded(value: Vec3): Vec3 {
  const round = (n: number) => Math.round(n * 1000) / 1000
  return [round(value[0]), round(value[1]), round(value[2])]
}

/** A layer's stored 3D values with the ones it has at the playhead, when it is on screen there. */
export function transform3dAtPlayhead(
  record: unknown,
  layout: LayerLayout3d | undefined,
): Transform3DState {
  const stored = hydrateTransform3DFromRecord(record)
  if (!stored.is3d || !layout) return stored
  return {
    ...stored,
    position: rounded(layout.position),
    anchor: rounded(layout.anchor),
    scale: rounded(layout.scale),
    rotation: rounded(layout.rotation),
    orientation: rounded(layout.orientation),
  }
}

type Group = 'position' | 'anchor' | 'scale' | 'rotation' | 'orientation'

/**
 * The lane of each axis; the orientation has none here. X and Y of the anchor have one only where
 * the flat anchor is animated: the renderer then reads that and not the 3D value.
 */
function lanesOf(itemId: string): Record<Group, readonly (AnimatableProperty | null)[]> {
  const lanes = useKeyframesStore.getState().keyframesByItemId[itemId]?.properties
  const animated = (property: AnimatableProperty) =>
    lanes?.some((lane) => lane.property === property && lane.keyframes.length > 0) ? property : null
  return {
    position: ['x', 'y', 'z'],
    anchor: [animated('anchorX'), animated('anchorY'), 'anchorZ'],
    scale: ['scaleX', 'scaleY', 'scaleZ'],
    rotation: ['rotationX', 'rotationY', rotationZProperty(lanes)],
    orientation: [null, null, null],
  }
}

/** Z turns with its own lane if the layer has one, else with the flat `rotation`. */
export function rotationZProperty(
  lanes: readonly { property: AnimatableProperty }[] | undefined,
): AnimatableProperty {
  return lanes?.some((lane) => lane.property === 'rotationZ') ? 'rotationZ' : 'rotation'
}

interface CommitTransform3dInput {
  item: TimelineItem
  record: unknown
  /** What the person saw before the edit, and what they left. */
  shown: Transform3DState
  next: Transform3DState
  frame: number
  compositionId: string | undefined
}

/**
 * Writes an edit of the 3D transform as one undo step: an axis with keyframes takes one at the
 * playhead, the others change the stored value. Axes nobody touched keep what they had.
 */
export function commitTransform3d({
  item,
  record,
  shown,
  next,
  frame,
  compositionId,
}: CommitTransform3dInput): void {
  const stored = hydrateTransform3DFromRecord(record)
  const scope = compositionId ? { composition_id: compositionId } : {}
  if (next.is3d !== stored.is3d) {
    applyAutoKeyframeOperations(
      [],
      [{ op: 'setLayer3d', ...scope, item_id: item.id, is_3d: next.is3d }],
    )
    return
  }

  const itemKeyframes = useKeyframesStore.getState().keyframesByItemId[item.id]
  const lanes = lanesOf(item.id)
  const flat = item.transform
  // The renderer reads the flat value of these where the 3D one is zero.
  const flatValues: Partial<Record<Group, readonly (number | undefined)[]>> = {
    position: [flat?.x, flat?.y, undefined],
    rotation: [undefined, undefined, flat?.rotation],
  }
  const operations: AutoKeyframeOperation[] = []
  const patch: Record<string, unknown> = {}
  const clearedFlat: Record<string, number> = {}

  // The flat anchor counts from the corner of the layer, the 3D one from its middle. A clip may
  // have no stored size, or an animated one, so the engine's answer comes first.
  const size = useScene3DViewportStore.getState().layoutsByItemId[item.id]?.size
  const corner = [(size?.[0] ?? flat?.width ?? 0) / 2, (size?.[1] ?? flat?.height ?? 0) / 2]
  const owner = { kind: 'layer', id: item.id, compositionId } as const
  const sent: Array<[Group, readonly number[]]> = []
  const vectors = new Set<Group>()
  for (const group of ['position', 'anchor'] as const) {
    const [x, y] = next[group]
    if (x === shown[group][0] && y === shown[group][1]) continue
    if (!itemKeyframes?.vectorProperties?.some((lane) => lane.property === group)) continue
    const value = group === 'anchor' ? { x: x + corner[0]!, y: y + corner[1]! } : { x, y }
    const vector = getVectorAutoKeyframeOperation(item, itemKeyframes, group, value, frame)
    if (!vector) continue
    operations.push(vector)
    vectors.add(group)
  }

  for (const group of Object.keys(lanes) as Group[]) {
    let wroteStored = false
    const latest = latestAxes(owner, group, stored[group])
    const values = latest.map((value, axis) => {
      const flatValue = flatValues[group]?.[axis]
      // A vector just sent has the flat value in it already, or cleared it.
      const kept = value === 0 && flatValue && latest === stored[group] ? flatValue : value
      const edited = next[group][axis]!
      if (edited === shown[group][axis] || (vectors.has(group) && axis < 2)) return kept
      const property = lanes[group][axis]
      const operation =
        property &&
        getAutoKeyframeOperation(
          item,
          itemKeyframes,
          property,
          group === 'anchor' && axis < 2 ? edited + corner[axis]! : edited,
          frame,
        )
      if (operation) {
        operations.push(operation)
        return kept
      }
      wroteStored = true
      if (edited === 0 && flatValue) {
        clearedFlat[group === 'rotation' ? 'rotation' : axis === 0 ? 'x' : 'y'] = 0
      }
      return edited
    })
    if (wroteStored) {
      patch[group] = values
      sent.push([group, values])
    }
  }
  if (next.collapseTransformations !== stored.collapseTransformations) {
    patch.collapseTransformations = next.collapseTransformations
  }

  const commands: EditorCommand[] = []
  if (Object.keys(clearedFlat).length > 0) {
    commands.push({
      op: 'patchItems',
      ...scope,
      patches_json: serializeItemPatchesForSession([
        { id: item.id, transform: { ...flat, ...clearedFlat } },
      ]),
      repair_transitions: false,
    })
  }
  if (Object.keys(patch).length > 0) {
    commands.push({ op: 'setTransform3d', ...scope, item_id: item.id, patch })
  }
  applyAutoKeyframeOperations(operations, commands)
  for (const [group, values] of sent) rememberSentAxes(owner, group, values)
}
