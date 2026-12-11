import { useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Timer } from 'lucide-react'
import { Switch } from '@/components/ui/switch'
import type { CompositionItem, TimelineItem } from '@/types/timeline'
import {
  setTimeRemap,
  useCompositionsStore,
  useKeyframesStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { useThrottledFrame } from '@/features/editor/deps/preview'
import {
  KeyframeToggle,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
  useSessionEvaluatedItem,
} from '@/features/editor/deps/keyframes'
import { PropertyRow, PropertySection, SliderInput } from '../components'
import {
  commitTimeRemapSeconds,
  getNestedDurationSeconds,
  getNestedTimeAtFrame,
} from './time-remap-utils'

/**
 * The slider commits on release only: the engine draws the remapped frame, and it sees
 * committed edits alone, so intermediate drag values would only add undo steps.
 */
function ignoreLiveChange(): void {}

/** Time Remap for a single selected composition clip: a switch and the nested time, in seconds. */
export function TimeRemapSection({ items }: { items: TimelineItem[] }) {
  const { t } = useTranslation()
  const item =
    items.length === 1 && items[0]?.type === 'composition' ? (items[0] as CompositionItem) : null
  const itemId = item?.id ?? null
  const composition = useCompositionsStore((state) =>
    item ? state.compositionById[item.compositionId] : undefined,
  )
  const timelineFps = useTimelineSettingsStore((state) => state.fps)
  const currentFrame = useThrottledFrame()
  const itemKeyframes = useKeyframesStore(
    useCallback((state) => (itemId ? state.keyframesByItemId[itemId] : undefined), [itemId]),
  )
  const itemIds = useMemo(() => (itemId ? [itemId] : []), [itemId])
  const sessionEvaluated = useSessionEvaluatedItem(itemId, currentFrame, ['timeRemap'])

  if (!item || !composition) return null

  const remap = item.timeRemap
  const label = t('timeRemap.title')
  const evaluatedRemap = sessionEvaluated?.properties.timeRemap
  const displayed =
    remap === undefined
      ? 0
      : typeof evaluatedRemap === 'number' && Number.isFinite(evaluatedRemap)
        ? evaluatedRemap
        : resolveKeyframedScalarValue(
            getPropertyKeyframes(itemKeyframes, 'timeRemap'),
            currentFrame - item.from,
            remap,
            { itemId: item.id, property: 'timeRemap', globalFrame: currentFrame },
          )

  const handleToggle = (enabled: boolean) => {
    setTimeRemap(
      item.id,
      enabled ? getNestedTimeAtFrame(item, composition, timelineFps, currentFrame) : null,
    )
  }

  const handleTimeChange = (seconds: number) =>
    commitTimeRemapSeconds(item, composition, seconds, itemKeyframes, currentFrame)

  return (
    <PropertySection title={label} icon={Timer} defaultOpen={true}>
      <PropertyRow label={t('timeRemap.remap')}>
        <Switch
          checked={remap !== undefined}
          onCheckedChange={handleToggle}
          aria-label={t('timeRemap.remap')}
          data-testid="time-remap-switch"
        />
      </PropertyRow>
      {remap === undefined ? null : (
        <PropertyRow label={t('timeRemap.time')}>
          <SliderInput
            value={displayed}
            onChange={handleTimeChange}
            onLiveChange={ignoreLiveChange}
            min={0}
            max={getNestedDurationSeconds(composition)}
            step={0.01}
            unit="s"
            className="flex-1 min-w-0"
          />
          <KeyframeToggle itemIds={itemIds} property="timeRemap" currentValue={displayed} />
        </PropertyRow>
      )}
    </PropertySection>
  )
}
