import { useMemo } from 'react'
import type { SnapLine } from '../utils/canvas-snap-utils'
import type { CoordinateParams } from '../types/gizmo'
import { getEffectiveScale } from '../utils/coordinate-transform'

interface SnapGuidesProps {
  snapLines: SnapLine[]
  coordParams: CoordinateParams
}

export function SnapGuides({ snapLines, coordParams }: SnapGuidesProps) {
  const scale = useMemo(() => getEffectiveScale(coordParams), [coordParams])

  return (
    <div
      className="absolute inset-0 pointer-events-none"
      style={{
        contain: 'strict',
        transform: 'translateZ(0)',
        visibility: snapLines.length === 0 ? 'hidden' : 'visible',
      }}
    >
      {snapLines.map((line, index) => {
        const screenPos = line.position * scale

        if (line.type === 'vertical') {
          return (
            <div
              key={`v-${index}-${line.position}`}
              className="absolute pointer-events-none"
              style={{
                left: screenPos,
                top: 0,
                width: 1,
                height: '100%',
                backgroundColor: '#f472b6',
                boxShadow: '0 0 4px #f472b6',
              }}
            >
              {/* Label */}
              {line.label && (
                <span
                  className="absolute text-xs font-medium px-1 rounded"
                  style={{
                    top: 4,
                    left: 4,
                    backgroundColor: '#f472b6',
                    color: 'white',
                    fontSize: 10,
                    whiteSpace: 'nowrap',
                  }}
                >
                  {line.label}
                </span>
              )}
            </div>
          )
        }

        return (
          <div
            key={`h-${index}-${line.position}`}
            className="absolute pointer-events-none"
            style={{
              left: 0,
              top: screenPos,
              width: '100%',
              height: 1,
              backgroundColor: '#f472b6',
              boxShadow: '0 0 4px #f472b6',
            }}
          >
            {/* Label */}
            {line.label && (
              <span
                className="absolute text-xs font-medium px-1 rounded"
                style={{
                  left: 4,
                  top: 4,
                  backgroundColor: '#f472b6',
                  color: 'white',
                  fontSize: 10,
                  whiteSpace: 'nowrap',
                }}
              >
                {line.label}
              </span>
            )}
          </div>
        )
      })}
    </div>
  )
}
