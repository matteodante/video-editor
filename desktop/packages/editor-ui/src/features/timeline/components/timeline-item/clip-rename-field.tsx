import { useTranslation } from 'react-i18next'
import { create } from 'zustand'
import { InlineNameField } from '@/shared/ui/property-controls'
import { updateItems } from '../../stores/actions'
import { useItemsStore } from '../../stores/items-store'
import { isLinkedSelectionEnabled } from '../../stores/actions/edit/shared'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import { filterUnlockedItemIds, getSynchronizedLinkedItems } from '../../utils/linked-items'

/** The clip whose name is being changed on the timeline. */
const useClipRenameStore = create<{ itemId: string | null }>(() => ({ itemId: null }))

export function beginClipRename(itemId: string): void {
  useClipRenameStore.setState({ itemId })
}

/** Names a clip, and the sound or picture that is edited with it, in one undo step. */
export function renameClip(itemId: string, name: string): void {
  const { items, tracks } = useItemsStore.getState()
  const ids = isLinkedSelectionEnabled()
    ? getSynchronizedLinkedItems(items, itemId).map(({ id }) => id)
    : [itemId]
  const unlocked = filterUnlockedItemIds(items, resolveEffectiveTrackStates(tracks), ids)
  updateItems(unlocked.map((id) => ({ id, updates: { label: name } })))
}

export function ClipRenameField({ itemId, left }: { itemId: string; left: number }) {
  const { t } = useTranslation()
  const isOpen = useClipRenameStore((s) => s.itemId === itemId)
  const name = useItemsStore((s) => (isOpen ? s.itemById[itemId]?.label : undefined))
  if (!isOpen) return null
  return (
    <InlineNameField
      name={name ?? ''}
      onRename={(next) => renameClip(itemId, next)}
      onClose={() => useClipRenameStore.setState({ itemId: null })}
      aria-label={t('timeline.contextMenu.clipName')}
      data-testid="clip-name-input"
      className="absolute top-0.5 z-50 h-5 w-40 rounded border border-primary bg-background px-1 text-[11px] text-foreground outline-none"
      style={{ left: left + 2 }}
    />
  )
}
