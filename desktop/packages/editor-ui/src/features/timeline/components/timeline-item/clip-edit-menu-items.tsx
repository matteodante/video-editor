import { Check } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { TimelineItem } from '@/types/timeline'
import {
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
} from '@/components/ui/context-menu'
import { formatHotkeyBinding } from '@/config/hotkeys'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import { useClipboardStore } from '@/shared/state/clipboard'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  copySelectedTimelineItems,
  cutSelectedTimelineItems,
  duplicateSelectedTimelineItems,
  pasteTimelineClipboard,
  settlePendingItemCut,
} from '../../hooks/shortcuts/timeline-clipboard'
import { useSelectionStore } from '@/shared/state/selection'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import {
  getClipSpeed,
  isReplaceableMediaItem,
  openReplaceMediaDialog,
  setItemsSpeed,
  splitAllItemsAtFrame,
  toggleItemsEnabled,
  trimItemToPlayhead,
} from '../../stores/actions'
import { useItemsStore } from '../../stores/items-store'
import { notifyRefusedChange } from '../../stores/session-refusal'
import { getActiveSessionCompositionId, useSessionStore } from '../../stores/session-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import { filterUnlockedItemIds, getSynchronizedLinkedItems } from '../../utils/linked-items'
import { beginClipRename } from './clip-rename-field'

const SPEEDS = [0.25, 0.5, 0.75, 1, 1.5, 2, 4]

const hasSpeed = ({ type }: TimelineItem) =>
  type === 'video' || type === 'audio' || type === 'composition'

/** The export leaves out only the picture of a clip, so a clip that can have sound is not offered it. */
const canLeaveOut = (item: TimelineItem) => !hasSpeed(item)

async function pasteAtPlayhead(): Promise<void> {
  const { currentFrame } = usePlaybackStore.getState()
  if (await settlePendingItemCut()) pasteTimelineClipboard(currentFrame)
}

/** Clips on a locked track stay as they are. */
export function setLeftOutOfExport(selectedIds: string[], isLeftOut: boolean): void {
  const { items, tracks } = useItemsStore.getState()
  const ids = filterUnlockedItemIds(items, resolveEffectiveTrackStates(tracks), selectedIds)
  if (ids.length === 0) return
  const compositionId = getActiveSessionCompositionId()
  const commands = ids.map((id) => ({
    op: 'setGuide' as const,
    composition_id: compositionId,
    item_id: id,
    is_guide: isLeftOut,
  }))
  useSessionStore
    .getState()
    .dispatchCommand(
      { op: 'batch', composition_id: compositionId, commands },
      { type: 'UPDATE_ITEM', payload: { ids } },
    )
    .then((delta) => {
      if (delta) useTimelineSettingsStore.getState().markDirty()
    })
    .catch(notifyRefusedChange)
}

interface ClipEditMenuItemsProps {
  itemId: string
  isPlayheadInside: () => boolean
  /** Runs something once the menu is closed. */
  afterMenu: (run: () => void) => void
}

/** What a person does to any clip: the edits the shortcuts do too, its name, its speed, the export. */
export function ClipEditMenuItems({ itemId, isPlayheadInside, afterMenu }: ClipEditMenuItemsProps) {
  const { t } = useTranslation()
  const hotkeys = useResolvedHotkeys()
  const canPaste = useClipboardStore((s) => (s.itemsClipboard?.items.length ?? 0) > 0)

  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const items = useItemsStore((s) => s.items)
  const itemById = useItemsStore((s) => s.itemById)
  const brokenMediaIds = useMediaLibraryStore((s) => s.brokenMediaIds)
  const selected = selectedItemIds.flatMap((id) => itemById[id] ?? [])
  const clickedItem = itemById[itemId]
  const speedClips = selected.filter(hasSpeed)
  const speeds = new Set(speedClips.map(getClipSpeed))
  const leftOut = selected.filter((item) => item.isGuide)
  const exported = selected.filter((item) => !item.isGuide && canLeaveOut(item))
  const tracks = useItemsStore((s) => s.tracks)
  const effectiveTracks = resolveEffectiveTrackStates(tracks)
  const toggleSeedIds = selected.length > 0 ? selected.map((i) => i.id) : [itemId]
  const toggleExpandedIds = Array.from(
    new Set(
      toggleSeedIds.flatMap((id) => [id, ...getSynchronizedLinkedItems(items, id).map((i) => i.id)]),
    ),
  )
  const toggleUnlockedIds = filterUnlockedItemIds(items, effectiveTracks, toggleExpandedIds)
  const canToggleEnabled = toggleUnlockedIds.length > 0
  const allTargetsDisabled =
    (canToggleEnabled ? toggleUnlockedIds : toggleExpandedIds).every(
      (id) => itemById[id]?.enabled === false,
    )
  const playheadInside = isPlayheadInside()
  const outsideReason = playheadInside
    ? undefined
    : t('timeline.contextMenu.movePlayheadInsideClip')

  const isSingleLogicalClip =
    selected.length <= 1 ||
    (clickedItem !== undefined &&
      (() => {
        const linkedIds = new Set(getSynchronizedLinkedItems(items, itemId).map((i) => i.id))
        return selected.every((i) => linkedIds.has(i.id))
      })())
  const canReplaceMedia =
    isSingleLogicalClip &&
    isReplaceableMediaItem(clickedItem) &&
    !brokenMediaIds.includes(clickedItem.mediaId)

  const entries = [
    ['cut', hotkeys.CUT, cutSelectedTimelineItems, true, undefined, undefined],
    ['copy', hotkeys.COPY, copySelectedTimelineItems, true, undefined, undefined],
    ['paste', hotkeys.PASTE, () => void pasteAtPlayhead(), canPaste, undefined, undefined],
    ['duplicate', hotkeys.DUPLICATE_SELECTED, duplicateSelectedTimelineItems, true, undefined, undefined],
    [
      'splitAtPlayhead',
      hotkeys.SPLIT_AT_PLAYHEAD_ALT,
      () => void splitAllItemsAtFrame(usePlaybackStore.getState().currentFrame),
      playheadInside,
      outsideReason,
      'clip-menu-split',
    ],
    [
      'rippleTrimStartToPlayhead',
      hotkeys.RIPPLE_TRIM_START,
      () => void trimItemToPlayhead(itemId, 'start', 'ripple', usePlaybackStore.getState().currentFrame),
      playheadInside,
      outsideReason,
      'clip-menu-ripple-trim-start',
    ],
    [
      'rippleTrimEndToPlayhead',
      hotkeys.RIPPLE_TRIM_END,
      () => void trimItemToPlayhead(itemId, 'end', 'ripple', usePlaybackStore.getState().currentFrame),
      playheadInside,
      outsideReason,
      'clip-menu-ripple-trim-end',
    ],
    [
      'trimStartToPlayhead',
      hotkeys.TRIM_START_TO_PLAYHEAD,
      () => void trimItemToPlayhead(itemId, 'start', 'plain', usePlaybackStore.getState().currentFrame),
      playheadInside,
      outsideReason,
      'clip-menu-trim-start',
    ],
    [
      'trimEndToPlayhead',
      hotkeys.TRIM_END_TO_PLAYHEAD,
      () => void trimItemToPlayhead(itemId, 'end', 'plain', usePlaybackStore.getState().currentFrame),
      playheadInside,
      outsideReason,
      'clip-menu-trim-end',
    ],
  ] as const

  return (
    <>
      {entries.map(([name, hotkey, run, enabled, title, testId]) => (
        <div key={name} title={!enabled ? title : undefined}>
          <ContextMenuItem
            data-testid={testId}
            disabled={!enabled}
            onClick={() => run()}
          >
            {t(`timeline.contextMenu.${name}`)}
            <ContextMenuShortcut>{formatHotkeyBinding(hotkey)}</ContextMenuShortcut>
          </ContextMenuItem>
        </div>
      ))}
      <ContextMenuItem
        data-testid="clip-menu-rename"
        onClick={() => afterMenu(() => beginClipRename(itemId))}
      >
        {t('timeline.contextMenu.rename')}
      </ContextMenuItem>
      {canReplaceMedia && (
        <ContextMenuItem
          data-testid="clip-menu-replace-media"
          onClick={() => afterMenu(() => openReplaceMediaDialog(itemId))}
        >
          {t('timeline.contextMenu.replaceMedia')}
        </ContextMenuItem>
      )}
      {speedClips.length > 0 && (
        <ContextMenuSub>
          <ContextMenuSubTrigger data-testid="clip-menu-speed">
            {t('timeline.contextMenu.speed')}
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            {SPEEDS.map((value) => (
              <ContextMenuItem
                key={value}
                data-testid={`clip-menu-speed-${value}`}
                onClick={() => void setItemsSpeed(speedClips.map((item) => item.id), value)}
              >
                {`${value}x`}
                {speeds.size === 1 && speeds.has(value) && <Check className="ml-auto" />}
              </ContextMenuItem>
            ))}
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}
      <div title={!canToggleEnabled ? t('timeline.contextMenu.unlockTrackToToggleClip') : undefined}>
        <ContextMenuItem
          data-testid="clip-menu-toggle-enabled"
          disabled={!canToggleEnabled}
          onClick={() => toggleItemsEnabled(toggleSeedIds, allTargetsDisabled)}
        >
          {t(allTargetsDisabled ? 'timeline.contextMenu.enableClip' : 'timeline.contextMenu.disableClip')}
          <ContextMenuShortcut>{formatHotkeyBinding(hotkeys.TOGGLE_ITEM_ENABLED)}</ContextMenuShortcut>
        </ContextMenuItem>
      </div>
      {leftOut.length > 0 && (
        <ContextMenuItem
          data-testid="clip-menu-include-in-export"
          onClick={() => setLeftOutOfExport(leftOut.map((item) => item.id), false)}
        >
          {t('timeline.contextMenu.includeInExport')}
        </ContextMenuItem>
      )}
      {exported.length > 0 && (
        <ContextMenuItem
          data-testid="clip-menu-leave-out-of-export"
          onClick={() => setLeftOutOfExport(exported.map((item) => item.id), true)}
        >
          {t('timeline.contextMenu.leaveOutOfExport')}
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}
