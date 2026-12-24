import { useTranslation } from 'react-i18next'
import { moveItemStart, trimItemEnd } from '@/features/editor/deps/timeline-store'
import { evaluateMathExpression } from '@/shared/ui/property-controls/slider-input'
import { formatTimecodeDotFrames, parseTimecode } from '@/shared/utils/time-utils'
import type { TimelineItem } from '@/types/timeline'
import { NumberInput, PropertyRow } from '../components'
import { getMixedValue } from '../utils'

interface ClipTimingSectionProps {
  items: TimelineItem[]
  fps: number
  disabled: boolean
}

/** Start and length of the selected clip, as a time or a frame number. */
export function ClipTimingSection({ items, fps, disabled }: ClipTimingSectionProps) {
  const { t } = useTranslation()
  const anchor = items[0]
  if (!anchor) return null

  // A picture and its sound are one clip on two tracks; other clips have no start in common.
  const isOneClip =
    items.length === 1 ||
    (anchor.linkedGroupId !== undefined &&
      items.every((item) => item.linkedGroupId === anchor.linkedGroupId))
  const linked = { forceLinked: items.length > 1 }
  const field = {
    formatInputValue: (frame: number) => formatTimecodeDotFrames(Math.round(frame), fps),
    parseInputValue: (text: string) =>
      parseTimecode(text, fps) ?? Math.round(evaluateMathExpression(text) ?? Number.NaN),
    disabled: disabled || !isOneClip,
    className: 'flex-1 min-w-0',
  }

  return (
    <div>
      <PropertyRow label={t('editor.clipTiming.start')} tooltip={t('editor.clipTiming.hint')}>
        <NumberInput
          {...field}
          value={getMixedValue(items, (item) => item.from, 0)}
          onChange={(frame) => moveItemStart(anchor.id, frame, linked)}
          min={0}
          aria-label={t('editor.clipTiming.start')}
          data-testid="clip-start"
        />
      </PropertyRow>
      <PropertyRow label={t('editor.clipTiming.duration')} tooltip={t('editor.clipTiming.hint')}>
        <NumberInput
          {...field}
          value={getMixedValue(items, (item) => item.durationInFrames, 1)}
          onChange={(frames) =>
            void trimItemEnd(anchor.id, Math.round(frames) - anchor.durationInFrames, linked)
          }
          min={1}
          aria-label={t('editor.clipTiming.duration')}
          data-testid="clip-duration"
        />
      </PropertyRow>
    </div>
  )
}
