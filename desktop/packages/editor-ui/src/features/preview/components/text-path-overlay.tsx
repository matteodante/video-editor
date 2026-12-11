import { memo, useCallback, useMemo, useRef, type PointerEvent } from 'react'
import { useSelectionStore } from '@/shared/state/selection'
import type { TextItem } from '@/types/timeline'
import type { TextPath, TextPathVertex } from '@/types/text-animator'
import { updateItem, useItemsStore } from '@/features/preview/deps/timeline-store'
import type { CoordinateParams, Transform } from '../types/gizmo'
import {
  getEffectiveScale,
  getTransformAnchor,
  rotatePoint,
  screenToCanvas,
} from '../utils/coordinate-transform'

export interface TextPathOverlayContainerProps {
  containerRect: DOMRect | null
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  zoom: number
}

type DragTarget =
  | { kind: 'vertex'; index: number }
  | { kind: 'inHandle'; index: number }
  | { kind: 'outHandle'; index: number }

function resolveTextBox(item: TextItem, projectSize: { width: number; height: number }): Transform {
  const t = item.transform
  return {
    x: t?.x ?? 0,
    y: t?.y ?? 0,
    width: t?.width ?? projectSize.width * 0.6,
    height: t?.height ?? 200,
    rotation: t?.rotation ?? 0,
    anchorX: t?.anchorX,
    anchorY: t?.anchorY,
    opacity: t?.opacity ?? 1,
    cornerRadius: t?.cornerRadius ?? 0,
  }
}

export function normToPlayerPoint(
  norm: [number, number],
  box: Transform,
  params: CoordinateParams,
): [number, number] {
  const scale = getEffectiveScale(params)
  const left = params.projectSize.width / 2 + box.x - box.width / 2
  const top = params.projectSize.height / 2 + box.y - box.height / 2
  let pt = { x: left + norm[0] * box.width, y: top + norm[1] * box.height }
  if (box.rotation !== 0) {
    const anchor = getTransformAnchor(box, params.projectSize.width, params.projectSize.height)
    pt = rotatePoint(pt, anchor, box.rotation)
  }
  return [pt.x * scale, pt.y * scale]
}

export function screenPointToNorm(
  clientX: number,
  clientY: number,
  box: Transform,
  params: CoordinateParams,
): [number, number] {
  let pt = screenToCanvas(clientX, clientY, params)
  if (box.rotation !== 0) {
    const anchor = getTransformAnchor(box, params.projectSize.width, params.projectSize.height)
    pt = rotatePoint(pt, anchor, -box.rotation)
  }
  const left = params.projectSize.width / 2 + box.x - box.width / 2
  const top = params.projectSize.height / 2 + box.y - box.height / 2
  const w = Math.max(1, box.width)
  const h = Math.max(1, box.height)
  return [(pt.x - left) / w, (pt.y - top) / h]
}

export function buildOverlayBezierPath(
  vertices: readonly TextPathVertex[],
  closed: boolean,
  toScreen: (norm: [number, number]) => [number, number],
): string {
  const first = vertices[0]
  if (!first || vertices.length < 2) return ''
  const [sx, sy] = toScreen(first.position)
  const parts: string[] = [`M ${sx.toFixed(2)} ${sy.toFixed(2)}`]
  const segCount = closed ? vertices.length : vertices.length - 1
  for (let i = 0; i < segCount; i += 1) {
    const a = vertices[i]
    const b = vertices[(i + 1) % vertices.length]
    if (!a || !b) continue
    const c1 = toScreen([a.position[0] + a.outHandle[0], a.position[1] + a.outHandle[1]])
    const c2 = toScreen([b.position[0] + b.inHandle[0], b.position[1] + b.inHandle[1]])
    const end = toScreen(b.position)
    parts.push(
      `C ${c1[0].toFixed(2)} ${c1[1].toFixed(2)}, ${c2[0].toFixed(2)} ${c2[1].toFixed(2)}, ${end[0].toFixed(2)} ${end[1].toFixed(2)}`,
    )
  }
  if (closed) parts.push('Z')
  return parts.join(' ')
}

export const TextPathOverlayContainer = memo(function TextPathOverlayContainer({
  containerRect,
  playerSize,
  projectSize,
  zoom,
}: TextPathOverlayContainerProps) {
  const selectedIds = useSelectionStore((s) => s.selectedItemIds)
  const items = useItemsStore((s) => s.items)

  const activeTextItem = useMemo((): TextItem | null => {
    if (selectedIds.length !== 1) return null
    const id = selectedIds[0]
    const found = items.find((item) => item.id === id)
    if (!found || found.type !== 'text' || !found.textPath || found.textPath.vertices.length < 2) {
      return null
    }
    return found
  }, [items, selectedIds])

  const coordParams = useMemo((): CoordinateParams | null => {
    if (!containerRect) return null
    return { containerRect, playerSize, projectSize, zoom }
  }, [containerRect, playerSize, projectSize, zoom])

  if (!activeTextItem || !activeTextItem.textPath || !coordParams) return null

  return (
    <TextPathOverlay
      item={activeTextItem}
      path={activeTextItem.textPath}
      coordParams={coordParams}
      playerSize={playerSize}
    />
  )
})

interface TextPathOverlayProps {
  item: TextItem
  path: TextPath
  coordParams: CoordinateParams
  playerSize: { width: number; height: number }
}

const TextPathOverlay = memo(function TextPathOverlay({
  item,
  path,
  coordParams,
  playerSize,
}: TextPathOverlayProps) {
  const dragRef = useRef<DragTarget | null>(null)
  const box = useMemo(
    () => resolveTextBox(item, coordParams.projectSize),
    [item, coordParams.projectSize],
  )

  const toScreen = useCallback(
    (norm: [number, number]): [number, number] => normToPlayerPoint(norm, box, coordParams),
    [box, coordParams],
  )

  const updateVertex = useCallback(
    (target: DragTarget, normPt: [number, number]) => {
      const nextVerts = path.vertices.map((v, idx) => {
        if (idx !== target.index) return v
        if (target.kind === 'vertex') {
          return { ...v, position: normPt }
        }
        if (target.kind === 'inHandle') {
          return {
            ...v,
            inHandle: [normPt[0] - v.position[0], normPt[1] - v.position[1]] as [number, number],
          }
        }
        return {
          ...v,
          outHandle: [normPt[0] - v.position[0], normPt[1] - v.position[1]] as [number, number],
        }
      })
      updateItem(item.id, { textPath: { ...path, vertices: nextVerts } })
    },
    [item.id, path],
  )

  const handlePointerDown = useCallback(
    (target: DragTarget) => (event: PointerEvent<SVGCircleElement>) => {
      event.stopPropagation()
      event.preventDefault()
      dragRef.current = target
      const el = event.currentTarget
      el.setPointerCapture(event.pointerId)
    },
    [],
  )

  const handlePointerMove = useCallback(
    (event: PointerEvent<SVGCircleElement>) => {
      const target = dragRef.current
      if (!target) return
      event.stopPropagation()
      const normPt = screenPointToNorm(event.clientX, event.clientY, box, coordParams)
      updateVertex(target, normPt)
    },
    [box, coordParams, updateVertex],
  )

  const handlePointerUp = useCallback((event: PointerEvent<SVGCircleElement>) => {
    if (!dragRef.current) return
    event.stopPropagation()
    dragRef.current = null
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId)
    }
  }, [])

  const handleRemoveVertex = useCallback(
    (index: number) => {
      if (path.vertices.length <= 2) return
      const nextVerts = path.vertices.filter((_, i) => i !== index)
      updateItem(item.id, { textPath: { ...path, vertices: nextVerts } })
    },
    [item.id, path],
  )

  const d = useMemo(
    () => buildOverlayBezierPath(path.vertices, path.closed, toScreen),
    [path.closed, path.vertices, toScreen],
  )

  return (
    <svg
      width={playerSize.width}
      height={playerSize.height}
      className="pointer-events-none absolute inset-0 z-20 overflow-visible"
      data-testid="text-path-overlay"
    >
      <path
        d={d}
        fill="none"
        stroke="#38bdf8"
        strokeWidth={1.75}
        strokeDasharray="5 3"
      />
      {path.vertices.map((vertex, index) => {
        const anchor = toScreen(vertex.position)
        const inPt = toScreen([
          vertex.position[0] + vertex.inHandle[0],
          vertex.position[1] + vertex.inHandle[1],
        ])
        const outPt = toScreen([
          vertex.position[0] + vertex.outHandle[0],
          vertex.position[1] + vertex.outHandle[1],
        ])
        return (
          <g key={index}>
            <line
              x1={anchor[0]}
              y1={anchor[1]}
              x2={inPt[0]}
              y2={inPt[1]}
              stroke="#7dd3fc"
              strokeWidth={1}
            />
            <line
              x1={anchor[0]}
              y1={anchor[1]}
              x2={outPt[0]}
              y2={outPt[1]}
              stroke="#7dd3fc"
              strokeWidth={1}
            />
            <circle
              cx={inPt[0]}
              cy={inPt[1]}
              r={4}
              fill="#0f172a"
              stroke="#38bdf8"
              strokeWidth={1.5}
              className="pointer-events-auto cursor-grab active:cursor-grabbing"
              onPointerDown={handlePointerDown({ kind: 'inHandle', index })}
              onPointerMove={handlePointerMove}
              onPointerUp={handlePointerUp}
            />
            <circle
              cx={outPt[0]}
              cy={outPt[1]}
              r={4}
              fill="#0f172a"
              stroke="#38bdf8"
              strokeWidth={1.5}
              className="pointer-events-auto cursor-grab active:cursor-grabbing"
              onPointerDown={handlePointerDown({ kind: 'outHandle', index })}
              onPointerMove={handlePointerMove}
              onPointerUp={handlePointerUp}
            />
            <circle
              cx={anchor[0]}
              cy={anchor[1]}
              r={5.5}
              fill="#38bdf8"
              stroke="#0f172a"
              strokeWidth={1.5}
              className="pointer-events-auto cursor-move"
              onPointerDown={handlePointerDown({ kind: 'vertex', index })}
              onPointerMove={handlePointerMove}
              onPointerUp={handlePointerUp}
              onDoubleClick={(e) => {
                e.stopPropagation()
                handleRemoveVertex(index)
              }}
            />
          </g>
        )
      })}
    </svg>
  )
})
