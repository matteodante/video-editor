import { useMemo, useState, useCallback } from 'react'
import type { TimelineItem } from '@/types/timeline'
import type { CoordinateParams, Transform } from '../types/gizmo'
import { getScreenTransformOrigin, transformToScreenBounds } from '../utils/coordinate-transform'
import { notifyOnBlockedMouseDragIntent } from '../utils/mouse-drag-intent'

interface SelectableItemProps {
  item: TimelineItem
  transform: Transform
  coordParams: CoordinateParams
  isSelected?: boolean
  onSelect: (e: React.MouseEvent) => void
  onDragStart?: (e: React.MouseEvent, transform: Transform) => void
  translateBlocked?: boolean
  translateBlockedLabel?: string
  onTranslateBlocked?: () => void
}

export function SelectableItem({
  item,
  transform,
  coordParams,
  isSelected = false,
  onSelect,
  onDragStart,
  translateBlocked = false,
  translateBlockedLabel,
  onTranslateBlocked,
}: SelectableItemProps) {
  const [isHovered, setIsHovered] = useState(false)
  const transformOrigin = useMemo(() => {
    return getScreenTransformOrigin(transform, coordParams)
  }, [coordParams, transform])

  const screenBounds = useMemo(() => {
    const bounds = transformToScreenBounds(transform, coordParams)

    if (item.type === 'shape') {
      const strokeWidth = item.strokeWidth ?? 0

      if (strokeWidth > 0) {
        const scale = coordParams.playerSize.width / coordParams.projectSize.width
        const screenStroke = strokeWidth * scale

        bounds.left -= screenStroke / 2
        bounds.top -= screenStroke / 2
        bounds.width += screenStroke
        bounds.height += screenStroke
      }
    }

    return bounds
  }, [transform, coordParams, item])

  const handleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation()
      e.preventDefault()

      onSelect(e)

      if (translateBlocked) {
        if (onTranslateBlocked) {
          notifyOnBlockedMouseDragIntent(e, onTranslateBlocked)
        }
        return
      }

      onDragStart?.(e, transform)
    },
    [onSelect, onDragStart, onTranslateBlocked, transform, translateBlocked],
  )

  const showHover = isHovered && !isSelected

  return (
    <div
      className="absolute cursor-move"
      style={{
        left: screenBounds.left,
        top: screenBounds.top,
        width: screenBounds.width,
        height: screenBounds.height,
        transform: `rotate(${transform.rotation}deg)`,
        transformOrigin,
        zIndex: 5,
        border: showHover ? '3px solid rgba(249, 115, 22, 0.4)' : '2px solid transparent',
      }}
      data-gizmo="selectable-item"
      data-translate-blocked={translateBlocked || undefined}
      aria-label={translateBlocked ? translateBlockedLabel : undefined}
      title={translateBlocked ? translateBlockedLabel : undefined}
      onMouseDown={handleMouseDown}
      onDoubleClick={(e) => e.stopPropagation()}
      onMouseEnter={() => setIsHovered(true)}
      onMouseLeave={() => setIsHovered(false)}
    />
  )
}
