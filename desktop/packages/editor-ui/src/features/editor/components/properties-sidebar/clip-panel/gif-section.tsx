import { useCallback, useMemo, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { Image, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import type { TimelineItem, ImageItem } from '@/types/timeline'
import {
  captureSnapshot,
  rateStretchItemWithoutHistory,
  useItemsStore,
  useTimelineCommandStore,
} from '@/features/editor/deps/timeline-store'
import { PropertySection, PropertyRow, NumberInput } from '../components'
import { getMixedValue } from '../utils'

const MIN_SPEED = 0.1
const MAX_SPEED = 10.0

interface GifSectionProps {
  items: TimelineItem[]
}

function isAnimatedImageItem(item: TimelineItem): item is ImageItem {
  if (item.type !== 'image') return false
  const label = item.label?.toLowerCase() ?? ''
  return label.endsWith('.gif') || label.endsWith('.webp')
}

export function GifSection({ items }: GifSectionProps) {
  const { t } = useTranslation()
  const gifItems = useMemo(() => items.filter(isAnimatedImageItem), [items])

  const itemIds = useMemo(() => gifItems.map((item) => item.id), [gifItems])
  const speedDragSnapshotRef = useRef<ReturnType<typeof captureSnapshot> | null>(null)

  const speed = getMixedValue(gifItems, (item) => item.speed, 1)

  const applySpeedChangeWithoutHistory = useCallback(
    (newSpeed: number) => {
      const roundedSpeed = Math.round(newSpeed * 100) / 100
      const clampedSpeed = Math.max(MIN_SPEED, Math.min(MAX_SPEED, roundedSpeed))

      const currentItems = useItemsStore.getState().items
      currentItems
        .filter(
          (item: TimelineItem): item is ImageItem =>
            isAnimatedImageItem(item) && itemIds.includes(item.id),
        )
        .forEach((item: ImageItem) => {
          rateStretchItemWithoutHistory(item.id, item.from, item.durationInFrames, clampedSpeed)
        })

      return clampedSpeed
    },
    [itemIds],
  )

  const commitSpeedChange = useCallback(
    (newSpeed: number) => {
      const beforeSnapshot = speedDragSnapshotRef.current ?? captureSnapshot()
      const clampedSpeed = applySpeedChangeWithoutHistory(newSpeed)
      useTimelineCommandStore.getState().addUndoEntry(
        {
          type: 'RATE_STRETCH_ITEM',
          payload: { ids: itemIds, newSpeed: clampedSpeed },
        },
        beforeSnapshot,
      )
      speedDragSnapshotRef.current = null
    },
    [applySpeedChangeWithoutHistory, itemIds],
  )

  const handleSpeedLiveChange = useCallback(
    (newSpeed: number) => {
      if (!speedDragSnapshotRef.current) {
        speedDragSnapshotRef.current = captureSnapshot()
      }
      applySpeedChangeWithoutHistory(newSpeed)
    },
    [applySpeedChangeWithoutHistory],
  )

  const handleResetSpeed = useCallback(() => {
    const tolerance = 0.01
    const needsReset = useItemsStore
      .getState()
      .items.some(
        (item: TimelineItem) =>
          isAnimatedImageItem(item) &&
          itemIds.includes(item.id) &&
          Math.abs((item.speed || 1) - 1) > tolerance,
      )
    if (!needsReset) return

    commitSpeedChange(1)
  }, [commitSpeedChange, itemIds])

  if (gifItems.length === 0) return null

  return (
    <PropertySection title={t('editor.gifSection.animation')} icon={Image} defaultOpen={true}>
      {/* Playback Speed - affects animation rate (not duration) */}
      <PropertyRow label={t('editor.gifSection.speed')}>
        <div className="flex items-center gap-1 w-full">
          <NumberInput
            value={speed}
            onChange={commitSpeedChange}
            onLiveChange={handleSpeedLiveChange}
            min={MIN_SPEED}
            max={MAX_SPEED}
            step={0.1}
            unit="x"
            className="flex-1 min-w-0"
          />
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7 flex-shrink-0"
            onClick={handleResetSpeed}
            title={t('editor.gifSection.resetSpeed')}
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </Button>
        </div>
      </PropertyRow>
    </PropertySection>
  )
}
