import { memo, ReactNode, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import type { LazyContextMenuEventInit } from '../../utils/lazy-context-menu'
import { captureContextMenuEventInit, replayContextMenuEvent } from '../../utils/lazy-context-menu'
import { useSelectionStore } from '@/shared/state/selection'
import { useGradeClipboardStore } from '@/shared/state/grade-clipboard'
import { useItemsStore } from '../../stores/items-store'
import {
  copyGradeWithFeedback,
  itemHasColorGrade,
  pasteGradeWithFeedback,
} from '../../utils/grade-clipboard-ops'
import type { AnimatableProperty, PropertyKeyframes } from '@/types/keyframe'
import { getKeyframePropertyLabel } from '@/features/timeline/deps/keyframes'
import { formatHotkeyBinding } from '@/config/hotkeys'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import {
  getSharedProxyKey,
  importMediaLibraryService,
  proxyService,
  useMediaLibraryStore,
} from '@/features/timeline/deps/media-library'
import { i18n } from '@/i18n'
import { useAfterMenu } from '@/shared/ui/use-after-menu'
import { ClipEditMenuItems } from './clip-edit-menu-items'
import { MapChannelsMenuItem } from '@/features/timeline/deps/audio-mixer-ui'

type ItemContextMenuSectionProps = {
  t: ReturnType<typeof useTranslation>['t']
  hotkeys: ReturnType<typeof useResolvedHotkeys>
}

type JoinActionsProps = ItemContextMenuSectionProps & {
  canJoinSelected: boolean
  hasJoinableLeft: boolean
  hasJoinableRight: boolean
  closerEdge: 'left' | 'right' | null
  onJoinSelected: () => void
  onJoinLeft: () => void
  onJoinRight: () => void
}

type LinkActionsProps = ItemContextMenuSectionProps & {
  canLinkSelected?: boolean
  canUnlinkSelected?: boolean
  onLinkSelected?: () => void
  onUnlinkSelected?: () => void
}

type KeyframeActionsProps = ItemContextMenuSectionProps & {
  propertiesWithKeyframes: PropertyKeyframes[]
  onClearAllKeyframes?: () => void
  onClearPropertyKeyframes?: (property: AnimatableProperty) => void
}

type CaptionActionsProps = ItemContextMenuSectionProps & {
  canManageCaptions?: boolean
  hasCaptions?: boolean
  isGeneratingCaptions?: boolean
  canExtractEmbeddedSubtitles?: boolean
  canConsolidateCaptionsToSegment?: boolean
  onGenerateCaptions?: () => void
  onExtractEmbeddedSubtitles?: () => void
  onConsolidateCaptionsToSegment?: () => void
}

type CompositionActionsProps = ItemContextMenuSectionProps & {
  isCompositionItem?: boolean
  isMotionCompositionItem?: boolean
  canOpenInMotion?: boolean
  canCreatePreComp?: boolean
  onOpenInMotion?: () => void
  onEnterComposition?: () => void
  onDissolveComposition?: () => void
  onCreatePreComp?: () => void
}

type MediaActionsProps = ItemContextMenuSectionProps & {
  canReverse?: boolean
  isReversed?: boolean
  /** The engine would refuse the reverse (it does not draw reversed video): shown disabled, with why. */
  reverseRefused?: boolean
  isVideoItem?: boolean
  canRemoveSilence?: boolean
  canMarkBeats?: boolean
  canSplitAtSceneCuts?: boolean
  canRemoveFillers?: boolean
  isRemovingFillers?: boolean
  isTextItem?: boolean
  proxyMediaId?: string | null
  onReverse?: () => void
  onFreezeFrame?: () => void
  onRemoveSilence?: () => void
  onMarkBeats?: (mode?: 'beats' | 'bars' | 'strong') => void
  onSplitAtSceneCuts?: () => void
  onRemoveFillers?: () => void
  onGenerateAudioFromText?: () => void
}

type LayoutActionsProps = ItemContextMenuSectionProps & {
  selectedCount: number
  onBentoLayout?: () => void
}

type DestructiveActionsProps = ItemContextMenuSectionProps & {
  isSelected: boolean
  onRippleDelete: () => void
  onDelete: () => void
}

type JoinActionsConfig = Omit<JoinActionsProps, keyof ItemContextMenuSectionProps>
type LinkActionsConfig = Omit<LinkActionsProps, keyof ItemContextMenuSectionProps>
type MediaActionsConfig = Omit<MediaActionsProps, keyof ItemContextMenuSectionProps>
type CaptionActionsConfig = Omit<CaptionActionsProps, keyof ItemContextMenuSectionProps>
type CompositionActionsConfig = Omit<CompositionActionsProps, keyof ItemContextMenuSectionProps>
type DestructiveActionsConfig = Omit<DestructiveActionsProps, keyof ItemContextMenuSectionProps>

type KeyframeActionsConfig = Omit<
  KeyframeActionsProps,
  keyof ItemContextMenuSectionProps | 'propertiesWithKeyframes'
> & {
  keyframedProperties?: PropertyKeyframes[]
}

type LayoutActionsConfig = {
  onBentoLayout?: () => void
}

export interface ItemContextMenuProps {
  children: ReactNode
  itemId: string
  trackLocked: boolean
  /** Asked when the menu opens: the playhead moves without drawing the clip again. */
  isPlayheadInside: () => boolean
  joinActions: JoinActionsConfig
  destructiveActions: DestructiveActionsConfig
  linkActions?: LinkActionsConfig
  keyframeActions?: KeyframeActionsConfig
  layoutActions?: LayoutActionsConfig
  mediaActions?: MediaActionsConfig
  captionActions?: CaptionActionsConfig
  compositionActions?: CompositionActionsConfig
  /** The clip whose audio channels "Map channels…" maps, when it can have more than one. */
  channelMapItemId?: string
}

export const ItemContextMenu = memo(function ItemContextMenu({
  children,
  ...menu
}: ItemContextMenuProps) {
  const [hasActivated, setHasActivated] = useState(false)
  const [pendingActivation, setPendingActivation] = useState<LazyContextMenuEventInit | null>(null)

  if (!hasActivated) {
    return (
      <ItemContextMenuTriggerOnly
        trackLocked={menu.trackLocked}
        onActivate={(eventInit) => {
          setPendingActivation(eventInit)
          setHasActivated(true)
        }}
      >
        {children}
      </ItemContextMenuTriggerOnly>
    )
  }

  return (
    <ItemContextMenuFull
      {...menu}
      pendingActivation={pendingActivation}
      onPendingActivationHandled={() => setPendingActivation(null)}
    >
      {children}
    </ItemContextMenuFull>
  )
})

const ItemContextMenuTriggerOnly = memo(function ItemContextMenuTriggerOnly({
  children,
  trackLocked,
  onActivate,
}: {
  children: ReactNode
  trackLocked: boolean
  onActivate: (eventInit: LazyContextMenuEventInit) => void
}) {
  return (
    <span
      data-item-context-anchor
      style={{ display: 'contents' }}
      onContextMenu={(e) => {
        if (trackLocked) return
        e.stopPropagation()
        e.preventDefault()
        onActivate(captureContextMenuEventInit(e.nativeEvent))
      }}
    >
      {children}
    </span>
  )
})

const ItemContextMenuFull = memo(function ItemContextMenuFull({
  children,
  itemId,
  trackLocked,
  isPlayheadInside,
  joinActions,
  destructiveActions,
  linkActions,
  keyframeActions,
  layoutActions,
  mediaActions,
  captionActions,
  compositionActions,
  channelMapItemId,
  pendingActivation,
  onPendingActivationHandled,
}: Omit<ItemContextMenuProps, 'children'> & {
  children: ReactNode
  pendingActivation?: LazyContextMenuEventInit | null
  onPendingActivationHandled?: () => void
}) {
  const { t } = useTranslation()
  const triggerRef = useRef<HTMLSpanElement | null>(null)
  const { afterMenu, onCloseAutoFocus } = useAfterMenu()
  const hotkeys = useResolvedHotkeys()
  const selectedCount = useSelectionStore((s) => s.selectedItemIds.length)
  const propertiesWithKeyframes = useMemo(() => {
    if (!keyframeActions?.keyframedProperties) return []
    return keyframeActions.keyframedProperties.filter((p) => p.keyframes.length > 0)
  }, [keyframeActions?.keyframedProperties])

  useLayoutEffect(() => {
    if (!pendingActivation || !triggerRef.current) {
      return
    }

    replayContextMenuEvent(triggerRef.current, pendingActivation)
    onPendingActivationHandled?.()
  }, [onPendingActivationHandled, pendingActivation])

  return (
    <ContextMenu modal={false}>
      <ContextMenuTrigger asChild disabled={trackLocked}>
        <span ref={triggerRef} data-item-context-anchor style={{ display: 'contents' }}>
          {children}
        </span>
      </ContextMenuTrigger>
      <ContextMenuContent onCloseAutoFocus={onCloseAutoFocus}>
        <ClipEditMenuItems
          itemId={itemId}
          isPlayheadInside={isPlayheadInside}
          afterMenu={afterMenu}
        />
        <JoinActions t={t} hotkeys={hotkeys} {...joinActions} />
        {linkActions && <LinkActions t={t} hotkeys={hotkeys} {...linkActions} />}
        <KeyframeActions
          t={t}
          hotkeys={hotkeys}
          propertiesWithKeyframes={propertiesWithKeyframes}
          onClearAllKeyframes={keyframeActions?.onClearAllKeyframes}
          onClearPropertyKeyframes={keyframeActions?.onClearPropertyKeyframes}
        />
        <LayoutActions
          t={t}
          hotkeys={hotkeys}
          selectedCount={selectedCount}
          onBentoLayout={layoutActions?.onBentoLayout}
        />
        {mediaActions && <MediaActions t={t} hotkeys={hotkeys} isPlayheadInside={isPlayheadInside} {...mediaActions} />}
        {channelMapItemId && <MapChannelsMenuItem itemId={channelMapItemId} />}
        {captionActions && <CaptionActions t={t} hotkeys={hotkeys} {...captionActions} />}
        <GradeActions t={t} />
        {compositionActions && (
          <CompositionActions t={t} hotkeys={hotkeys} {...compositionActions} />
        )}
        <DestructiveActions t={t} hotkeys={hotkeys} {...destructiveActions} />
      </ContextMenuContent>
    </ContextMenu>
  )
})

function GradeActions({ t }: { t: ReturnType<typeof useTranslation>['t'] }) {
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const hasCopiedGrade = useGradeClipboardStore((s) => s.grade !== null && s.grade.length > 0)
  const canCopyGrade = useItemsStore((s) =>
    selectedItemIds.some((itemId) => itemHasColorGrade(s.itemById[itemId])),
  )
  const hasVisualSelection = useItemsStore((s) =>
    selectedItemIds.some((itemId) => {
      const item = s.itemById[itemId]
      return item !== undefined && item.type !== 'audio'
    }),
  )
  const canPasteGrade = hasCopiedGrade && hasVisualSelection

  if (!canCopyGrade && !canPasteGrade) return null

  const handleCopyGrade = () => {
    const { itemById } = useItemsStore.getState()
    const sourceId = selectedItemIds.find((itemId) => itemHasColorGrade(itemById[itemId]))
    if (sourceId) copyGradeWithFeedback(sourceId)
  }

  const handlePasteGrade = () => {
    pasteGradeWithFeedback(selectedItemIds)
  }

  return (
    <>
      {canCopyGrade && (
        <ContextMenuItem onClick={handleCopyGrade}>
          {t('timeline.contextMenu.copyGrade')}
        </ContextMenuItem>
      )}
      {canPasteGrade && (
        <ContextMenuItem onClick={handlePasteGrade}>
          {t('timeline.contextMenu.pasteGrade')}
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}

function JoinActions({
  t,
  hotkeys,
  canJoinSelected,
  hasJoinableLeft,
  hasJoinableRight,
  closerEdge,
  onJoinSelected,
  onJoinLeft,
  onJoinRight,
}: JoinActionsProps) {
  const showJoinLeft = hasJoinableLeft && (closerEdge === 'left' || !hasJoinableRight)
  const showJoinRight = hasJoinableRight && (closerEdge === 'right' || !hasJoinableLeft)
  const hasJoinOption = showJoinLeft || showJoinRight || canJoinSelected

  if (!hasJoinOption) return null

  const joinShortcut = formatHotkeyBinding(hotkeys.JOIN_ITEMS)

  return (
    <>
      {showJoinLeft && (
        <ContextMenuItem onClick={onJoinLeft}>
          {t('timeline.contextMenu.joinWithPrevious')}
          <ContextMenuShortcut>{joinShortcut}</ContextMenuShortcut>
        </ContextMenuItem>
      )}
      {showJoinRight && (
        <ContextMenuItem onClick={onJoinRight}>
          {t('timeline.contextMenu.joinWithNext')}
          <ContextMenuShortcut>{joinShortcut}</ContextMenuShortcut>
        </ContextMenuItem>
      )}
      {canJoinSelected && (
        <ContextMenuItem onClick={onJoinSelected}>
          {t('timeline.contextMenu.joinSelected')}
          <ContextMenuShortcut>{joinShortcut}</ContextMenuShortcut>
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}

function LinkActions({
  t,
  hotkeys,
  canLinkSelected,
  canUnlinkSelected,
  onLinkSelected,
  onUnlinkSelected,
}: LinkActionsProps) {
  if (!canLinkSelected && !canUnlinkSelected) return null

  return (
    <>
      {canLinkSelected && onLinkSelected && (
        <ContextMenuItem onClick={onLinkSelected}>
          {t('timeline.contextMenu.linkClips')}
          <ContextMenuShortcut>{formatHotkeyBinding(hotkeys.LINK_AUDIO_VIDEO)}</ContextMenuShortcut>
        </ContextMenuItem>
      )}
      {canUnlinkSelected && onUnlinkSelected && (
        <ContextMenuItem onClick={onUnlinkSelected}>
          {t('timeline.contextMenu.unlinkClips')}
          <ContextMenuShortcut>
            {formatHotkeyBinding(hotkeys.UNLINK_AUDIO_VIDEO)}
          </ContextMenuShortcut>
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}

function KeyframeActions({
  t,
  hotkeys,
  propertiesWithKeyframes,
  onClearAllKeyframes,
  onClearPropertyKeyframes,
}: KeyframeActionsProps) {
  if (propertiesWithKeyframes.length === 0) return null

  return (
    <>
      <ContextMenuSub>
        <ContextMenuSubTrigger>{t('timeline.contextMenu.clearKeyframes')}</ContextMenuSubTrigger>
        <ContextMenuSubContent className="w-48">
          <ContextMenuItem onClick={onClearAllKeyframes}>
            {t('timeline.contextMenu.clearAll')}
            <ContextMenuShortcut>
              {formatHotkeyBinding(hotkeys.CLEAR_KEYFRAMES)}
            </ContextMenuShortcut>
          </ContextMenuItem>
          <ContextMenuSeparator />
          {propertiesWithKeyframes.map(({ property }) => (
            <ContextMenuItem key={property} onClick={() => onClearPropertyKeyframes?.(property)}>
              {getKeyframePropertyLabel(t, property)}
            </ContextMenuItem>
          ))}
        </ContextMenuSubContent>
      </ContextMenuSub>
      <ContextMenuSeparator />
    </>
  )
}

function LayoutActions({ t, selectedCount, onBentoLayout }: LayoutActionsProps) {
  if (selectedCount < 2 || !onBentoLayout) return null

  return (
    <>
      <ContextMenuItem onClick={onBentoLayout}>
        {t('timeline.contextMenu.bentoLayout')}
      </ContextMenuItem>
      <ContextMenuSeparator />
    </>
  )
}

function MediaActions({
  t,
  hotkeys,
  canReverse,
  isReversed,
  reverseRefused,
  isVideoItem,
  isPlayheadInside,
  canRemoveSilence,
  canMarkBeats,
  canSplitAtSceneCuts,
  canRemoveFillers,
  isRemovingFillers,
  isTextItem,
  proxyMediaId,
  onReverse,
  onFreezeFrame,
  onRemoveSilence,
  onMarkBeats,
  onSplitAtSceneCuts,
  onRemoveFillers,
  onGenerateAudioFromText,
}: MediaActionsProps & Pick<ItemContextMenuProps, 'isPlayheadInside'>) {
  return (
    <>
      {proxyMediaId && <ClipProxyActions t={t} mediaId={proxyMediaId} />}
      {canReverse && onReverse && (
        <>
          {reverseRefused ? (
            <ContextMenuItem disabled className="flex-col items-start gap-0.5">
              <span>{t('timeline.contextMenu.reverse')}</span>
              <span className="text-[11px] text-muted-foreground">
                {t('sessionRefusal.reverseVideoUnavailable')}
              </span>
            </ContextMenuItem>
          ) : (
            <ContextMenuItem onClick={onReverse}>
              {isReversed ? t('timeline.contextMenu.unreverse') : t('timeline.contextMenu.reverse')}
            </ContextMenuItem>
          )}
          <ContextMenuSeparator />
        </>
      )}

      {isVideoItem && isPlayheadInside() && onFreezeFrame && (
        <>
          <ContextMenuItem onClick={onFreezeFrame}>
            {t('timeline.contextMenu.insertFreezeFrame')}
            <ContextMenuShortcut>{formatHotkeyBinding(hotkeys.FREEZE_FRAME)}</ContextMenuShortcut>
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}

      {canRemoveSilence && onRemoveSilence && (
        <>
          <ContextMenuItem onClick={onRemoveSilence}>
            {t('timeline.contextMenu.removeSilence')}
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}

      {canMarkBeats && onMarkBeats && (
        <>
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              {t('timeline.contextMenu.markBeats', { defaultValue: 'Mark Beats' })}
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="min-w-44">
              <ContextMenuItem onClick={() => onMarkBeats('beats')}>
                {t('timeline.contextMenu.markBeatsAll', { defaultValue: 'All Beats' })}
              </ContextMenuItem>
              <ContextMenuItem onClick={() => onMarkBeats('strong')}>
                {t('timeline.contextMenu.markBeatsStrong', { defaultValue: 'Strong Beats' })}
              </ContextMenuItem>
              <ContextMenuItem onClick={() => onMarkBeats('bars')}>
                {t('timeline.contextMenu.markBeatsBars', { defaultValue: 'Bars Only' })}
              </ContextMenuItem>
            </ContextMenuSubContent>
          </ContextMenuSub>
          <ContextMenuSeparator />
        </>
      )}
      {canSplitAtSceneCuts && onSplitAtSceneCuts && (
        <>
          <ContextMenuItem onClick={onSplitAtSceneCuts}>
            {t('timeline.contextMenu.detectScenesAndSplit')}
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}

      {canRemoveFillers && onRemoveFillers && (
        <>
          <ContextMenuItem onClick={onRemoveFillers} disabled={isRemovingFillers}>
            {isRemovingFillers
              ? t('timeline.contextMenu.detectingFillers')
              : t('timeline.contextMenu.removeFillerWords')}
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}

      {isTextItem && onGenerateAudioFromText && (
        <>
          <ContextMenuItem onClick={onGenerateAudioFromText}>
            {t('timeline.contextMenu.generateAudioFromText')}
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}
    </>
  )
}

function ClipProxyActions({
  t,
  mediaId,
}: {
  t: ReturnType<typeof useTranslation>['t']
  mediaId: string
}) {
  const media = useMediaLibraryStore((s) => s.mediaById[mediaId])
  const proxyStatus = useMediaLibraryStore((s) => s.proxyStatus.get(mediaId))
  const proxyProgress = useMediaLibraryStore((s) => s.proxyProgress.get(mediaId))

  if (!media || !proxyService.canGenerateProxy(media.mimeType)) {
    return null
  }

  const sharedProxyKey = getSharedProxyKey(media)

  const handleGenerate = () => {
    try {
      proxyService.setProxyKey(media.id, sharedProxyKey)
      proxyService.generateProxy(
        media.id,
        media.storageType === 'opfs' && media.opfsPath
          ? { kind: 'opfs', path: media.opfsPath, mimeType: media.mimeType }
          : async () => {
              const { mediaLibraryService } = await importMediaLibraryService()
              return mediaLibraryService.getMediaFile(media.id)
            },
        media.width,
        media.height,
        sharedProxyKey,
        {
          priority: 'user',
          onSettled: (status) => {
            useMediaLibraryStore.getState().showNotification({
              type: status === 'ready' ? 'success' : 'error',
              message:
                status === 'ready'
                  ? i18n.t('media.card.proxyReadyFor', {
                      name: media.fileName,
                      defaultValue: 'Proxy ready for "{{name}}".',
                    })
                  : i18n.t('media.card.proxyFailedFor', {
                      name: media.fileName,
                      defaultValue: 'Proxy generation failed for "{{name}}".',
                    }),
            })
          },
        },
      )
    } catch {
      useMediaLibraryStore.getState().setProxyStatus(media.id, 'error')
    }
  }

  const handleCancel = () => {
    proxyService.cancelProxy(media.id, sharedProxyKey)
  }

  const handleDelete = () => {
    void (async () => {
      try {
        await proxyService.deleteProxy(media.id, sharedProxyKey)
        const store = useMediaLibraryStore.getState()
        for (const other of store.mediaItems) {
          if (other.mimeType.startsWith('video/') && getSharedProxyKey(other) === sharedProxyKey) {
            store.clearProxyStatus(other.id)
            proxyService.clearProxyKey(other.id)
          }
        }
      } catch {
        const store = useMediaLibraryStore.getState()
        for (const other of store.mediaItems) {
          if (other.mimeType.startsWith('video/') && getSharedProxyKey(other) === sharedProxyKey) {
            store.setProxyStatus(other.id, 'error')
          }
        }
      }
    })()
  }

  return (
    <>
      {proxyStatus === 'generating' ? (
        <ContextMenuItem onClick={handleCancel}>
          {`${t('media.card.cancelProxy', { defaultValue: 'Cancel Proxy' })} (${proxyProgress ?? 0}%)`}
        </ContextMenuItem>
      ) : proxyStatus === 'ready' ? (
        <ContextMenuItem
          onClick={handleDelete}
          className="text-destructive focus:text-destructive"
        >
          {t('media.card.deleteProxy')}
        </ContextMenuItem>
      ) : (
        <ContextMenuItem onClick={handleGenerate}>
          {t('media.card.generateProxy')}
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}

function CaptionActions({
  t,
  canManageCaptions,
  hasCaptions,
  isGeneratingCaptions,
  canExtractEmbeddedSubtitles,
  canConsolidateCaptionsToSegment,
  onGenerateCaptions,
  onExtractEmbeddedSubtitles,
  onConsolidateCaptionsToSegment,
}: CaptionActionsProps) {
  const captionActionLabel = hasCaptions
    ? t('timeline.contextMenu.regenerateCaptions')
    : t('timeline.contextMenu.generateCaptions')

  return (
    <>
      {canManageCaptions && onGenerateCaptions && (
        <>
          {isGeneratingCaptions ? (
            <ContextMenuItem disabled>{t('timeline.contextMenu.updatingCaptions')}</ContextMenuItem>
          ) : (
            <ContextMenuItem onClick={onGenerateCaptions}>{captionActionLabel}</ContextMenuItem>
          )}
          <ContextMenuSeparator />
        </>
      )}

      {canExtractEmbeddedSubtitles && onExtractEmbeddedSubtitles && (
        <>
          <ContextMenuItem onClick={onExtractEmbeddedSubtitles}>
            {t('timeline.contextMenu.extractEmbeddedSubtitles')}
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}

      {canConsolidateCaptionsToSegment && onConsolidateCaptionsToSegment && (
        <>
          <ContextMenuItem onClick={onConsolidateCaptionsToSegment}>
            {t('timeline.contextMenu.consolidateCaptionsToSegment')}
          </ContextMenuItem>
          <ContextMenuSeparator />
        </>
      )}
    </>
  )
}

function CompositionActions({
  t,
  isCompositionItem,
  isMotionCompositionItem,
  canOpenInMotion,
  canCreatePreComp,
  onOpenInMotion,
  onEnterComposition,
  onDissolveComposition,
  onCreatePreComp,
}: CompositionActionsProps) {
  const hasCompositionActions =
    (isCompositionItem && (onEnterComposition || onDissolveComposition)) ||
    (canOpenInMotion && onOpenInMotion) ||
    (canCreatePreComp && onCreatePreComp)

  if (!hasCompositionActions) return null

  return (
    <>
      {isCompositionItem && onEnterComposition && (
        <ContextMenuItem onClick={onEnterComposition}>
          {isMotionCompositionItem
            ? t('timeline.contextMenu.openInMotion')
            : t('timeline.contextMenu.openCompoundClip')}
        </ContextMenuItem>
      )}
      {isCompositionItem && onDissolveComposition && (
        <ContextMenuItem onClick={onDissolveComposition}>
          {t('timeline.contextMenu.dissolveCompoundClip')}
        </ContextMenuItem>
      )}
      {canOpenInMotion && onOpenInMotion && (
        <ContextMenuItem onClick={onOpenInMotion}>
          {t('timeline.contextMenu.openInMotion')}
        </ContextMenuItem>
      )}
      {canCreatePreComp && onCreatePreComp && (
        <ContextMenuItem onClick={onCreatePreComp}>
          {t('timeline.contextMenu.createCompoundClip')}
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
    </>
  )
}

function DestructiveActions({ t, hotkeys, isSelected, onRippleDelete, onDelete }: DestructiveActionsProps) {
  return (
    <>
      <ContextMenuItem
        onClick={onRippleDelete}
        disabled={!isSelected}
        className="text-destructive focus:text-destructive"
      >
        {t('timeline.contextMenu.rippleDelete')}
        <ContextMenuShortcut>{formatHotkeyBinding(hotkeys.RIPPLE_DELETE)}</ContextMenuShortcut>
      </ContextMenuItem>
      <ContextMenuItem
        onClick={onDelete}
        disabled={!isSelected}
        className="text-destructive focus:text-destructive"
      >
        {t('common.delete')}
        <ContextMenuShortcut>{formatHotkeyBinding(hotkeys.DELETE_SELECTED)}</ContextMenuShortcut>
      </ContextMenuItem>
    </>
  )
}
