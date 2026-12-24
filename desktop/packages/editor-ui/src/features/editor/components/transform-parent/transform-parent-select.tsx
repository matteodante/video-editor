import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  setTransformParents,
  useItemsStore,
  useKeyframesStore,
} from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { isNullLayer } from '@/shared/timeline/null-layer'
import type { CanvasSettings } from '@/types/transform'
import {
  filterTransformParentCandidates,
  type TransformParentCandidate,
} from './transform-parent-candidates'

const NO_TRANSFORM_PARENT = '__none__'

interface TransformParentSelectProps {
  childItemIds: readonly string[]
  parentItemId: string | undefined | 'mixed'
  candidates: readonly TransformParentCandidate[]
  canvas: CanvasSettings
  disabled?: boolean
  ariaLabel: string
  className?: string
  itemClassName?: string
  testId?: string
}

/** Chooses the clip that the children follow. Shared by the Motion rows and the clip inspector. */
export function TransformParentSelect({
  childItemIds,
  parentItemId,
  candidates,
  canvas,
  disabled,
  ariaLabel,
  className,
  itemClassName,
  testId,
}: TransformParentSelectProps) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  // Each check walks a chain of parents, so a closed menu only lists the current parent.
  const options = useMemo(
    () =>
      open
        ? filterTransformParentCandidates(
            candidates,
            childItemIds,
            useItemsStore.getState().itemById,
            useKeyframesStore.getState().keyframesByItemId,
          )
        : candidates.filter(({ item }) => item.id === parentItemId),
    [candidates, childItemIds, open, parentItemId],
  )

  const handleChange = (value: string) => {
    const playback = usePlaybackStore.getState()
    setTransformParents({
      childItemIds: [...childItemIds],
      parentItemId: value === NO_TRANSFORM_PARENT ? undefined : value,
      frame: playback.previewFrame ?? playback.currentFrame,
      canvas,
    })
  }

  return (
    <Select
      open={open}
      onOpenChange={setOpen}
      disabled={disabled}
      value={parentItemId === 'mixed' ? '' : (parentItemId ?? NO_TRANSFORM_PARENT)}
      onValueChange={handleChange}
    >
      <SelectTrigger aria-label={ariaLabel} className={className} data-testid={testId}>
        <SelectValue placeholder={t('editor.transformHierarchy.mixed')} />
      </SelectTrigger>
      <SelectContent className="max-h-72">
        <SelectItem value={NO_TRANSFORM_PARENT} className={itemClassName}>
          {t('editor.transformHierarchy.none')}
        </SelectItem>
        {options.map(({ item, mark }) => (
          <SelectItem key={item.id} value={item.id} className={itemClassName}>
            {mark && <span className="mr-1 text-muted-foreground">{mark}</span>}
            {isNullLayer(item)
              ? t('editor.transformHierarchy.controllerOption', { name: item.label })
              : item.label || item.type}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}
