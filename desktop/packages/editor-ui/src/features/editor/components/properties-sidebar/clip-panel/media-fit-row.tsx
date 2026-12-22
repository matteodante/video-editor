import { memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import type { EditorCommand } from '@editor/host-bridge'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import type { ImageItem, MediaFit, TimelineItem, VideoItem } from '@/types/timeline'
import {
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { PropertyRow } from '../components'

interface MediaFitRowProps {
  items: TimelineItem[]
}

function isFitItem(item: TimelineItem): item is VideoItem | ImageItem {
  return item.type === 'video' || item.type === 'image'
}

function effectiveFit(item: VideoItem | ImageItem): MediaFit {
  if (item.fit) return item.fit
  return item.transform?.aspectRatioLocked === false ? 'stretch' : 'contain'
}

export function buildSetFitCommand(
  itemIds: readonly string[],
  fit: MediaFit,
  compositionId: string | null,
): EditorCommand | null {
  if (itemIds.length === 0) return null
  const scope = compositionId ? { composition_id: compositionId } : {}
  if (itemIds.length === 1) {
    return { op: 'setFit', ...scope, item_id: itemIds[0]!, fit }
  }
  return {
    op: 'batch',
    ...scope,
    commands: itemIds.map((itemId) => ({
      op: 'setFit' as const,
      ...scope,
      item_id: itemId,
      fit,
    })),
  }
}

export const MediaFitRow = memo(function MediaFitRow({ items }: MediaFitRowProps) {
  const { t } = useTranslation()
  const fitItems = useMemo(() => items.filter(isFitItem), [items])

  const fitValue = useMemo<MediaFit | 'mixed'>(() => {
    if (fitItems.length === 0) return 'contain'
    const first = effectiveFit(fitItems[0]!)
    return fitItems.every((item) => effectiveFit(item) === first) ? first : 'mixed'
  }, [fitItems])

  const handleChange = useCallback(
    (next: string) => {
      if (next !== 'contain' && next !== 'cover' && next !== 'stretch') return
      const compositionId = useCompositionNavigationStore.getState().activeCompositionId
      const itemIds = fitItems.map((item) => item.id)
      const cmd = buildSetFitCommand(itemIds, next, compositionId)
      if (!cmd) return
      void useSessionStore.getState().dispatchCommand(cmd, {
        type: 'SET_MEDIA_FIT',
        payload: { itemIds, fit: next },
      })
    },
    [fitItems],
  )

  if (fitItems.length === 0) return null

  const fitLabel =
    fitValue === 'mixed'
      ? t('editor.layoutSection.fitMixed')
      : fitValue === 'cover'
        ? t('editor.layoutSection.fitCover')
        : fitValue === 'stretch'
          ? t('editor.layoutSection.fitStretch')
          : t('editor.layoutSection.fitContain')

  return (
    <PropertyRow label={t('editor.layoutSection.fit')}>
      <Select value={fitValue === 'mixed' ? '' : fitValue} onValueChange={handleChange}>
        <SelectTrigger
          className="h-7 text-xs"
          data-testid="media-fit-select"
          aria-label={t('editor.layoutSection.fit')}
        >
          <SelectValue placeholder={fitLabel}>{fitLabel}</SelectValue>
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="contain">{t('editor.layoutSection.fitContain')}</SelectItem>
          <SelectItem value="cover">{t('editor.layoutSection.fitCover')}</SelectItem>
          <SelectItem value="stretch">{t('editor.layoutSection.fitStretch')}</SelectItem>
        </SelectContent>
      </Select>
    </PropertyRow>
  )
})
