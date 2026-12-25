import { useTranslation } from 'react-i18next'
import { MediaPickerDialog } from '@/features/timeline/deps/media-library'
import { useItemsStore } from '../stores/items-store'
import {
  isReplaceableMediaItem,
  replaceClipMedia,
  useReplaceMediaDialogStore,
} from '../stores/actions/replace-media-actions'

export function ReplaceMediaDialog() {
  const { t } = useTranslation()
  const itemId = useReplaceMediaDialogStore((s) => s.itemId)
  const close = useReplaceMediaDialogStore((s) => s.close)
  const item = useItemsStore((s) => (itemId ? s.itemById[itemId] : undefined))

  if (!itemId || !isReplaceableMediaItem(item)) return null

  return (
    <MediaPickerDialog
      open
      onClose={close}
      filterType={item.type}
      title={t('timeline.replaceMedia.dialogTitle')}
      onSelect={(mediaId) => {
        replaceClipMedia(itemId, mediaId)
      }}
    />
  )
}
