import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { ContextMenuItem, ContextMenuSeparator } from '@/components/ui/context-menu'
import { useItemsStore } from '../deps/timeline'
import { useSourceChannelCount } from '../hooks/use-source-channel-count'
import { useMixerStore } from '../stores/mixer-store'

/** "Map channels…" in a clip's context menu; only for a clip whose source has two or more audio channels. */
export const MapChannelsMenuItem = memo(function MapChannelsMenuItem({ itemId }: { itemId: string }) {
  const { t } = useTranslation()
  const mediaId = useItemsStore((s) => s.itemById[itemId]?.mediaId)
  const channels = useSourceChannelCount(mediaId)
  if (channels === null || channels < 2) return null
  return (
    <>
      <ContextMenuItem onClick={() => useMixerStore.getState().openChannelMap(itemId)}>
        {t('audioMixer.channelMap.menuItem')}
      </ContextMenuItem>
      <ContextMenuSeparator />
    </>
  )
})
