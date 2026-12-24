import { memo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/shared/ui/cn'
import { Button } from '@/components/ui/button'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import { Power, PowerOff, Lock, GripVertical, Radio, FoldHorizontal, Link2 } from 'lucide-react'
import type { TimelineTrack } from '@/types/timeline'
import { useTrackDrag } from '../hooks/use-track-drag'
import { TIMELINE_SIDEBAR_WIDTH } from '../constants'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import { InlineNameField } from '@/shared/ui/property-controls'
import { useAfterMenu } from '@/shared/ui/use-after-menu'
import { updateTracks } from '../stores/actions'
import { useItemsStore } from '../stores/items-store'
import { isTrackDisabled } from '@/features/timeline/utils/classic-tracks'
import { isTrackSyncLockActive } from '../utils/track-sync-lock'
import { AutomationLaneToggle } from '@/features/timeline/deps/audio-mixer-ui'
import { useTrackRowResizeInset } from './track-row-frame'

interface TrackHeaderProps {
  track: TimelineTrack
  isActive: boolean
  isSelected: boolean
  canDeleteTrack: boolean
  canDeleteEmptyTracks: boolean
  onToggleLock: () => void
  onToggleSyncLock: () => void
  onToggleDisabled: () => void
  onToggleSolo: () => void
  onSelect: (e: React.MouseEvent) => void
  onCloseGaps?: () => void
  onAddVideoTrack: () => void
  onAddAudioTrack: () => void
  onDeleteTrack: () => void
  onDeleteEmptyTracks: () => void
}

function areTrackHeaderPropsEqual(prev: TrackHeaderProps, next: TrackHeaderProps): boolean {
  return (
    prev.track === next.track &&
    prev.isActive === next.isActive &&
    prev.isSelected === next.isSelected &&
    prev.canDeleteTrack === next.canDeleteTrack &&
    prev.canDeleteEmptyTracks === next.canDeleteEmptyTracks
  )
}

export const TrackHeader = memo(function TrackHeader({
  track,
  isActive,
  isSelected,
  canDeleteTrack,
  canDeleteEmptyTracks,
  onToggleLock,
  onToggleSyncLock,
  onToggleDisabled,
  onToggleSolo,
  onSelect,
  onCloseGaps,
  onAddVideoTrack,
  onAddAudioTrack,
  onDeleteTrack,
  onDeleteEmptyTracks,
}: TrackHeaderProps) {
  const { t } = useTranslation()
  const itemCount = useItemsStore((s) => s.itemsByTrackId[track.id]?.length ?? 0)
  const syncLockEnabled = isTrackSyncLockActive(track)
  const trackDisabled = isTrackDisabled(track)

  const { handleDragStart } = useTrackDrag(track)
  const resizeInset = useTrackRowResizeInset()
  const contentHeight = Math.max(20, track.height - resizeInset)
  const itemCountLabel = t('timeline.trackHeader.clipCount', { count: itemCount })
  const isSingleRowCompact = track.height < 38
  const controlButtonStyle = isSingleRowCompact
    ? { width: '18px', height: '18px' }
    : {
        width: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
        height: EDITOR_LAYOUT_CSS_VALUES.toolbarButtonSize,
      }

  const [isRenaming, setIsRenaming] = useState(false)
  const { afterMenu, onCloseAutoFocus } = useAfterMenu()
  const trackName = (size: string) =>
    isRenaming ? (
      <InlineNameField
        name={track.name}
        onRename={(name) => updateTracks(new Set([track.id]), { name })}
        onClose={() => setIsRenaming(false)}
        aria-label={t('timeline.trackHeader.trackName')}
        data-testid="track-name-input"
        className={cn(
          'h-4 min-w-0 flex-1 rounded border border-primary/50 bg-background px-1 font-mono font-semibold leading-none outline-none',
          size,
        )}
      />
    ) : (
      <span
        className={cn('min-w-0 truncate font-mono font-semibold leading-none', size)}
        data-testid="track-name"
        onDoubleClick={() => setIsRenaming(true)}
      >
        {track.name}
      </span>
    )

  const trackControlButtons = (
    <>
      {/* Disable Button */}
      <Button
        variant="ghost"
        size="icon"
        className="rounded hover:bg-secondary"
        style={controlButtonStyle}
        onClick={(e) => {
          e.stopPropagation()
          onToggleDisabled()
        }}
        onMouseDown={(e) => e.stopPropagation()}
        aria-label={
          trackDisabled
            ? t('timeline.trackHeader.enableTrack')
            : t('timeline.trackHeader.disableTrack')
        }
        data-tooltip={
          trackDisabled
            ? t('timeline.trackHeader.enableTrack')
            : t('timeline.trackHeader.disableTrack')
        }
      >
        {trackDisabled ? (
          <PowerOff className="w-3 h-3 text-primary" />
        ) : (
          <Power className="w-3 h-3 opacity-70" />
        )}
      </Button>

      {/* Solo Button */}
      <Button
        variant="ghost"
        size="icon"
        className="rounded hover:bg-secondary"
        style={controlButtonStyle}
        onClick={(e) => {
          e.stopPropagation()
          onToggleSolo()
        }}
        onMouseDown={(e) => e.stopPropagation()}
        aria-label={
          track.solo ? t('timeline.trackHeader.unsoloTrack') : t('timeline.trackHeader.soloTrack')
        }
        data-tooltip={
          track.solo ? t('timeline.trackHeader.unsoloTrack') : t('timeline.trackHeader.soloTrack')
        }
      >
        <Radio className={`w-3 h-3 ${track.solo ? 'text-primary' : ''}`} />
      </Button>

      {/* Lock Button */}
      <Button
        variant="ghost"
        size="icon"
        className="rounded hover:bg-secondary"
        style={controlButtonStyle}
        onClick={(e) => {
          e.stopPropagation()
          onToggleLock()
        }}
        onMouseDown={(e) => e.stopPropagation()}
        aria-label={
          track.locked ? t('timeline.trackHeader.unlockTrack') : t('timeline.trackHeader.lockTrack')
        }
        data-tooltip={
          track.locked ? t('timeline.trackHeader.unlockTrack') : t('timeline.trackHeader.lockTrack')
        }
      >
        <Lock className={`w-3 h-3 ${track.locked ? 'text-primary' : 'opacity-70'}`} />
      </Button>

      <Button
        variant="ghost"
        size="icon"
        className="rounded hover:bg-secondary"
        style={controlButtonStyle}
        onClick={(e) => {
          e.stopPropagation()
          onToggleSyncLock()
        }}
        onMouseDown={(e) => e.stopPropagation()}
        aria-label={
          syncLockEnabled
            ? t('timeline.trackHeader.disableSyncLock')
            : t('timeline.trackHeader.enableSyncLock')
        }
        data-tooltip={
          syncLockEnabled
            ? t('timeline.trackHeader.disableSyncLock')
            : t('timeline.trackHeader.enableSyncLock')
        }
      >
        <Link2 className={`w-3 h-3 ${syncLockEnabled ? 'text-primary' : 'opacity-70'}`} />
      </Button>

      <Button
        variant="ghost"
        size="icon"
        className="rounded hover:bg-secondary"
        style={controlButtonStyle}
        onClick={(e) => {
          e.stopPropagation()
          onCloseGaps?.()
        }}
        onMouseDown={(e) => e.stopPropagation()}
        aria-label={t('timeline.trackHeader.closeAllGaps')}
        data-tooltip={t('timeline.trackHeader.closeAllGaps')}
      >
        <FoldHorizontal className="w-3 h-3" />
      </Button>

      <AutomationLaneToggle track={track} style={controlButtonStyle} />
    </>
  )

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          className="relative overflow-hidden"
          style={{
            height: `${contentHeight}px`,
            contentVisibility: 'auto',
            containIntrinsicSize: `${TIMELINE_SIDEBAR_WIDTH}px ${contentHeight}px`,
          }}
          data-track-id={track.id}
          data-track-disabled={trackDisabled ? 'true' : undefined}
        >
          <div
            className={`
              flex flex-col overflow-hidden px-1
              cursor-grab active:cursor-grabbing relative
              ${isSelected ? 'bg-primary/10' : trackDisabled ? 'bg-muted/30 hover:bg-muted/40' : 'hover:bg-secondary/50'}
              ${isActive ? 'border-l-3 border-l-primary' : 'border-l-3 border-l-transparent'}
              ${trackDisabled ? 'text-muted-foreground' : ''}
              transition-colors duration-150
            `}
            style={{ height: `${contentHeight}px` }}
            onClick={onSelect}
            onMouseDown={handleDragStart}
          >
            {isSingleRowCompact ? (
              <div className="flex h-full min-h-0 items-center gap-1 overflow-hidden">
                <div className="flex h-4 w-3.5 shrink-0 items-center justify-center">
                  <GripVertical className="w-3 h-3 text-muted-foreground" aria-hidden="true" />
                </div>
                <div className="flex min-w-0 flex-1">{trackName('text-[11px]')}</div>
                <div className="flex shrink-0 items-center gap-0.5">{trackControlButtons}</div>
              </div>
            ) : (
              <>
                <div className="flex h-[21px] shrink-0 items-center gap-0.5 overflow-hidden border-b border-border/60">
                  <div className="flex h-5 w-4 shrink-0 items-center justify-center">
                    <GripVertical className="w-3.5 h-3.5 text-muted-foreground" aria-hidden="true" />
                  </div>
                  {trackControlButtons}
                </div>

                <div className="flex min-h-0 flex-1 items-center gap-1.5 overflow-hidden px-1.5">
                  {trackName('text-xs')}
                  <span className="shrink-0 text-[10px] leading-none text-muted-foreground">
                    {itemCountLabel}
                  </span>
                </div>
              </>
            )}
          </div>
        </div>
      </ContextMenuTrigger>

      <ContextMenuContent className="w-52" onCloseAutoFocus={onCloseAutoFocus}>
        <ContextMenuItem
          data-testid="track-menu-rename"
          onClick={() => afterMenu(() => setIsRenaming(true))}
        >
          {t('timeline.trackHeader.renameTrack')}
        </ContextMenuItem>
        <ContextMenuItem onClick={onCloseGaps}>
          {t('timeline.trackHeader.closeAllGaps')}
        </ContextMenuItem>

        <ContextMenuSeparator />
        <ContextMenuItem onClick={onAddVideoTrack}>
          {t('timeline.trackHeader.addVideoTrack')}
        </ContextMenuItem>
        <ContextMenuItem onClick={onAddAudioTrack}>
          {t('timeline.trackHeader.addAudioTrack')}
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem disabled={!canDeleteTrack} onClick={onDeleteTrack}>
          {t('timeline.trackHeader.deleteTrack')}
        </ContextMenuItem>
        <ContextMenuItem disabled={!canDeleteEmptyTracks} onClick={onDeleteEmptyTracks}>
          {t('timeline.trackHeader.deleteEmptyTracks')}
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  )
}, areTrackHeaderPropsEqual)
