import { useCallback, useMemo, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { useShallow } from 'zustand/react/shallow'
import { usePlaybackStore } from '@/shared/state/playback'
import { cn } from '@/shared/ui/cn'
import type { AnimatableProperty } from '@/types/keyframe'
import { useItemsStore } from '../stores/items-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useTransitionsStore } from '../stores/transitions-store'
import { getTypedValueBlock } from '../stores/actions/typed-value-actions'

function useTypedValueBlock(
  itemIds: readonly string[],
  properties: readonly AnimatableProperty[],
): 'outside' | 'transition' | null {
  const items = useItemsStore(useShallow((s) => itemIds.map((id) => s.itemById[id])))
  const lanes = useKeyframesStore(useShallow((s) => itemIds.map((id) => s.keyframesByItemId[id])))
  // Read by the rule itself: a transition added over the playhead has to be seen here too.
  useTransitionsStore((s) => s.transitions)
  return usePlaybackStore(
    useCallback(
      ({ currentFrame }) => {
        for (const [index, item] of items.entries()) {
          if (!item || !lanes[index]) continue
          for (const property of properties) {
            const block = getTypedValueBlock(item, lanes[index], property, currentFrame)
            if (block) return block
          }
        }
        return null
      },
      [items, lanes, properties],
    ),
  )
}

/**
 * The controls of an animated value. They work only where a change is seen: with the playhead off
 * the clip they are disabled, and say where to put it.
 */
export function KeyedField({
  itemIds,
  property,
  className = 'flex w-full items-center gap-1',
  children,
}: {
  itemIds: readonly string[]
  property: AnimatableProperty | readonly AnimatableProperty[] | null | undefined
  className?: string
  children: ReactNode
}) {
  const { t } = useTranslation()
  const listed = [property ?? []].flat().join(' ')
  const properties = useMemo(
    () => listed.split(' ').filter(Boolean) as AnimatableProperty[],
    [listed],
  )
  const block = useTypedValueBlock(itemIds, properties)
  return (
    <div
      className="w-full min-w-0"
      data-keyed-block={block ?? undefined}
      data-tooltip={
        block === 'outside'
          ? t('timeline.keyedField.outside')
          : block === 'transition'
            ? t('timeline.keyframeEditor.keyframesBlockedTransition')
            : undefined
      }
    >
      <fieldset
        disabled={block !== null}
        inert={block !== null ? true : undefined}
        className={cn('min-w-0', className, block && 'opacity-50')}
      >
        {children}
      </fieldset>
    </div>
  )
}
