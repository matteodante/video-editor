import type { MaskVertex } from '@/types/masks'

export interface ItemScreenBounds {
  left: number
  top: number
  width: number
  height: number
}

export interface OverlayPoint {
  x: number
  y: number
}

export interface PenCursorHint {
  position: OverlayPoint
  radius: number
  fill: string
}

export interface PenHandleMark {
  stemEnd: OverlayPoint
  fill: string
}

export interface PenVertexMark {
  position: OverlayPoint
  drawSelectionRing: boolean
  fill: string
  stroke: string
  lineWidth: number
  outHandle: PenHandleMark | null
  inHandle: PenHandleMark | null
}

export interface PenSegmentPair {
  from: MaskVertex
  to: MaskVertex
}

export interface PenSegmentGroup {
  moveTo: OverlayPoint
  pairs: PenSegmentPair[]
  stroke: string
  lineWidth: number
}

export interface PenClosingPreview {
  moveTo: OverlayPoint
  from: MaskVertex
  to: MaskVertex
  stroke: string
  lineWidth: number
  dash: [number, number]
}

export interface PenRubberBand {
  moveTo: OverlayPoint
  to: OverlayPoint
  control: OverlayPoint | null
  stroke: string
  lineWidth: number
  dash: [number, number]
}

export interface PenPathRenderPlan {
  cursorHint: PenCursorHint | null
  segments: PenSegmentGroup | null
  closingPreview: PenClosingPreview | null
  rubberBand: PenRubberBand | null
  vertexMarks: PenVertexMark[]
}

export interface PenPathRenderState {
  bounds: ItemScreenBounds
  projectPoint?: (position: readonly [number, number]) => [number, number]
  vertices: readonly MaskVertex[]
  cursorPos: readonly [number, number] | null
  penDraggingHandle: boolean
  draggingVertexIndex: number | null
  draggingHandle: 'in' | 'out' | null
  selectedVertexIndices: readonly number[]
  hoveredVertexIndex: number | null
  hoveredHandle: 'in' | 'out' | null
  closeRadius: number
}

const PEN_ACCENT = '#22d3ee'
const PEN_PLACED_STROKE = '#22d3ee'
const PEN_FADED_STROKE = 'rgba(34, 211, 238, 0.4)'
const PEN_CURSOR_HINT_FILL = 'rgba(34, 211, 238, 0.5)'
const PEN_CURSOR_HINT_RADIUS = 3
const PEN_DASH: [number, number] = [4, 4]

type PenHandleVisual = 'active' | 'hovered' | 'idle'

const PEN_HANDLE_FILL_BY_VISUAL: Record<PenHandleVisual, string> = {
  active: '#fff',
  hovered: PEN_ACCENT,
  idle: 'rgba(34, 211, 238, 0.6)',
}

type PenVertexVisual =
  | 'selectedActive'
  | 'selected'
  | 'active'
  | 'activeClose'
  | 'closeHovered'
  | 'hovered'
  | 'idle'

const PEN_VERTEX_FILL_BY_VISUAL: Record<PenVertexVisual, string> = {
  selectedActive: '#fde68a',
  selected: '#fef3c7',
  active: '#fff',
  activeClose: '#fff',
  closeHovered: PEN_ACCENT,
  hovered: PEN_ACCENT,
  idle: '#0e7490',
}

const PEN_VERTEX_STROKE_BY_VISUAL: Record<PenVertexVisual, string> = {
  selectedActive: '#f59e0b',
  selected: '#f59e0b',
  active: '#fff',
  activeClose: '#fff',
  closeHovered: '#fff',
  hovered: PEN_ACCENT,
  idle: PEN_ACCENT,
}

const PEN_VERTEX_LINE_WIDTH_BY_VISUAL: Record<PenVertexVisual, number> = {
  selectedActive: 2.5,
  selected: 2.5,
  active: 1.5,
  activeClose: 2.5,
  closeHovered: 2.5,
  hovered: 1.5,
  idle: 1.5,
}

function projectOverlayPoint(
  state: Pick<PenPathRenderState, 'bounds' | 'projectPoint'>,
  position: readonly [number, number],
): OverlayPoint {
  if (state.projectPoint) {
    const [x, y] = state.projectPoint(position)
    return { x, y }
  }
  return {
    x: state.bounds.left + position[0] * state.bounds.width,
    y: state.bounds.top + position[1] * state.bounds.height,
  }
}

function projectOverlayHandlePoint(
  state: Pick<PenPathRenderState, 'bounds' | 'projectPoint'>,
  anchor: readonly [number, number],
  offset: readonly [number, number],
): OverlayPoint {
  return projectOverlayPoint(state, [anchor[0] + offset[0], anchor[1] + offset[1]])
}

function resolvePenHandleVisual(isActive: boolean, isHovered: boolean): PenHandleVisual {
  if (isActive) return 'active'
  return isHovered ? 'hovered' : 'idle'
}

function resolvePenVertexVisual(
  isSelected: boolean,
  isActive: boolean,
  isCloseHovered: boolean,
  isHovered: boolean,
): PenVertexVisual {
  if (isSelected) return isActive ? 'selectedActive' : 'selected'
  if (isActive) return isCloseHovered ? 'activeClose' : 'active'
  if (isCloseHovered) return 'closeHovered'
  return isHovered ? 'hovered' : 'idle'
}

function isPenCloseHovered(
  state: PenPathRenderState,
  positions: readonly OverlayPoint[],
): boolean {
  if (positions.length < 3 || !state.cursorPos) return false
  const first = positions[0]!
  const cursor = projectOverlayPoint(state, state.cursorPos)
  return Math.hypot(cursor.x - first.x, cursor.y - first.y) < state.closeRadius
}

function buildPenSegmentGroup(
  state: PenPathRenderState,
  positions: readonly OverlayPoint[],
): PenSegmentGroup {
  const pairs: PenSegmentPair[] = []
  for (let i = 0; i < state.vertices.length - 1; i++) {
    pairs.push({ from: state.vertices[i]!, to: state.vertices[i + 1]! })
  }
  return { moveTo: positions[0]!, pairs, stroke: PEN_PLACED_STROKE, lineWidth: 1.5 }
}

function buildPenClosingPreview(
  state: PenPathRenderState,
  positions: readonly OverlayPoint[],
  isClosing: boolean,
): PenClosingPreview | null {
  if (!isClosing) return null
  const lastIndex = positions.length - 1
  return {
    moveTo: positions[lastIndex]!,
    from: state.vertices[lastIndex]!,
    to: state.vertices[0]!,
    stroke: PEN_FADED_STROKE,
    lineWidth: 1,
    dash: PEN_DASH,
  }
}

function buildPenRubberBand(
  state: PenPathRenderState,
  positions: readonly OverlayPoint[],
  isClosing: boolean,
): PenRubberBand | null {
  if (!state.cursorPos || state.penDraggingHandle || isClosing) return null
  const lastIndex = positions.length - 1
  const last = state.vertices[lastIndex]!
  const hasOutHandle = last.outHandle[0] !== 0 || last.outHandle[1] !== 0
  return {
    moveTo: positions[lastIndex]!,
    to: projectOverlayPoint(state, state.cursorPos),
    control: hasOutHandle
      ? projectOverlayHandlePoint(state, last.position, last.outHandle)
      : null,
    stroke: PEN_FADED_STROKE,
    lineWidth: 1,
    dash: PEN_DASH,
  }
}

function buildPenHandleMark(
  state: PenPathRenderState,
  vertex: MaskVertex,
  index: number,
  handleType: 'in' | 'out',
): PenHandleMark | null {
  const handle = handleType === 'in' ? vertex.inHandle : vertex.outHandle
  if (handle[0] === 0 && handle[1] === 0) return null

  const isActive = state.draggingVertexIndex === index && state.draggingHandle === handleType
  const isHovered = state.hoveredVertexIndex === index && state.hoveredHandle === handleType
  return {
    stemEnd: projectOverlayHandlePoint(state, vertex.position, handle),
    fill: PEN_HANDLE_FILL_BY_VISUAL[resolvePenHandleVisual(isActive, isHovered)],
  }
}

function buildPenVertexMark(
  state: PenPathRenderState,
  position: OverlayPoint,
  index: number,
  isCloseHovered: boolean,
): PenVertexMark {
  const vertex = state.vertices[index]!
  const isSelected = state.selectedVertexIndices.includes(index)
  const isActive = state.draggingVertexIndex === index && state.draggingHandle === null
  const isHovered = state.hoveredVertexIndex === index && state.hoveredHandle === null
  const visual = resolvePenVertexVisual(
    isSelected,
    isActive,
    index === 0 && isCloseHovered,
    isHovered,
  )

  return {
    position,
    drawSelectionRing: isSelected,
    fill: PEN_VERTEX_FILL_BY_VISUAL[visual],
    stroke: PEN_VERTEX_STROKE_BY_VISUAL[visual],
    lineWidth: PEN_VERTEX_LINE_WIDTH_BY_VISUAL[visual],
    outHandle: buildPenHandleMark(state, vertex, index, 'out'),
    inHandle: buildPenHandleMark(state, vertex, index, 'in'),
  }
}

function buildPenVertexMarks(
  state: PenPathRenderState,
  positions: readonly OverlayPoint[],
  isCloseHovered: boolean,
): PenVertexMark[] {
  const marks: PenVertexMark[] = []
  for (let index = 0; index < positions.length; index++) {
    marks.push(buildPenVertexMark(state, positions[index]!, index, isCloseHovered))
  }
  return marks
}

export function planPenPathRender(state: PenPathRenderState): PenPathRenderPlan {
  const positions = state.vertices.map((vertex) => projectOverlayPoint(state, vertex.position))

  if (positions.length === 0) {
    return {
      cursorHint: state.cursorPos
        ? {
            position: projectOverlayPoint(state, state.cursorPos),
            radius: PEN_CURSOR_HINT_RADIUS,
            fill: PEN_CURSOR_HINT_FILL,
          }
        : null,
      segments: null,
      closingPreview: null,
      rubberBand: null,
      vertexMarks: [],
    }
  }

  const isClosing =
    state.vertices.length >= 3 && state.draggingVertexIndex === 0 && state.draggingHandle === 'out'
  const closeHovered = isPenCloseHovered(state, positions)

  return {
    cursorHint: null,
    segments: buildPenSegmentGroup(state, positions),
    closingPreview: buildPenClosingPreview(state, positions, isClosing),
    rubberBand: buildPenRubberBand(state, positions, isClosing),
    vertexMarks: buildPenVertexMarks(state, positions, closeHovered),
  }
}
