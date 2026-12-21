import type { BoundingBox, Point, Transform } from '../types/gizmo'
import { getDisplayAnchor, getTransformCenter } from './coordinate-transform'

const SNAP_ENTER_THRESHOLD_SCREEN_PX = 8
const SNAP_EXIT_THRESHOLD_SCREEN_PX = 18

function getThresholds(canvasScale: number): { enter: number; exit: number } {
  const scale = canvasScale > 0 ? canvasScale : 1
  return {
    enter: SNAP_ENTER_THRESHOLD_SCREEN_PX / scale,
    exit: SNAP_EXIT_THRESHOLD_SCREEN_PX / scale,
  }
}

function findBestMatch<T extends { pos: number; label?: string }>(
  snapPoints: readonly T[],
  edges: readonly number[],
  currentSnapPositions: ReadonlySet<number>,
  enterThreshold: number,
  exitThreshold: number,
): { snapPoint: T; edge: number; distance: number } | null {
  let best: { snapPoint: T; edge: number; distance: number } | null = null
  for (const sp of snapPoints) {
    const threshold = currentSnapPositions.has(sp.pos) ? exitThreshold : enterThreshold
    for (const edge of edges) {
      const distance = Math.abs(edge - sp.pos)
      if (distance >= threshold) continue
      if (!best || distance < best.distance) {
        best = { snapPoint: sp, edge, distance }
      }
    }
  }
  return best
}

export interface SnapLine {
  type: 'horizontal' | 'vertical'
  position: number
  label?: string
}

interface SnapResult {
  transform: Transform
  snapLines: SnapLine[]
}

function getTranslateSnapPoints(canvasWidth: number, canvasHeight: number) {
  return {
    vertical: [
      { pos: 0, label: 'Edge' },
      { pos: canvasWidth * 0.5, label: '50%' },
      { pos: canvasWidth, label: 'Edge' },
    ],
    horizontal: [
      { pos: 0, label: 'Edge' },
      { pos: canvasHeight * 0.5, label: '50%' },
      { pos: canvasHeight, label: 'Edge' },
    ],
  }
}

function getOtherItemSnapPoints(bounds: BoundingBox[]) {
  const vertical = new Map<number, string>()
  const horizontal = new Map<number, string>()
  for (const b of bounds) {
    vertical.set(b.left, 'Align')
    vertical.set((b.left + b.right) / 2, 'Center')
    vertical.set(b.right, 'Align')
    horizontal.set(b.top, 'Align')
    horizontal.set((b.top + b.bottom) / 2, 'Center')
    horizontal.set(b.bottom, 'Align')
  }
  return {
    vertical: Array.from(vertical, ([pos, label]) => ({ pos, label })),
    horizontal: Array.from(horizontal, ([pos, label]) => ({ pos, label })),
  }
}

function getScaleSnapPoints(canvasWidth: number, canvasHeight: number) {
  return {
    vertical: [
      { pos: 0, label: '0%' },
      { pos: canvasWidth * 0.25, label: '25%' },
      { pos: canvasWidth * 0.5, label: '50%' },
      { pos: canvasWidth * 0.75, label: '75%' },
      { pos: canvasWidth, label: '100%' },
    ],
    horizontal: [
      { pos: 0, label: '0%' },
      { pos: canvasHeight * 0.25, label: '25%' },
      { pos: canvasHeight * 0.5, label: '50%' },
      { pos: canvasHeight * 0.75, label: '75%' },
      { pos: canvasHeight, label: '100%' },
    ],
  }
}

export function computeItemAabb(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
  strokeExpansion: number = 0,
): BoundingBox {
  const b = getItemBounds(transform, canvasWidth, canvasHeight, strokeExpansion)
  return {
    left: b.left,
    top: b.top,
    right: b.right,
    bottom: b.bottom,
    width: b.right - b.left,
    height: b.bottom - b.top,
  }
}

function getItemBounds(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
  strokeExpansion: number = 0,
) {
  const { x: centerX, y: centerY } = getTransformCenter(transform, canvasWidth, canvasHeight)
  const expand = strokeExpansion / 2
  const halfW = transform.width / 2 + expand
  const halfH = transform.height / 2 + expand

  if (!transform.rotation) {
    return {
      left: centerX - halfW,
      right: centerX + halfW,
      top: centerY - halfH,
      bottom: centerY + halfH,
      centerX,
      centerY,
    }
  }

  const displayed = getDisplayAnchor(transform)
  const anchorOffsetX = displayed.x - transform.width / 2
  const anchorOffsetY = displayed.y - transform.height / 2
  const anchorX = centerX + anchorOffsetX
  const anchorY = centerY + anchorOffsetY

  const rad = (transform.rotation * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)

  if (anchorOffsetX === 0 && anchorOffsetY === 0) {
    const ex = Math.abs(halfW * cos) + Math.abs(halfH * sin)
    const ey = Math.abs(halfW * sin) + Math.abs(halfH * cos)
    return {
      left: centerX - ex,
      right: centerX + ex,
      top: centerY - ey,
      bottom: centerY + ey,
      centerX,
      centerY,
    }
  }

  const corners: Array<[number, number]> = [
    [centerX - halfW, centerY - halfH],
    [centerX + halfW, centerY - halfH],
    [centerX + halfW, centerY + halfH],
    [centerX - halfW, centerY + halfH],
  ]
  let left = Infinity
  let right = -Infinity
  let top = Infinity
  let bottom = -Infinity
  for (const [cx, cy] of corners) {
    const dx = cx - anchorX
    const dy = cy - anchorY
    const rx = anchorX + dx * cos - dy * sin
    const ry = anchorY + dx * sin + dy * cos
    if (rx < left) left = rx
    if (rx > right) right = rx
    if (ry < top) top = ry
    if (ry > bottom) bottom = ry
  }

  return {
    left,
    right,
    top,
    bottom,
    centerX: (left + right) / 2,
    centerY: (top + bottom) / 2,
  }
}

export function applySnapping(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
  currentSnapLines: SnapLine[] = [],
  strokeExpansion: number = 0,
  canvasScale: number = 1,
  otherItemBounds: BoundingBox[] = [],
): SnapResult {
  const canvasSnap = getTranslateSnapPoints(canvasWidth, canvasHeight)
  const otherSnap = getOtherItemSnapPoints(otherItemBounds)
  const snapPoints = {
    vertical: [...canvasSnap.vertical, ...otherSnap.vertical],
    horizontal: [...canvasSnap.horizontal, ...otherSnap.horizontal],
  }
  const bounds = getItemBounds(transform, canvasWidth, canvasHeight, strokeExpansion)
  const snapLines: SnapLine[] = []
  const { enter: enterThreshold, exit: exitThreshold } = getThresholds(canvasScale)

  const currentVerticalSnap = currentSnapLines.find((l) => l.type === 'vertical')
  const currentHorizontalSnap = currentSnapLines.find((l) => l.type === 'horizontal')

  let deltaX = 0
  let deltaY = 0

  const xEdges = [bounds.left, bounds.centerX, bounds.right]
  const yEdges = [bounds.top, bounds.centerY, bounds.bottom]
  const currentX = new Set(currentVerticalSnap ? [currentVerticalSnap.position] : [])
  const currentY = new Set(currentHorizontalSnap ? [currentHorizontalSnap.position] : [])

  const bestX = findBestMatch(snapPoints.vertical, xEdges, currentX, enterThreshold, exitThreshold)
  if (bestX) {
    deltaX = bestX.snapPoint.pos - bestX.edge
    snapLines.push({
      type: 'vertical',
      position: bestX.snapPoint.pos,
      label: bestX.snapPoint.label,
    })
  }

  const bestY = findBestMatch(
    snapPoints.horizontal,
    yEdges,
    currentY,
    enterThreshold,
    exitThreshold,
  )
  if (bestY) {
    deltaY = bestY.snapPoint.pos - bestY.edge
    snapLines.push({
      type: 'horizontal',
      position: bestY.snapPoint.pos,
      label: bestY.snapPoint.label,
    })
  }

  const snappedTransform: Transform = {
    ...transform,
    x: Math.round(transform.x + deltaX),
    y: Math.round(transform.y + deltaY),
  }

  return {
    transform: snappedTransform,
    snapLines,
  }
}

export function applyScaleSnapping(
  transform: Transform,
  canvasWidth: number,
  canvasHeight: number,
  currentSnapLines: SnapLine[] = [],
  strokeExpansion: number = 0,
  canvasScale: number = 1,
  maintainAspectRatio: boolean = true,
  resize?: (width: number, height: number) => Transform,
): SnapResult {
  const snapPoints = getScaleSnapPoints(canvasWidth, canvasHeight)
  const bounds = getItemBounds(transform, canvasWidth, canvasHeight, strokeExpansion)
  const snapLines: SnapLine[] = []
  const aspectRatio = transform.width / transform.height
  const { enter: enterThreshold, exit: exitThreshold } = getThresholds(canvasScale)

  const currentVerticalSnaps = currentSnapLines
    .filter((l) => l.type === 'vertical')
    .map((l) => l.position)
  const currentHorizontalSnaps = currentSnapLines
    .filter((l) => l.type === 'horizontal')
    .map((l) => l.position)

  const currentVSet = new Set(currentVerticalSnaps)
  const currentHSet = new Set(currentHorizontalSnaps)

  const widthMatch = findBestMatch(
    snapPoints.vertical,
    [bounds.left, bounds.right],
    currentVSet,
    enterThreshold,
    exitThreshold,
  )
  const heightMatch = findBestMatch(
    snapPoints.horizontal,
    [bounds.top, bounds.bottom],
    currentHSet,
    enterThreshold,
    exitThreshold,
  )

  // Project a unit change through the same pivot/rotation as the drag. The
  // resulting edge travel converts a screen-axis snap to a local size change.
  const projectedSize = (
    match: typeof widthMatch,
    edge: 'left' | 'right' | 'top' | 'bottom',
    horizontal: boolean,
  ) => {
    if (!match) return null
    const width = transform.width + (horizontal ? 1 : maintainAspectRatio ? aspectRatio : 0)
    const height = transform.height + (horizontal ? maintainAspectRatio ? 1 / aspectRatio : 0 : 1)
    const grown = resize ? resize(width, height) : { ...transform, width, height }
    const next = getItemBounds(grown, canvasWidth, canvasHeight, strokeExpansion)
    const travel = next[edge] - bounds[edge]
    if (Math.abs(travel) < 1e-6) return null
    const size = horizontal ? transform.width : transform.height
    const change = (match.snapPoint.pos - match.edge) / travel
    // A guide near a nearly stationary pivot must not magnify a tiny pointer
    // movement beyond the normal two-sided snapping range.
    if (Math.abs(change) > exitThreshold * 2) return null
    return { distance: match.distance, newValue: size + change }
  }
  const radians = transform.rotation * Math.PI / 180
  const swapped = Math.abs(Math.sin(radians)) > Math.abs(Math.cos(radians))
  const x = projectedSize(widthMatch, widthMatch?.edge === bounds.left ? 'left' : 'right', !swapped)
  const y = projectedSize(heightMatch, heightMatch?.edge === bounds.top ? 'top' : 'bottom', swapped)
  const bestWidth = swapped ? y : x
  const bestHeight = swapped ? x : y
  if (!bestWidth && !bestHeight) {
    return {
      transform: resize ? resize(Math.round(transform.width), Math.round(transform.height)) : {
        ...transform,
        x: Math.round(transform.x),
        y: Math.round(transform.y),
        width: Math.round(transform.width),
        height: Math.round(transform.height),
      },
      snapLines: [],
    }
  }

  let newWidth: number
  let newHeight: number

  if (maintainAspectRatio) {
    const chooseWidth = bestWidth && (!bestHeight || bestWidth.distance <= bestHeight.distance)
    if (chooseWidth && bestWidth) {
      newWidth = bestWidth.newValue
      newHeight = newWidth / aspectRatio
    } else if (bestHeight) {
      newHeight = bestHeight.newValue
      newWidth = newHeight * aspectRatio
    } else {
      newWidth = transform.width
      newHeight = transform.height
    }
  } else {
    newWidth = bestWidth ? bestWidth.newValue : transform.width
    newHeight = bestHeight ? bestHeight.newValue : transform.height
  }

  let newX = transform.x
  let newY = transform.y

  const sizeTolerance = 15

  if (Math.abs(newWidth - canvasWidth) < sizeTolerance) {
    newWidth = canvasWidth
    if (maintainAspectRatio) newHeight = newWidth / aspectRatio
    newX = 0
  }

  if (Math.abs(newHeight - canvasHeight) < sizeTolerance) {
    newHeight = canvasHeight
    if (maintainAspectRatio) newWidth = newHeight * aspectRatio
    newY = 0
  }

  let finalWidth = Math.round(Math.max(20, newWidth))
  let finalHeight = Math.round(Math.max(20, newHeight))
  let finalX = Math.round(newX)
  let finalY = Math.round(newY)

  const finalTolerance = 5
  if (Math.abs(finalWidth - canvasWidth) <= finalTolerance) {
    finalWidth = canvasWidth
    finalX = 0
  }
  if (Math.abs(finalHeight - canvasHeight) <= finalTolerance) {
    finalHeight = canvasHeight
    finalY = 0
  }

  const snappedTransform: Transform = resize ? resize(finalWidth, finalHeight) : {
    ...transform,
    x: finalX,
    y: finalY,
    width: finalWidth,
    height: finalHeight,
  }

  const edgeTolerance = 3
  const snappedBounds = getItemBounds(snappedTransform, canvasWidth, canvasHeight, strokeExpansion)
  for (const snapPoint of snapPoints.vertical) {
    if (Math.abs(snappedBounds.left - snapPoint.pos) < edgeTolerance) {
      snapLines.push({ type: 'vertical', position: snapPoint.pos, label: snapPoint.label })
    }
    if (Math.abs(snappedBounds.right - snapPoint.pos) < edgeTolerance) {
      snapLines.push({ type: 'vertical', position: snapPoint.pos, label: snapPoint.label })
    }
  }

  for (const snapPoint of snapPoints.horizontal) {
    if (Math.abs(snappedBounds.top - snapPoint.pos) < edgeTolerance) {
      snapLines.push({ type: 'horizontal', position: snapPoint.pos, label: snapPoint.label })
    }
    if (Math.abs(snappedBounds.bottom - snapPoint.pos) < edgeTolerance) {
      snapLines.push({ type: 'horizontal', position: snapPoint.pos, label: snapPoint.label })
    }
  }

  return {
    transform: snappedTransform,
    snapLines,
  }
}

function groupBoundsToVirtualTransform(
  bounds: BoundingBox,
  canvasWidth: number,
  canvasHeight: number,
): Transform {
  return {
    x: (bounds.left + bounds.right) / 2 - canvasWidth / 2,
    y: (bounds.top + bounds.bottom) / 2 - canvasHeight / 2,
    width: bounds.width,
    height: bounds.height,
    rotation: 0,
    opacity: 1,
  }
}

export function applyGroupTranslationSnapping(
  postTranslateBounds: BoundingBox,
  canvasWidth: number,
  canvasHeight: number,
  currentSnapLines: SnapLine[] = [],
  canvasScale: number = 1,
  otherItemBounds: BoundingBox[] = [],
): { deltaX: number; deltaY: number; snapLines: SnapLine[] } {
  const virtual = groupBoundsToVirtualTransform(postTranslateBounds, canvasWidth, canvasHeight)
  const { transform: snapped, snapLines } = applySnapping(
    virtual,
    canvasWidth,
    canvasHeight,
    currentSnapLines,
    0,
    canvasScale,
    otherItemBounds,
  )
  return {
    deltaX: snapped.x - virtual.x,
    deltaY: snapped.y - virtual.y,
    snapLines,
  }
}

export function applyGroupScaleSnapping(
  postScaleBounds: BoundingBox,
  groupCenter: Point,
  originalWidth: number,
  originalHeight: number,
  canvasWidth: number,
  canvasHeight: number,
  currentSnapLines: SnapLine[] = [],
  canvasScale: number = 1,
): { scaleFactor: number; snapLines: SnapLine[] } {
  const virtual: Transform = {
    x: groupCenter.x - canvasWidth / 2,
    y: groupCenter.y - canvasHeight / 2,
    width: postScaleBounds.width,
    height: postScaleBounds.height,
    rotation: 0,
    opacity: 1,
  }
  const { transform: snapped, snapLines } = applyScaleSnapping(
    virtual,
    canvasWidth,
    canvasHeight,
    currentSnapLines,
    0,
    canvasScale,
  )

  const widthRatio = originalWidth > 0 ? snapped.width / originalWidth : 1
  const heightRatio = originalHeight > 0 ? snapped.height / originalHeight : 1
  const scaleFactor =
    Math.abs(widthRatio - 1) >= Math.abs(heightRatio - 1) ? widthRatio : heightRatio

  return { scaleFactor, snapLines }
}
