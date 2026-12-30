import { useCallback, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Image, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import type { TimelineItem, ImageItem } from '@/types/timeline'
import {
  rateStretchItems,
  useItemsStore,
} from '@/features/editor/deps/timeline-store'
import { PropertySection, PropertyRow, NumberInput } from '../components'
import { getMixedValue } from '../utils'

const MIN_SPEED = 0.1
const MAX_SPEED = 10.0

interface GifSectionProps {
  items: TimelineItem[]
}

export function isAnimatedImageItem(item: TimelineItem): item is ImageItem {
  if (item.type !== 'image') return false
  const label = item.label?.toLowerCase() ?? ''
  return label.endsWith('.gif') || label.endsWith('.webp')
}

export function GifSection({ items }: GifSectionProps) {
  const { t } = useTranslation()
  const gifItems = useMemo(() => items.filter(isAnimatedImageItem), [items])

  const itemIds = useMemo(() => gifItems.map((item) => item.id), [gifItems])
  const [draftSpeed, setDraftSpeed] = useState<number | null>(null)

  const speed = getMixedValue(gifItems, (item) => item.speed, 1)

  const commitSpeedChange = useCallback(
    (newSpeed: number) => {
      setDraftSpeed(null)
      const roundedSpeed = Math.round(newSpeed * 100) / 100
      const clampedSpeed = Math.max(MIN_SPEED, Math.min(MAX_SPEED, roundedSpeed))

      const currentItems = useItemsStore.getState().items
      const targets = currentItems
        .filter(
          (item: TimelineItem): item is ImageItem =>
            isAnimatedImageItem(item) && itemIds.includes(item.id),
        )
        .map((item: ImageItem) => ({
          item_id: item.id,
          new_from: Math.max(0, Math.round(item.from)),
          new_duration: Math.max(1, Math.round(item.durationInFrames)),
          new_speed: clampedSpeed,
          linked_item_ids: [] as string[],
          keep_speed_curve: false,
        }))

      void rateStretchItems(targets, 'none', {
        type: 'RATE_STRETCH_ITEM',
        payload: { ids: itemIds, newSpeed: clampedSpeed },
      })
    },
    [itemIds],
  )

  const handleSpeedLiveChange = useCallback((newSpeed: number) => {
    const roundedSpeed = Math.round(newSpeed * 100) / 100
    setDraftSpeed(Math.max(MIN_SPEED, Math.min(MAX_SPEED, roundedSpeed)))
  }, [])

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
            value={draftSpeed ?? speed}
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
