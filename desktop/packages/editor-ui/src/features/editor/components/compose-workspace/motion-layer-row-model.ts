import type { TFunction } from 'i18next'
import type { LucideIcon } from 'lucide-react'
import {
  Box,
  Captions,
  Crosshair,
  Image as ImageIcon,
  Layers,
  Music,
  Square,
  Sticker,
  Type,
  Video,
} from 'lucide-react'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  getKeyframeEditorProperties,
  getProceduralBands,
} from '@/features/editor/deps/timeline-motion'
import {
  getTextMotionTimelineBands,
  type TextMotionTimelineBand,
} from '@/shared/timeline/text-motion-timeline'
import { isNullLayer } from '@/shared/timeline/null-layer'
import type { TransformParentCandidate } from '../transform-parent/transform-parent-candidates'
import { getVisibleMotionPathProperties } from './motion-path-property-visibility'
import type { InlineCurveState } from './motion-timeline-primitives'
import type { RowReorderDragState } from './motion-row-reorder'

export interface LayerEntry {
  item: TimelineItem
  track: TimelineTrack | undefined
}

export type MotionRow =
  | { kind: 'group'; track: TimelineTrack; items: TimelineItem[] }
  | { kind: 'layer'; item: TimelineItem; track: TimelineTrack | undefined; depth: number }

function getLayerParentCandidates(
  layerEntries: readonly LayerEntry[],
  itemId: string,
): TransformParentCandidate[] {
  const candidates: TransformParentCandidate[] = []
  layerEntries.forEach((entry, layerIndex) => {
    const candidate = entry.item
    if (candidate.id === itemId) return
    if (candidate.type === 'audio' || candidate.type === 'adjustment') return
    candidates.push({ item: candidate, mark: `${layerIndex + 1}.` })
  })
  return candidates
}

interface LayerPropertyVisibilityInput {
  properties: readonly AnimatableProperty[]
  propertyFilter: 'all' | 'keyframed'
  textMotionBands: readonly TextMotionTimelineBand[]
  proceduralBands: ReadonlyMap<AnimatableProperty, unknown>
  itemKeyframes: ItemKeyframes | undefined
}

function isKeyedOrProceduralProperty(
  property: AnimatableProperty,
  input: LayerPropertyVisibilityInput,
): boolean {
  if (input.proceduralBands.has(property)) return true
  const keyed = input.itemKeyframes?.properties.some(
    (entry) => entry.property === property && entry.keyframes.length > 0,
  )
  return keyed === true
}

function hasVisibleLayerChildProperties(input: LayerPropertyVisibilityInput): boolean {
  if (input.propertyFilter === 'all') return true
  if (input.textMotionBands.length > 0) return true
  return input.properties.some((property) => isKeyedOrProceduralProperty(property, input))
}

const LAYER_TYPE_ICONS: Record<TimelineItem['type'], LucideIcon> = {
  video: Video,
  audio: Music,
  image: ImageIcon,
  lottie: Sticker,
  gltf: Box,
  text: Type,
  shape: Square,
  adjustment: Layers,
  controller: Crosshair,
  composition: Layers,
  subtitle: Captions,
}

// A project can hold layers the interface has no type for, such as the Null and glTF layers an
// agent adds.
function layerTypeIcon(type: string): LucideIcon {
  if (type === 'null') return Crosshair
  return LAYER_TYPE_ICONS[type as TimelineItem['type']] ?? Box
}

export interface MotionLayerRowModelInput {
  item: TimelineItem
  track: TimelineTrack | undefined
  layerEntries: readonly LayerEntry[]
  itemKeyframes: ItemKeyframes | undefined
  trackById: ReadonlyMap<string, TimelineTrack>
  expandedLayerIdSet: ReadonlySet<string>
  selectedItemIdSet: ReadonlySet<string>
  allPathVertexItemIds: ReadonlySet<string>
  maskEditingItemId: string | null
  selectedPathVertexIndices: readonly number[]
  activeInlineCurve: InlineCurveState | null
  propertyFilter: 'all' | 'keyframed'
  rowReorderDrag: RowReorderDragState | null
  t: TFunction
}

export interface MotionLayerRowModel {
  parentItemId: string | undefined
  parentCandidates: TransformParentCandidate[]
  expanded: boolean
  selected: boolean
  isParentLayerGroupLocked: boolean
  isLayerLocked: boolean
  LayerTypeIcon: LucideIcon
  isPathShape: boolean
  showAllPathVertices: boolean
  properties: AnimatableProperty[]
  textMotionBands: TextMotionTimelineBand[]
  hasProceduralMotion: boolean
  hasVisibleChildProperties: boolean
  isDragging: boolean
  nullObjectNonRenderingLabel: string | undefined
}

function getNullObjectNonRenderingLabel(item: TimelineItem, t: TFunction): string | undefined {
  if (!isNullLayer(item)) return undefined
  return t('editor.compose.nullObjectNonRendering', {
    defaultValue: 'Null Object (does not render)',
  })
}

function resolveParentLayerGroup(
  track: TimelineTrack | undefined,
  trackById: ReadonlyMap<string, TimelineTrack>,
): TimelineTrack | undefined {
  const parentTrackId = track?.parentTrackId
  return parentTrackId ? trackById.get(parentTrackId) : undefined
}

function getRowVisibleProperties(
  input: MotionLayerRowModelInput,
  showAllPathVertices: boolean,
): AnimatableProperty[] {
  const activeInlineCurve = input.activeInlineCurve
  const alwaysInclude =
    activeInlineCurve?.itemId === input.item.id ? activeInlineCurve.property : null
  return getVisibleMotionPathProperties(getKeyframeEditorProperties(input.item, input.itemKeyframes), {
    itemKeyframes: input.itemKeyframes,
    selectedVertexIndices:
      input.maskEditingItemId === input.item.id ? input.selectedPathVertexIndices : [],
    showAllVertices: showAllPathVertices,
    alwaysInclude,
  })
}

export interface MotionGroupRowModel {
  groupSelected: boolean
  groupFrom: number
  groupEnd: number
  groupItemIds: string[]
  groupTrackIds: string[]
  isDragging: boolean
}

export function buildMotionGroupRowModel(input: {
  row: Extract<MotionRow, { kind: 'group' }>
  tracks: readonly TimelineTrack[]
  selectedItemIdSet: ReadonlySet<string>
  rowReorderDrag: RowReorderDragState | null
}): MotionGroupRowModel {
  const { row, tracks, selectedItemIdSet, rowReorderDrag } = input
  const hasItems = row.items.length > 0
  return {
    groupSelected: hasItems && row.items.every((item) => selectedItemIdSet.has(item.id)),
    groupFrom: hasItems ? Math.min(...row.items.map((item) => item.from)) : 0,
    groupEnd: hasItems
      ? Math.max(...row.items.map((item) => item.from + item.durationInFrames))
      : 0,
    groupItemIds: row.items.map((item) => item.id),
    groupTrackIds: tracks
      .filter((track) => track.parentTrackId === row.track.id)
      .map((track) => track.id),
    isDragging: rowReorderDrag?.sourceTrackId === row.track.id,
  }
}

export function buildMotionLayerRowModel(input: MotionLayerRowModelInput): MotionLayerRowModel {
  const { item, track } = input
  const parentLayerGroup = resolveParentLayerGroup(track, input.trackById)
  const isParentLayerGroupLocked = parentLayerGroup?.locked === true
  const showAllPathVertices = input.allPathVertexItemIds.has(item.id)
  const properties = getRowVisibleProperties(input, showAllPathVertices)
  const proceduralBands = getProceduralBands(item.motionModifiers, item.durationInFrames, item.from)
  const textMotionBands = getTextMotionTimelineBands(item)

  return {
    parentItemId: item.transformParent?.parentItemId,
    parentCandidates: getLayerParentCandidates(input.layerEntries, item.id),
    expanded: input.expandedLayerIdSet.has(item.id),
    selected: input.selectedItemIdSet.has(item.id),
    isParentLayerGroupLocked,
    isLayerLocked: track?.locked === true || isParentLayerGroupLocked,
    LayerTypeIcon: layerTypeIcon(item.type),
    isPathShape: item.type === 'shape' && item.shapeType === 'path',
    showAllPathVertices,
    properties,
    textMotionBands,
    hasProceduralMotion: proceduralBands.size > 0 || textMotionBands.length > 0,
    hasVisibleChildProperties: hasVisibleLayerChildProperties({
      properties,
      propertyFilter: input.propertyFilter,
      textMotionBands,
      proceduralBands,
      itemKeyframes: input.itemKeyframes,
    }),
    isDragging: input.rowReorderDrag?.sourceTrackId === track?.id,
    nullObjectNonRenderingLabel: getNullObjectNonRenderingLabel(item, input.t),
  }
}

function compareTracksByOrder(a: TimelineTrack, b: TimelineTrack): number {
  return a.order - b.order || a.id.localeCompare(b.id)
}

function groupLayerEntriesByTrackId(
  layerEntries: readonly LayerEntry[],
): Map<string, LayerEntry[]> {
  const entriesByTrackId = new Map<string, LayerEntry[]>()
  for (const entry of layerEntries) {
    const entries = entriesByTrackId.get(entry.item.trackId) ?? []
    entries.push(entry)
    entriesByTrackId.set(entry.item.trackId, entries)
  }
  return entriesByTrackId
}

function appendTrackRows(
  rows: MotionRow[],
  input: {
    track: TimelineTrack
    entriesByTrackId: ReadonlyMap<string, LayerEntry[]>
    emittedItemIds: Set<string>
    depth: number
  },
): void {
  const { track, entriesByTrackId, emittedItemIds, depth } = input
  for (const entry of entriesByTrackId.get(track.id) ?? []) {
    emittedItemIds.add(entry.item.id)
    rows.push({ kind: 'layer', ...entry, depth })
  }
}

function appendGroupRows(
  rows: MotionRow[],
  input: {
    track: TimelineTrack
    sortedTracks: readonly TimelineTrack[]
    entriesByTrackId: ReadonlyMap<string, LayerEntry[]>
    emittedItemIds: Set<string>
  },
): void {
  const { track, sortedTracks, entriesByTrackId, emittedItemIds } = input
  const childTracks = sortedTracks.filter((candidate) => candidate.parentTrackId === track.id)
  const childItems = childTracks.flatMap((childTrack) =>
    (entriesByTrackId.get(childTrack.id) ?? []).map((entry) => entry.item),
  )
  rows.push({ kind: 'group', track, items: childItems })
  if (track.isCollapsed) {
    childItems.forEach((item) => emittedItemIds.add(item.id))
    return
  }
  for (const childTrack of childTracks) {
    appendTrackRows(rows, { track: childTrack, entriesByTrackId, emittedItemIds, depth: 1 })
  }
}

function appendUnmatchedLayerRows(
  rows: MotionRow[],
  layerEntries: readonly LayerEntry[],
  emittedItemIds: ReadonlySet<string>,
): void {
  for (const entry of layerEntries) {
    if (emittedItemIds.has(entry.item.id)) continue
    rows.push({ kind: 'layer', ...entry, depth: entry.track?.parentTrackId ? 1 : 0 })
  }
}

export function buildMotionRows(
  layerEntries: readonly LayerEntry[],
  tracks: readonly TimelineTrack[],
): MotionRow[] {
  const entriesByTrackId = groupLayerEntriesByTrackId(layerEntries)
  const sortedTracks = [...tracks].sort(compareTracksByOrder)
  const emittedItemIds = new Set<string>()
  const rows: MotionRow[] = []
  for (const track of sortedTracks) {
    if (track.parentTrackId) continue
    if (track.isGroup) {
      appendGroupRows(rows, { track, sortedTracks, entriesByTrackId, emittedItemIds })
      continue
    }
    appendTrackRows(rows, { track, entriesByTrackId, emittedItemIds, depth: 0 })
  }
  appendUnmatchedLayerRows(rows, layerEntries, emittedItemIds)
  return rows
}
