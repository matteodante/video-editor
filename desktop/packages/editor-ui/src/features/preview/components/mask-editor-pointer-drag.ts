import type { MaskVertex } from '@/types/masks'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
import type { ItemKeyframes } from '@/types/keyframe'
import type { Transform } from '../types/gizmo'
import type { MaskHit, PenHit } from './mask-editor-hit-testing'
import { cloneVertices } from './mask-editor-overlay-utils'
import { worldToLocalTransform } from '@/shared/utils/transform-parenting'
import { resolveGizmoCommitParentWorld } from '../utils/gizmo-transform-commit'

export function normToCanvasPoint(
  pos: readonly [number, number],
  transform: Transform,
  projectSize: { width: number; height: number },
): [number, number] {
  const left = projectSize.width / 2 + transform.x - transform.width / 2
  const top = projectSize.height / 2 + transform.y - transform.height / 2
  const anchorX = transform.anchorX ?? transform.width / 2
  const anchorY = transform.anchorY ?? transform.height / 2
  const pivotX = left + anchorX
  const pivotY = top + anchorY
  const sx = transform.flipHorizontal ? -1 : 1
  const sy = transform.flipVertical ? -1 : 1
  const rad = (transform.rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  const fx = (pos[0] * transform.width - anchorX) * sx
  const fy = (pos[1] * transform.height - anchorY) * sy
  return [pivotX + fx * cos - fy * sin, pivotY + fx * sin + fy * cos]
}

export function canvasToNormPoint(
  canvasPos: readonly [number, number],
  transform: Transform,
  projectSize: { width: number; height: number },
): [number, number] {
  const width = Math.max(Math.abs(transform.width), Number.EPSILON)
  const height = Math.max(Math.abs(transform.height), Number.EPSILON)
  const left = projectSize.width / 2 + transform.x - transform.width / 2
  const top = projectSize.height / 2 + transform.y - transform.height / 2
  const anchorX = transform.anchorX ?? transform.width / 2
  const anchorY = transform.anchorY ?? transform.height / 2
  const pivotX = left + anchorX
  const pivotY = top + anchorY
  const sx = transform.flipHorizontal ? -1 : 1
  const sy = transform.flipVertical ? -1 : 1
  const rad = (transform.rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  const dx = canvasPos[0] - pivotX
  const dy = canvasPos[1] - pivotY
  const unrotX = dx * cos + dy * sin
  const unrotY = -dx * sin + dy * cos
  return [(unrotX * sx + anchorX) / width, (unrotY * sy + anchorY) / height]
}

export function resolveWorldToLocalMaskTransform(params: {
  item: TimelineItem
  worldTransform: Transform
  canvas: CanvasSettings
  frame: number
  getItem: (itemId: string) => TimelineItem | undefined
  getKeyframes: (itemId: string) => ItemKeyframes | undefined
}): ResolvedTransform {
  const worldResolved: ResolvedTransform = {
    x: params.worldTransform.x,
    y: params.worldTransform.y,
    width: params.worldTransform.width,
    height: params.worldTransform.height,
    anchorX: params.worldTransform.anchorX ?? params.worldTransform.width / 2,
    anchorY: params.worldTransform.anchorY ?? params.worldTransform.height / 2,
    rotation: params.worldTransform.rotation,
    opacity: params.worldTransform.opacity,
    cornerRadius: params.worldTransform.cornerRadius ?? 0,
  }
  if (!params.item.transformParent) {
    return worldResolved
  }
  const parentWorld = resolveGizmoCommitParentWorld({
    item: params.item,
    canvas: params.canvas,
    frame: params.frame,
    getItem: params.getItem,
    getKeyframes: params.getKeyframes,
  })
  return worldToLocalTransform(worldResolved, params.item.transformParent, parentWorld)
}

export type EditDragState =
  | {
      type: 'vertex' | 'handle'
      startVertices: MaskVertex[]
      vertexIndex: number
      handleType: 'in' | 'out' | null
      startCanvasPos: [number, number]
    }
  | {
      type: 'shape'
      startTransform: Transform
      interactionId: number
    }
  | {
      type: 'marquee'
      startScreenPos: [number, number]
      currentScreenPos: [number, number]
      hasMoved: boolean
    }

export function createVertexHandleDragState(
  vertices: MaskVertex[],
  hit: MaskHit,
  canvasPos: [number, number],
): Extract<EditDragState, { type: 'vertex' | 'handle' }> | null {
  if (hit.type === 'vertex') {
    return {
      type: 'vertex',
      startVertices: cloneVertices(vertices),
      vertexIndex: hit.index,
      handleType: null,
      startCanvasPos: canvasPos,
    }
  }

  if (hit.type === 'inHandle' || hit.type === 'outHandle') {
    return {
      type: 'handle',
      startVertices: cloneVertices(vertices),
      vertexIndex: hit.index,
      handleType: hit.type === 'inHandle' ? 'in' : 'out',
      startCanvasPos: canvasPos,
    }
  }

  return null
}

export type PenInteraction =
  | {
      type: 'create'
      vertexIndex: number
      startScreenPos: [number, number]
    }
  | {
      type: 'close-or-drag' | 'vertex' | 'handle'
      vertexIndex: number
      handleType: 'in' | 'out' | null
      startScreenPos: [number, number]
      startCanvasPos: [number, number]
      startVertices: MaskVertex[]
      hasMoved: boolean
    }

export type PenDragStart =
  | { kind: 'vertex'; index: number }
  | { kind: 'handle'; index: number; handleType: 'in' | 'out' }

const PEN_CLOSING_MIN_VERTICES = 3

function isPenClosingVertex(hit: PenHit, vertexCount: number): boolean {
  return hit.type === 'vertex' && hit.index === 0 && vertexCount >= PEN_CLOSING_MIN_VERTICES
}

export function resolvePenHitHandle(hit: PenHit): 'in' | 'out' | null {
  if (hit.type === 'inHandle') {
    return 'in'
  }

  return hit.type === 'outHandle' ? 'out' : null
}

export function createPenHitInteraction(params: {
  hit: PenHit
  screenPos: [number, number]
  canvasPos: [number, number]
  vertices: MaskVertex[]
}): PenInteraction {
  const { hit, screenPos, canvasPos, vertices } = params
  const isClosingVertex = isPenClosingVertex(hit, vertices.length)

  return {
    type: hit.type === 'vertex' ? (isClosingVertex ? 'close-or-drag' : 'vertex') : 'handle',
    vertexIndex: hit.index,
    handleType: isClosingVertex ? 'out' : resolvePenHitHandle(hit),
    startScreenPos: screenPos,
    startCanvasPos: canvasPos,
    startVertices: cloneVertices(vertices),
    hasMoved: false,
  }
}

export function resolvePenPointerDownDragStart(
  hit: PenHit,
  vertexCount: number,
): PenDragStart | null {
  const handleType = resolvePenHitHandle(hit)
  if (handleType) {
    return { kind: 'handle', index: hit.index, handleType }
  }

  if (hit.type === 'vertex' && !isPenClosingVertex(hit, vertexCount)) {
    return { kind: 'vertex', index: hit.index }
  }

  return null
}

export function resolvePenDragStart(interaction: PenInteraction): PenDragStart | null {
  if (interaction.type === 'create') {
    return null
  }

  if (interaction.type === 'vertex') {
    return { kind: 'vertex', index: interaction.vertexIndex }
  }

  const handleType =
    interaction.type === 'close-or-drag' ? (interaction.handleType ?? 'in') : interaction.handleType

  return handleType ? { kind: 'handle', index: interaction.vertexIndex, handleType } : null
}

export function dragVerticesByCanvasDelta(params: {
  startVertices: MaskVertex[]
  vertexIndex: number
  handleType: 'in' | 'out' | null
  dx: number
  dy: number
  itemWidth: number
  itemHeight: number
  rotation?: number
  flipHorizontal?: boolean
  flipVertical?: boolean
  breakTangents: boolean
  smoothTangentOnDrag: boolean
}): MaskVertex[] {
  const {
    startVertices,
    vertexIndex,
    handleType,
    dx,
    dy,
    itemWidth,
    itemHeight,
    rotation = 0,
    flipHorizontal = false,
    flipVertical = false,
    breakTangents,
    smoothTangentOnDrag,
  } = params
  const rad = (rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  const sx = flipHorizontal ? -1 : 1
  const sy = flipVertical ? -1 : 1
  const localDx = (dx * cos + dy * sin) * sx
  const localDy = (-dx * sin + dy * cos) * sy

  const nextVertices = cloneVertices(startVertices)
  const vertex = nextVertices[vertexIndex]!
  const origin = startVertices[vertexIndex]!

  if (handleType === null) {
    vertex.position[0] = origin.position[0] + localDx / itemWidth
    vertex.position[1] = origin.position[1] + localDy / itemHeight
    return nextVertices
  }

  const originHandle = handleType === 'in' ? origin.inHandle : origin.outHandle
  const nextHandle: [number, number] = [
    originHandle[0] + localDx / itemWidth,
    originHandle[1] + localDy / itemHeight,
  ]

  if (smoothTangentOnDrag && !breakTangents) {
    vertex.tangentMode = 'smooth'
  }

  applyDraggedHandle(vertex, handleType, nextHandle, breakTangents)
  return nextVertices
}

function applyDraggedHandle(
  vertex: MaskVertex,
  handleType: 'in' | 'out',
  nextHandle: [number, number],
  breakTangents: boolean,
): void {
  const oppositeKey = handleType === 'in' ? 'outHandle' : 'inHandle'
  const selectedKey = handleType === 'in' ? 'inHandle' : 'outHandle'
  vertex[selectedKey] = nextHandle

  if (breakTangents || vertex.tangentMode === 'broken' || vertex.tangentMode === 'corner') {
    if (breakTangents) vertex.tangentMode = 'broken'
    return
  }

  const nextLength = Math.hypot(nextHandle[0], nextHandle[1])
  const opposite = vertex[oppositeKey]
  const oppositeLength = Math.hypot(opposite[0], opposite[1])
  if (vertex.tangentMode === 'continuous' && nextLength > Number.EPSILON) {
    const scale = oppositeLength / nextLength
    vertex[oppositeKey] = [-nextHandle[0] * scale, -nextHandle[1] * scale]
  } else {
    vertex[oppositeKey] = [-nextHandle[0], -nextHandle[1]]
    vertex.tangentMode = 'smooth'
  }
}
