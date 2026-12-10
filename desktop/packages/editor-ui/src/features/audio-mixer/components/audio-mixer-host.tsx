import { memo } from 'react'
import { useMixerStore } from '../stores/mixer-store'
import { ChannelMapDialog } from './channel-map-dialog'
import { TrackMixerPanel } from './track-mixer-panel'

/** Mounts the Track Mixer panel and the channel-mapping dialog while they are open. */
export const AudioMixerHost = memo(function AudioMixerHost() {
  const panelOpen = useMixerStore((s) => s.panelOpen)
  const channelMapItemId = useMixerStore((s) => s.channelMapItemId)
  return (
    <>
      {panelOpen && <TrackMixerPanel />}
      {channelMapItemId && <ChannelMapDialog key={channelMapItemId} itemId={channelMapItemId} />}
    </>
  )
})
