import type { MouseEvent } from 'react'
import type { LayerLayout3d } from '@editor/host-bridge'

interface Layer3dPickAreaProps {
  layout: LayerLayout3d
  /** Player pixels for one canvas pixel. */
  scale: number
  selected: boolean
  onSelect: (event: MouseEvent) => void
}

/** The outline of a 3D layer as the camera sees it, level with the boxes of the flat layers: click it to select. */
export function Layer3dPickArea({ layout, scale, selected, onSelect }: Layer3dPickAreaProps) {
  if (layout.outline.length < 3) return null
  return (
    <svg className="pointer-events-none absolute inset-0 z-[5] h-full w-full overflow-visible">
      <polygon
        data-testid="layer3d-outline"
        data-item-id={layout.id}
        data-selected={selected}
        points={layout.outline.map(([x, y]) => `${x * scale},${y * scale}`).join(' ')}
        className={
          selected
            ? 'pointer-events-auto fill-transparent stroke-primary'
            : 'pointer-events-auto cursor-pointer fill-transparent stroke-transparent hover:stroke-primary/70'
        }
        strokeWidth={selected ? 2 : 1.5}
        onMouseDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          event.stopPropagation()
          onSelect(event)
        }}
      />
    </svg>
  )
}
