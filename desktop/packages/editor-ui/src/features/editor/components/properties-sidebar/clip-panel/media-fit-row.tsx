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

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

interface ScopeTimeline {
  readonly tracks?: readonly unknown[]
  readonly items?: readonly unknown[]
  readonly keyframes?: readonly unknown[]
}

const CROP_KEYFRAME_PROPERTIES = new Set([
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
])

function hasActiveCrop(item: ImageItem, scope: ScopeTimeline | null): boolean {
  const c = item.crop
  if (
    c &&
    ((c.left ?? 0) > 0 ||
      (c.right ?? 0) > 0 ||
      (c.top ?? 0) > 0 ||
      (c.bottom ?? 0) > 0 ||
      (c.softness ?? 0) !== 0)
  ) {
    return true
  }
  if (!Array.isArray(scope?.keyframes)) return false
  for (const entry of scope.keyframes) {
    if (!isRecord(entry) || entry.itemId !== item.id || !Array.isArray(entry.lanes)) continue
    for (const lane of entry.lanes) {
      if (
        isRecord(lane) &&
        typeof lane.property === 'string' &&
        CROP_KEYFRAME_PROPERTIES.has(lane.property) &&
        Array.isArray(lane.keyframes) &&
        lane.keyframes.length > 0
      ) {
        return true
      }
    }
  }
  return false
}

function hasMaskOverItem(item: ImageItem, scope: ScopeTimeline | null): boolean {
  if (!Array.isArray(scope?.tracks) || !Array.isArray(scope?.items)) return false
  const trackOrder = new Map<string, { order: number; visible: boolean }>()
  for (const tr of scope.tracks) {
    if (isRecord(tr) && typeof tr.id === 'string' && typeof tr.order === 'number') {
      trackOrder.set(tr.id, { order: tr.order, visible: tr.visible !== false })
    }
  }
  const itemTrack = trackOrder.get(item.trackId)
  if (!itemTrack) return false
  const itemEnd = item.from + item.durationInFrames
  for (const raw of scope.items) {
    if (!isRecord(raw) || raw.type !== 'shape' || raw.isMask !== true) continue
    if (typeof raw.trackId !== 'string') continue
    const maskTrack = trackOrder.get(raw.trackId)
    if (!maskTrack || !maskTrack.visible || maskTrack.order >= itemTrack.order) continue
    const from = typeof raw.from === 'number' ? raw.from : 0
    const dur = typeof raw.durationInFrames === 'number' ? raw.durationInFrames : 0
    if (from < itemEnd && from + dur > item.from) return true
  }
  return false
}

function isPlain3dImageFastPath(
  item: ImageItem,
  docRecord: Record<string, unknown> | null,
  scope: ScopeTimeline | null,
  hasColorManagement: boolean,
): boolean {
  const t3d = docRecord?.transform3d
  const is3d = isRecord(t3d) && t3d.is3d === true
  if (!is3d || hasColorManagement) return false
  if ((item.effects ?? []).some((e) => e.enabled)) return false
  if ((item.transform?.cornerRadius ?? 0) > 0) return false
  if (item.cornerPin) return false
  if (hasActiveCrop(item, scope)) return false
  if (hasMaskOverItem(item, scope)) return false
  return true
}

function effectiveFit(
  item: VideoItem | ImageItem,
  docRecord: Record<string, unknown> | null,
  scope: ScopeTimeline | null,
  hasColorManagement: boolean,
): MediaFit {
  if (item.fit) return item.fit
  if (item.type === 'image' && isPlain3dImageFastPath(item, docRecord, scope, hasColorManagement)) {
    return 'stretch'
  }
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
  const subscribedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const lastCommittedDoc = subscribedDoc ?? useSessionStore.getState().lastCommittedDoc
  const subscribedCompId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const activeCompositionId =
    subscribedCompId ?? useCompositionNavigationStore.getState().activeCompositionId

  const fitValue = useMemo<MediaFit | 'mixed'>(() => {
    if (fitItems.length === 0) return 'contain'
    const scope: ScopeTimeline | null = lastCommittedDoc
      ? activeCompositionId
        ? (lastCommittedDoc.timeline.compositions?.find((c) => c.id === activeCompositionId) ?? null)
        : lastCommittedDoc.timeline
      : null
    const docItemsById = new Map<string, Record<string, unknown>>()
    if (Array.isArray(scope?.items)) {
      for (const entry of scope.items) {
        if (isRecord(entry) && typeof entry.id === 'string') {
          docItemsById.set(entry.id, entry)
        }
      }
    }
    const meta = lastCommittedDoc?.metadata as Record<string, unknown> | undefined
    const hasColorManagement = Boolean(meta?.colorManagement)
    const first = effectiveFit(
      fitItems[0]!,
      docItemsById.get(fitItems[0]!.id) ?? null,
      scope,
      hasColorManagement,
    )
    return fitItems.every(
      (item) => effectiveFit(item, docItemsById.get(item.id) ?? null, scope, hasColorManagement) === first,
    )
      ? first
      : 'mixed'
  }, [fitItems, lastCommittedDoc, activeCompositionId])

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
