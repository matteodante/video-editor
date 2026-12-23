import { useTranslation } from 'react-i18next'
import {
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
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
import { splitAllItemsAtFrame } from '../../stores/actions'
import { useItemsStore } from '../../stores/items-store'
import { notifyRefusedChange } from '../../stores/session-refusal'
import { getActiveSessionCompositionId, useSessionStore } from '../../stores/session-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'

async function pasteAtPlayhead(): Promise<void> {
  const { currentFrame } = usePlaybackStore.getState()
  if (await settlePendingItemCut()) pasteTimelineClipboard(currentFrame)
}

function includeInExport(ids: readonly string[]): void {
  const compositionId = getActiveSessionCompositionId()
  const commands = ids.map((id) => ({
    op: 'setGuide' as const,
    composition_id: compositionId,
    item_id: id,
    is_guide: false,
  }))
  useSessionStore
    .getState()
    .dispatchCommand(
      { op: 'batch', composition_id: compositionId, commands },
      { type: 'UPDATE_ITEM', payload: { ids: [...ids] } },
    )
    .then((delta) => {
      if (delta) useTimelineSettingsStore.getState().markDirty()
    })
    .catch(notifyRefusedChange)
}

/** Cut, copy, paste, duplicate and split: what the shortcuts do, for a person who does not know them. */
export function ClipEditMenuItems({ isPlayheadInside }: { isPlayheadInside: () => boolean }) {
  const { t } = useTranslation()
  const hotkeys = useResolvedHotkeys()
  const canPaste = useClipboardStore((s) => (s.itemsClipboard?.items.length ?? 0) > 0)

  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const itemById = useItemsStore((s) => s.itemById)
  const guideIds = selectedItemIds.filter((id) => itemById[id]?.isGuide === true)

  const entries = [
    ['cut', hotkeys.CUT, cutSelectedTimelineItems, true],
    ['copy', hotkeys.COPY, copySelectedTimelineItems, true],
    ['paste', hotkeys.PASTE, () => void pasteAtPlayhead(), canPaste],
    ['duplicate', hotkeys.DUPLICATE_SELECTED, duplicateSelectedTimelineItems, true],
    [
      'splitAtPlayhead',
      hotkeys.SPLIT_AT_PLAYHEAD_ALT,
      () => void splitAllItemsAtFrame(usePlaybackStore.getState().currentFrame),
      isPlayheadInside(),
    ],
  ] as const

  return (
    <>
      {entries.map(([name, hotkey, run, enabled]) => (
        <ContextMenuItem key={name} disabled={!enabled} onClick={() => run()}>
          {t(`timeline.contextMenu.${name}`)}
          <ContextMenuShortcut>{formatHotkeyBinding(hotkey)}</ContextMenuShortcut>
        </ContextMenuItem>
      ))}
      {guideIds.length > 0 && (
        <ContextMenuItem onClick={() => includeInExport(guideIds)}>
          {t('timeline.contextMenu.includeInExport')}
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}
