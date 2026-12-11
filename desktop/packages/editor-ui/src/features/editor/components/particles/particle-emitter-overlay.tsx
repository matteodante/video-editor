import { useCallback, useRef, type PointerEvent as ReactPointerEvent } from 'react'
import { useTranslation } from 'react-i18next'
import {
  normalizeParticleConfig,
  projectEmitterPoint,
  type OverlayCameraProjection,
  type ParticleSystemConfig,
  type Vec3,
} from './types'

export interface ParticleEmitterOverlayProps {
  readonly viewportSize: readonly [number, number]
  readonly canvasSize: readonly [number, number]
  readonly config: ParticleSystemConfig
  readonly camera?: OverlayCameraProjection
  readonly onChange: (next: ParticleSystemConfig) => void
  readonly disabled?: boolean
}

type DragMode = 'origin' | 'direction' | 'bounds'

interface DragState {
  readonly mode: DragMode
  readonly startX: number
  readonly startY: number
  readonly initial: ParticleSystemConfig
}

function normalizeDir(v: Vec3): Vec3 {
  const len = Math.hypot(v[0], v[1], v[2])
  return len > 1e-6 ? [v[0] / len, v[1] / len, v[2] / len] : [0, -1, 0]
}

function addVec3(a: Vec3, b: Vec3): Vec3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

function buildSphereRingPoints(
  origin: Vec3,
  radius: number,
  plane: 'xy' | 'xz' | 'yz',
  viewportSize: readonly [number, number],
  canvasSize: readonly [number, number],
  camera?: OverlayCameraProjection,
): string {
  const segments = 24
  const pts: string[] = []
  for (let i = 0; i <= segments; i++) {
    const ang = (i / segments) * Math.PI * 2
    const c = Math.cos(ang) * radius
    const s = Math.sin(ang) * radius
    const offset: Vec3 =
      plane === 'xy' ? [c, s, 0] : plane === 'xz' ? [c, 0, s] : [0, c, s]
    const projected = projectEmitterPoint(addVec3(origin, offset), viewportSize, canvasSize, camera)
    if (projected) {
      pts.push(`${projected[0].toFixed(1)},${projected[1].toFixed(1)}`)
    }
  }
  return pts.join(' ')
}

export function ParticleEmitterOverlay({
  viewportSize,
  canvasSize,
  config,
  camera,
  onChange,
  disabled = false,
}: ParticleEmitterOverlayProps) {
  const { t } = useTranslation()
  const dragRef = useRef<DragState | null>(null)
  const [vw, vh] = viewportSize

  const origin2d = projectEmitterPoint(config.emitterOrigin, viewportSize, canvasSize, camera)
  const dir = normalizeDir(config.emitterDirection)
  const arrowLen = Math.max(80, Math.min(260, config.initialSpeed * 0.45))
  const tipWorld: Vec3 = [
    config.emitterOrigin[0] + dir[0] * arrowLen,
    config.emitterOrigin[1] + dir[1] * arrowLen,
    config.emitterOrigin[2] + dir[2] * arrowLen,
  ]
  const tip2d = projectEmitterPoint(tipWorld, viewportSize, canvasSize, camera)

  // Bounds handle world point for box/sphere/layer resize dragging.
  const boundsHandleWorld: Vec3 | null =
    config.emitterShape.kind === 'box'
      ? [
          config.emitterOrigin[0] + config.emitterShape.size[0] * 0.5,
          config.emitterOrigin[1] - config.emitterShape.size[1] * 0.5,
          config.emitterOrigin[2],
        ]
      : config.emitterShape.kind === 'sphere'
        ? [config.emitterOrigin[0] + config.emitterShape.radius, config.emitterOrigin[1], config.emitterOrigin[2]]
        : config.emitterShape.kind === 'layer'
          ? [
              config.emitterOrigin[0] + config.emitterShape.width * 0.5,
              config.emitterOrigin[1] - config.emitterShape.height * 0.5,
              config.emitterOrigin[2],
            ]
          : null

  const boundsHandle2d = boundsHandleWorld
    ? projectEmitterPoint(boundsHandleWorld, viewportSize, canvasSize, camera)
    : null

  const startDrag = useCallback(
    (mode: DragMode, e: ReactPointerEvent<SVGElement>) => {
      if (disabled) return
      e.stopPropagation()
      e.currentTarget.setPointerCapture?.(e.pointerId)
      dragRef.current = {
        mode,
        startX: e.clientX,
        startY: e.clientY,
        initial: config,
      }
    },
    [config, disabled],
  )

  const handlePointerMove = useCallback(
    (e: ReactPointerEvent<SVGSVGElement>) => {
      const drag = dragRef.current
      if (!drag) return
      const dx = e.clientX - drag.startX
      const dy = e.clientY - drag.startY
      const scaleX = canvasSize[0] / Math.max(vw, 1)
      const scaleY = canvasSize[1] / Math.max(vh, 1)

      if (drag.mode === 'origin') {
        const nextOrigin: Vec3 = [
          drag.initial.emitterOrigin[0] + dx * scaleX,
          drag.initial.emitterOrigin[1] + dy * scaleY,
          drag.initial.emitterOrigin[2],
        ]
        onChange(normalizeParticleConfig({ ...drag.initial, emitterOrigin: nextOrigin }))
        return
      }

      if (drag.mode === 'direction') {
        const initDir = normalizeDir(drag.initial.emitterDirection)
        const nextDir = normalizeDir([
          initDir[0] + (dx * scaleX) / 140,
          initDir[1] + (dy * scaleY) / 140,
          initDir[2],
        ])
        onChange(normalizeParticleConfig({ ...drag.initial, emitterDirection: nextDir }))
        return
      }

      if (drag.mode === 'bounds') {
        const shape = drag.initial.emitterShape
        if (shape.kind === 'box') {
          onChange(
            normalizeParticleConfig({
              ...drag.initial,
              emitterShape: {
                kind: 'box',
                size: [
                  Math.max(10, shape.size[0] + dx * scaleX * 2),
                  Math.max(10, shape.size[1] - dy * scaleY * 2),
                  shape.size[2],
                ],
              },
            }),
          )
        } else if (shape.kind === 'sphere') {
          onChange(
            normalizeParticleConfig({
              ...drag.initial,
              emitterShape: {
                kind: 'sphere',
                radius: Math.max(5, shape.radius + dx * scaleX),
              },
            }),
          )
        } else if (shape.kind === 'layer') {
          onChange(
            normalizeParticleConfig({
              ...drag.initial,
              emitterShape: {
                kind: 'layer',
                width: Math.max(10, shape.width + dx * scaleX * 2),
                height: Math.max(10, shape.height - dy * scaleY * 2),
              },
            }),
          )
        }
      }
    },
    [canvasSize, onChange, vh, vw],
  )

  const handlePointerUp = useCallback(() => {
    dragRef.current = null
  }, [])

  // Precompute 3D wireframe box edges if emitter is a Box.
  const boxEdges: Array<readonly [readonly [number, number], readonly [number, number]]> = []
  if (config.emitterShape.kind === 'box') {
    const [sx, sy, sz] = config.emitterShape.size
    const hx = sx * 0.5
    const hy = sy * 0.5
    const hz = sz * 0.5
    const corners: Vec3[] = [
      [-hx, -hy, -hz],
      [hx, -hy, -hz],
      [hx, hy, -hz],
      [-hx, hy, -hz],
      [-hx, -hy, hz],
      [hx, -hy, hz],
      [hx, hy, hz],
      [-hx, hy, hz],
    ]
    const projected = corners.map((c) =>
      projectEmitterPoint(addVec3(config.emitterOrigin, c), viewportSize, canvasSize, camera),
    )
    const pairs: ReadonlyArray<readonly [number, number]> = [
      [0, 1],
      [1, 2],
      [2, 3],
      [3, 0],
      [4, 5],
      [5, 6],
      [6, 7],
      [7, 4],
      [0, 4],
      [1, 5],
      [2, 6],
      [3, 7],
    ]
    for (const [a, b] of pairs) {
      const pa = projected[a]
      const pb = projected[b]
      if (pa && pb) {
        boxEdges.push([
          [pa[0], pa[1]],
          [pb[0], pb[1]],
        ])
      }
    }
  }

  // Precompute layer quad outline if emitter is a Layer.
  let layerPolygon = ''
  if (config.emitterShape.kind === 'layer') {
    const hw = config.emitterShape.width * 0.5
    const hh = config.emitterShape.height * 0.5
    const corners: Vec3[] = [
      [-hw, -hh, 0],
      [hw, -hh, 0],
      [hw, hh, 0],
      [-hw, hh, 0],
    ]
    const pts = corners
      .map((c) =>
        projectEmitterPoint(addVec3(config.emitterOrigin, c), viewportSize, canvasSize, camera),
      )
      .filter((p): p is readonly [number, number, number] => p !== null)
    if (pts.length === 4) {
      layerPolygon = pts.map((p) => `${p[0].toFixed(1)},${p[1].toFixed(1)}`).join(' ')
    }
  }

  return (
    <svg
      data-testid="particle-emitter-overlay"
      aria-label={t('particles.overlay.label')}
      width={vw}
      height={vh}
      viewBox={`0 0 ${vw} ${vh}`}
      className="pointer-events-none absolute inset-0 select-none overflow-visible"
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
    >
      {/* Box wireframe */}
      {config.emitterShape.kind === 'box' && (
        <g data-testid="particle-overlay-bounds-box" stroke="#38bdf8" strokeWidth={1.25} opacity={0.85}>
          {boxEdges.map(([a, b], i) => (
            <line key={i} x1={a[0]} y1={a[1]} x2={b[0]} y2={b[1]} strokeDasharray="4 3" />
          ))}
        </g>
      )}

      {/* Sphere wireframe rings */}
      {config.emitterShape.kind === 'sphere' && (
        <g
          data-testid="particle-overlay-bounds-sphere"
          fill="none"
          stroke="#38bdf8"
          strokeWidth={1.25}
          opacity={0.85}
        >
          <polyline
            points={buildSphereRingPoints(
              config.emitterOrigin,
              config.emitterShape.radius,
              'xy',
              viewportSize,
              canvasSize,
              camera,
            )}
          />
          <polyline
            strokeDasharray="4 3"
            points={buildSphereRingPoints(
              config.emitterOrigin,
              config.emitterShape.radius,
              'xz',
              viewportSize,
              canvasSize,
              camera,
            )}
          />
        </g>
      )}

      {/* Layer emitter rectangle */}
      {config.emitterShape.kind === 'layer' && layerPolygon !== '' && (
        <polygon
          data-testid="particle-overlay-bounds-layer"
          points={layerPolygon}
          fill="rgba(56, 189, 248, 0.08)"
          stroke="#38bdf8"
          strokeWidth={1.5}
          strokeDasharray="5 3"
        />
      )}

      {/* Point emitter crosshair */}
      {config.emitterShape.kind === 'point' && origin2d && (
        <g data-testid="particle-overlay-bounds-point" stroke="#fbbf24" strokeWidth={1.25}>
          <line x1={origin2d[0] - 12} y1={origin2d[1]} x2={origin2d[0] + 12} y2={origin2d[1]} />
          <line x1={origin2d[0]} y1={origin2d[1] - 12} x2={origin2d[0]} y2={origin2d[1] + 12} />
        </g>
      )}

      {/* Emission direction vector arrow + tip handle */}
      {origin2d && tip2d && (
        <g data-testid="particle-overlay-direction">
          <line
            x1={origin2d[0]}
            y1={origin2d[1]}
            x2={tip2d[0]}
            y2={tip2d[1]}
            stroke="#f59e0b"
            strokeWidth={2}
          />
          <circle
            data-testid="particle-overlay-direction-handle"
            cx={tip2d[0]}
            cy={tip2d[1]}
            r={6}
            fill="#f59e0b"
            stroke="#0f172a"
            strokeWidth={1.5}
            className="pointer-events-auto cursor-grab"
            onPointerDown={(e) => startDrag('direction', e)}
          >
            <title>{t('particles.overlay.directionHandle')}</title>
          </circle>
        </g>
      )}

      {/* Bounds resize handle */}
      {boundsHandle2d && (
        <rect
          data-testid="particle-overlay-bounds-handle"
          x={boundsHandle2d[0] - 5}
          y={boundsHandle2d[1] - 5}
          width={10}
          height={10}
          rx={2}
          fill="#38bdf8"
          stroke="#0f172a"
          strokeWidth={1.5}
          className="pointer-events-auto cursor-nwse-resize"
          onPointerDown={(e) => startDrag('bounds', e)}
        >
          <title>{t('particles.overlay.boundsHandle')}</title>
        </rect>
      )}

      {/* Emitter origin drag handle */}
      {origin2d && (
        <circle
          data-testid="particle-overlay-origin"
          cx={origin2d[0]}
          cy={origin2d[1]}
          r={7}
          fill="#fbbf24"
          stroke="#0f172a"
          strokeWidth={1.75}
          className="pointer-events-auto cursor-move"
          onPointerDown={(e) => startDrag('origin', e)}
        >
          <title>{t('particles.overlay.originHandle')}</title>
        </circle>
      )}
    </svg>
  )
}
