import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { useItemsStore } from '@/features/editor/deps/timeline-store'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import {
  getClipParentCandidates,
  getSharedTransformParentId,
} from '../../transform-parent/transform-parent-candidates'
import { TransformParentSelect } from '../../transform-parent/transform-parent-select'
import { PropertyRow } from '../components'

/** The clip that the selected clips follow: they move, turn and scale with it. */
export function FollowSection({
  items,
  canvas,
}: {
  items: readonly TimelineItem[]
  canvas: CanvasSettings
}) {
  const { t } = useTranslation()
  const timelineItems = useItemsStore((s) => s.items)
  const tracks = useItemsStore((s) => s.tracks)
  const candidates = useMemo(
    () => getClipParentCandidates(timelineItems, tracks),
    [timelineItems, tracks],
  )
  const itemIds = useMemo(() => items.map((item) => item.id), [items])

  return (
    <PropertyRow
      label={t('editor.transformHierarchy.follows')}
      tooltip={t('editor.transformHierarchy.followsHint')}
    >
      <TransformParentSelect
        childItemIds={itemIds}
        parentItemId={getSharedTransformParentId(items)}
        candidates={candidates}
        canvas={canvas}
        ariaLabel={t('editor.transformHierarchy.follows')}
        className="h-7 min-w-0 text-xs"
        itemClassName="text-xs"
        testId="clip-parent-select"
      />
    </PropertyRow>
  )
}
