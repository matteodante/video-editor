import type { CSSProperties } from 'react'
import type { CropEdge } from '../utils/crop-gizmo'
import type { GizmoHandle } from '../types/gizmo'
import { getScaleCursor, HANDLE_SIZE, ROTATION_HANDLE_OFFSET } from '../utils/coordinate-transform'

const SCALE_HANDLES: GizmoHandle[] = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w']
const CORNER_SCALE_HANDLES = new Set<GizmoHandle>(['nw', 'ne', 'se', 'sw'])

interface ScreenBounds {
  left: number
  top: number
  width: number
  height: number
}

interface GizmoHandlesProps {
  bounds: ScreenBounds
  rotation: number
  isInteracting: boolean
  isMask?: boolean
  onTranslateStart: (e: React.MouseEvent) => void
  translateBlocked?: boolean
  translateBlockedLabel?: string
  onScaleStart: (handle: GizmoHandle, e: React.MouseEvent) => void
  onRotateStart: (e: React.MouseEvent) => void
  cropRect?: { left: number; top: number; width: number; height: number }
  onCropStart?: (edge: CropEdge, e: React.MouseEvent) => void
}

export function GizmoHandles({
  bounds,
  rotation,
  isInteracting,
  isMask = false,
  onTranslateStart,
  translateBlocked = false,
  translateBlockedLabel,
  onScaleStart,
  onRotateStart,
  cropRect,
  onCropStart,
}: GizmoHandlesProps) {
  const getHandleStyle = (handle: GizmoHandle): CSSProperties => {
    const half = HANDLE_SIZE / 2
    const { width, height } = bounds

    const positions: Record<string, { left: number; top: number }> = {
      nw: { left: -half, top: -half },
      n: { left: width / 2 - half, top: -half },
      ne: { left: width - half, top: -half },
      e: { left: width - half, top: height / 2 - half },
      se: { left: width - half, top: height - half },
      s: { left: width / 2 - half, top: height - half },
      sw: { left: -half, top: height - half },
      w: { left: -half, top: height / 2 - half },
    }

    return {
      position: 'absolute',
      width: HANDLE_SIZE,
      height: HANDLE_SIZE,
      ...positions[handle],
      cursor: getScaleCursor(handle, rotation),
    }
  }

  const borderColor = isMask
    ? isInteracting
      ? '#0891b2'
      : '#06b6d4'
    : isInteracting
      ? 'color-mix(in srgb, var(--primary) 75%, black)'
      : 'var(--primary)'

  return (
    <>
      {/* Selection border */}
      <div
        className="absolute cursor-move"
        style={{
          inset: -2,
          border: `2px dashed ${borderColor}`,
          boxSizing: 'border-box',
          zIndex: 101,
        }}
        role="button"
        aria-label={
          translateBlocked
            ? (translateBlockedLabel ?? 'Position is controlled by a property link')
            : 'Move selected element'
        }
        aria-disabled={translateBlocked || undefined}
        tabIndex={0}
        data-gizmo="border"
        data-translate-blocked={translateBlocked || undefined}
        onMouseDown={onTranslateStart}
        onDoubleClick={(e) => e.stopPropagation()}
      />

      {/* Scale handles */}
      {SCALE_HANDLES.filter((handle) => !cropRect || CORNER_SCALE_HANDLES.has(handle)).map(
        (handle) => {
          const handleLabels: Record<GizmoHandle, string> = {
            nw: 'Resize from top-left corner',
            n: 'Resize from top edge',
            ne: 'Resize from top-right corner',
            e: 'Resize from right edge',
            se: 'Resize from bottom-right corner',
            s: 'Resize from bottom edge',
            sw: 'Resize from bottom-left corner',
            w: 'Resize from left edge',
            rotate: 'Rotate element',
          }
          return (
            <div
              key={handle}
              className="bg-white border border-primary shadow-sm"
              style={{ ...getHandleStyle(handle), zIndex: 102 }}
              role="button"
              aria-label={handleLabels[handle]}
              tabIndex={0}
              data-gizmo={`scale-${handle}`}
              onMouseDown={(e) => onScaleStart(handle, e)}
            />
          )
        },
      )}

      {cropRect && onCropStart && (
        <>
          <div
            className="pointer-events-none absolute border border-primary/80"
            style={{
              left: cropRect.left,
              top: cropRect.top,
              width: cropRect.width,
              height: cropRect.height,
              boxSizing: 'border-box',
              zIndex: 102,
            }}
            data-gizmo="crop-outline"
          />
          {(['left', 'right', 'top', 'bottom'] as const).map((edge) => {
            const horizontal = edge === 'top' || edge === 'bottom'
            const width = horizontal ? 24 : 6
            const height = horizontal ? 6 : 24
            const left = horizontal
              ? cropRect.left + cropRect.width / 2 - width / 2
              : edge === 'left'
                ? cropRect.left - width / 2
                : cropRect.left + cropRect.width - width / 2
            const top = horizontal
              ? edge === 'top'
                ? cropRect.top - height / 2
                : cropRect.top + cropRect.height - height / 2
              : cropRect.top + cropRect.height / 2 - height / 2
            return (
              <div
                key={edge}
                className="absolute border border-white bg-primary shadow-sm"
                style={{
                  left,
                  top,
                  width,
                  height,
                  cursor: getScaleCursor(
                    edge === 'left' ? 'w' : edge === 'right' ? 'e' : edge === 'top' ? 'n' : 's',
                    rotation,
                  ),
                  zIndex: 103,
                }}
                role="button"
                aria-label={`Crop ${edge} edge`}
                tabIndex={0}
                data-gizmo={`crop-${edge}`}
                onMouseDown={(e) => onCropStart(edge, e)}
              />
            )
          })}
        </>
      )}

      {/* Rotation handle */}
      <div
        className="absolute bg-white border border-primary shadow-sm rounded-full cursor-crosshair"
        style={{
          width: 10,
          height: 10,
          left: '50%',
          top: -ROTATION_HANDLE_OFFSET,
          marginLeft: -5,
          zIndex: 102,
        }}
        role="button"
        aria-label="Rotate selected element"
        tabIndex={0}
        data-gizmo="rotate"
        onMouseDown={onRotateStart}
      />

      {/* Rotation guide line */}
      <div
        className="absolute border-l border-dashed border-primary shadow-sm pointer-events-none"
        style={{
          left: '50%',
          top: -ROTATION_HANDLE_OFFSET + 10,
          height: ROTATION_HANDLE_OFFSET - 10,
        }}
      />
    </>
  )
}
