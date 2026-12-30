import { resolveMediaFilePath } from '@/shared/projects/media-map'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { Fragment, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  FileText,
  FolderOpen,
  Loader2,
  Maximize2,
  Pencil,
  RefreshCw,
  ScanSearch,
  Scissors,
  Trash2,
  Wind,
  X,
  Zap,
} from 'lucide-react'
import {
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
} from '@/components/ui/context-menu'
import { i18n } from '@/i18n'
import { InlineNameField } from '@/shared/ui/property-controls'
import type { MediaMetadata } from '@/types/storage'
import {
  SUPPORTED_INTERPOLATION_FACTORS,
  type InterpolationFactor,
} from '@/infrastructure/interpolation'
import { UPSCALE_VARIANTS, type UpscaleVariant } from '@/infrastructure/upscale'
import { updateMedia } from '@/features/media-library/deps/storage'
import { mediaSourceByFileName } from '@/infrastructure/storage/workspace-fs/paths'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { getMediaDisplayName } from '../utils/media-display-name'

export async function renameMediaItem(mediaId: string, nextName: string): Promise<boolean> {
  const store = useMediaLibraryStore.getState()
  const existing = store.mediaById[mediaId]
  if (!existing) return false

  const trimmed = nextName.trim()
  const nextDisplayName = !trimmed || trimmed === existing.fileName ? undefined : trimmed
  if ((existing.displayName ?? undefined) === nextDisplayName) return true

  const updatedAt = Date.now()
  try {
    await updateMedia(mediaId, { displayName: nextDisplayName, updatedAt })
  } catch {
    toast.error(
      i18n.t('media.card.renameFailed', { defaultValue: 'Could not save the new name' }),
    )
    return false
  }

  useMediaLibraryStore.setState((state) => {
    const nextItems = state.mediaItems.map((item) => {
      if (item.id !== mediaId) return item
      const copy: MediaMetadata = { ...item, updatedAt }
      if (nextDisplayName === undefined) {
        delete copy.displayName
      } else {
        copy.displayName = nextDisplayName
      }
      return copy
    })
    return { mediaItems: nextItems }
  })
  return true
}

export async function resolveMediaRevealPath(media: MediaMetadata): Promise<string | null> {
  if (media.filePath && media.filePath.trim().length > 0) {
    return media.filePath
  }
  if (media.storageType === 'workspace' && media.fileName) {
    const workspace = typeof window !== 'undefined' ? window.editorHost?.workspace : undefined
    if (workspace) {
      try {
        return await workspace.resolvePath(mediaSourceByFileName(media.id, media.fileName).join('/'))
      } catch {
        return null
      }
    }
  }
  return null
}

export async function revealMediaInFolder(media: MediaMetadata): Promise<boolean> {
  const showItemInFolder =
    typeof window !== 'undefined' ? window.editorHost?.files?.showItemInFolder : undefined
  if (!showItemInFolder) {
    toast.error(i18n.t('media.card.fileMissingOnDisk'))
    return false
  }
  const absPath = await resolveMediaRevealPath(media)
  if (!absPath) {
    toast.error(i18n.t('media.card.fileMissingOnDisk'))
    return false
  }
  try {
    const res = await showItemInFolder(absPath)
    if (!res.ok) {
      toast.error(i18n.t('media.card.fileMissingOnDisk'))
      return false
    }
    return true
  } catch {
    toast.error(i18n.t('media.card.fileMissingOnDisk'))
    return false
  }
}

type Translate = ReturnType<typeof useTranslation>['t']

export function SeparatedMenuGroups({ groups }: { groups: ReactNode[] }) {
  return (
    <>
      {groups.map((group, index) => (
        <Fragment key={index}>
          {index > 0 && <ContextMenuSeparator />}
          {group}
        </Fragment>
      ))}
    </>
  )
}

export function MediaFileActions({
  onRename,
  onShowInFolder,
  canShowInFolder,
}: {
  onRename: () => void
  onShowInFolder: () => void
  canShowInFolder: boolean
}) {
  const { t } = useTranslation()
  return (
    <>
      <ContextMenuItem
        data-testid="media-card-rename"
        onClick={(event) => {
          event.stopPropagation()
          onRename()
        }}
      >
        <Pencil className="w-3 h-3 mr-2" />
        {t('media.card.rename')}
      </ContextMenuItem>
      {canShowInFolder && (
        <ContextMenuItem
          data-testid="media-card-show-in-folder"
          onClick={(event) => {
            event.stopPropagation()
            onShowInFolder()
          }}
        >
          <FolderOpen className="w-3 h-3 mr-2" />
          {t('media.card.showInFolder')}
        </ContextMenuItem>
      )}
    </>
  )
}

export function BrokenMediaActions({ t, onRelink }: { t: Translate; onRelink?: () => void }) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuFile')}</ContextMenuLabel>
      <ContextMenuItem
        onClick={(event) => {
          event.stopPropagation()
          onRelink?.()
        }}
        className="text-primary focus:text-primary"
      >
        <RefreshCw className="w-3 h-3 mr-2" />
        {t('media.card.relinkFile')}
      </ContextMenuItem>
    </>
  )
}

export function SubclipActions({
  t,
  canCreateSubclip,
  onCreateSubclip,
}: {
  t: Translate
  canCreateSubclip: boolean
  onCreateSubclip: () => void
}) {
  return (
    <div
      title={
        canCreateSubclip
          ? undefined
          : t('media.card.createSubclipDisabled', {
              defaultValue: 'Mark an in or out point in the source monitor first',
            })
      }
    >
      <ContextMenuItem disabled={!canCreateSubclip} onClick={onCreateSubclip}>
        <Scissors className="w-3 h-3 mr-2" />
        {t('media.card.createSubclip', { defaultValue: 'Create subclip' })}
      </ContextMenuItem>
    </div>
  )
}

export function InterpolationActions({
  t,
  isInterpolating,
  onInterpolate,
  onCancelInterpolation,
}: {
  t: Translate
  isInterpolating: boolean
  onInterpolate: (factor: InterpolationFactor) => void
  onCancelInterpolation: () => void
}) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuInterpolation')}</ContextMenuLabel>
      {isInterpolating ? (
        <ContextMenuItem
          onClick={(event) => {
            event.stopPropagation()
            onCancelInterpolation()
          }}
          className="text-destructive focus:text-destructive"
        >
          <X className="w-3 h-3 mr-2" />
          {t('media.card.cancelInterpolation')}
        </ContextMenuItem>
      ) : (
        <ContextMenuSub>
          <ContextMenuSubTrigger>
            <Wind className="w-3 h-3 mr-2" />
            {t('media.card.interpolateFrames')}
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            {SUPPORTED_INTERPOLATION_FACTORS.map((factor) => (
              <ContextMenuItem
                key={factor}
                onClick={(event) => {
                  event.stopPropagation()
                  onInterpolate(factor)
                }}
              >
                {t('media.card.interpolateFactor', { factor })}
              </ContextMenuItem>
            ))}
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}
    </>
  )
}

export function UpscaleActions({
  t,
  isUpscaling,
  onUpscale,
  onCancelUpscale,
}: {
  t: Translate
  isUpscaling: boolean
  onUpscale: (variant: UpscaleVariant) => void
  onCancelUpscale: () => void
}) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuUpscale')}</ContextMenuLabel>
      {isUpscaling ? (
        <ContextMenuItem
          onClick={(event) => {
            event.stopPropagation()
            onCancelUpscale()
          }}
          className="text-destructive focus:text-destructive"
        >
          <X className="w-3 h-3 mr-2" />
          {t('media.card.cancelUpscale')}
        </ContextMenuItem>
      ) : (
        <ContextMenuSub>
          <ContextMenuSubTrigger>
            <Maximize2 className="w-3 h-3 mr-2" />
            {t('media.card.upscaleVideo')}
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            {UPSCALE_VARIANTS.map((variant) => (
              <ContextMenuItem
                key={variant}
                onClick={(event) => {
                  event.stopPropagation()
                  onUpscale(variant)
                }}
              >
                {t(`media.card.upscaleVariant.${variant}`)}
              </ContextMenuItem>
            ))}
          </ContextMenuSubContent>
        </ContextMenuSub>
      )}
    </>
  )
}

export function ProxyActions({
  t,
  canShowGenerateProxy,
  hasProxy,
  onGenerateProxy,
  onDeleteProxy,
}: {
  t: Translate
  canShowGenerateProxy: boolean
  hasProxy: boolean
  onGenerateProxy: (event: React.MouseEvent) => void | Promise<void>
  onDeleteProxy: (event: React.MouseEvent) => Promise<void>
}) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuProxy')}</ContextMenuLabel>
      {canShowGenerateProxy && (
        <ContextMenuItem onClick={onGenerateProxy}>
          <Zap className="w-3 h-3 mr-2" />
          {t('media.card.generateProxy')}
        </ContextMenuItem>
      )}
      {hasProxy && (
        <ContextMenuItem
          onClick={onDeleteProxy}
          className="text-destructive focus:text-destructive"
        >
          <Trash2 className="w-3 h-3 mr-2" />
          {t('media.card.deleteProxy')}
        </ContextMenuItem>
      )}
    </>
  )
}

export function TranscriptActions({
  t,
  canShowGenerateTranscript,
  canShowDeleteTranscript,
  hasTranscript,
  onGenerateTranscript,
  onDeleteTranscript,
}: {
  t: Translate
  canShowGenerateTranscript: boolean
  canShowDeleteTranscript: boolean
  hasTranscript: boolean
  onGenerateTranscript: (event: React.MouseEvent) => void | Promise<void>
  onDeleteTranscript: (event: React.MouseEvent) => Promise<void>
}) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuTranscript')}</ContextMenuLabel>
      {canShowGenerateTranscript && (
        <ContextMenuItem data-testid="media-transcribe-action" onClick={onGenerateTranscript}>
          <FileText className="w-3 h-3 mr-2" />
          {hasTranscript ? t('media.card.refreshTranscript') : t('media.card.generateTranscript')}
        </ContextMenuItem>
      )}
      {canShowDeleteTranscript && (
        <ContextMenuItem
          onClick={onDeleteTranscript}
          className="text-destructive focus:text-destructive"
        >
          <Trash2 className="w-3 h-3 mr-2" />
          {t('media.card.deleteTranscript')}
        </ContextMenuItem>
      )}
    </>
  )
}

export function EmbeddedSubtitleActions({
  t,
  isExtractingEmbeddedSubtitles,
  onExtractEmbeddedSubtitles,
}: {
  t: Translate
  isExtractingEmbeddedSubtitles: boolean
  onExtractEmbeddedSubtitles: (event: React.MouseEvent) => void | Promise<void>
}) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuCaptions')}</ContextMenuLabel>
      <ContextMenuItem
        onClick={onExtractEmbeddedSubtitles}
        disabled={isExtractingEmbeddedSubtitles}
      >
        {isExtractingEmbeddedSubtitles ? (
          <Loader2 className="w-3 h-3 mr-2 animate-spin" />
        ) : (
          <FileText className="w-3 h-3 mr-2" />
        )}
        {t('media.card.extractEmbeddedSubtitles')}
      </ContextMenuItem>
    </>
  )
}

export function AiActions({
  t,
  onAnalyzeWithAI,
}: {
  t: Translate
  onAnalyzeWithAI: (event: React.MouseEvent) => void
}) {
  return (
    <>
      <ContextMenuLabel>{t('media.card.menuAi')}</ContextMenuLabel>
      <ContextMenuItem onClick={onAnalyzeWithAI}>
        <ScanSearch className="w-3 h-3 mr-2" />
        {t('media.card.analyzeWithAI')}
      </ContextMenuItem>
    </>
  )
}

export function DeleteMediaAction({
  t,
  onDelete,
}: {
  t: Translate
  onDelete: (event: React.MouseEvent) => void
}) {
  return (
    <ContextMenuItem onClick={onDelete} className="text-destructive focus:text-destructive">
      <Trash2 className="w-3 h-3 mr-2" />
      {t('common.delete')}
    </ContextMenuItem>
  )
}

export function MediaCardTitle({
  media,
  isRenaming,
  onCloseRename,
  className,
}: {
  media: MediaMetadata
  isRenaming: boolean
  onCloseRename: () => void
  className: string
}) {
  const { t } = useTranslation()
  const displayName = getMediaDisplayName(media)

  if (isRenaming) {
    return (
      <InlineNameField
        name={displayName}
        onRename={(next) => {
          void renameMediaItem(media.id, next)
        }}
        onClose={onCloseRename}
        aria-label={t('media.card.renameInput')}
        data-testid="media-card-rename-input"
        className="h-5 w-full min-w-0 rounded border border-primary bg-background px-1 text-[11px] text-foreground outline-none"
      />
    )
  }

  const location = media.codec !== 'importing...' && resolveMediaFilePath(media, getWorkspaceRoot())
  const status = media.storageType === 'workspace'
    ? t('media.importFeedback.copied')
    : t('media.importFeedback.linked')
  return (
    <div className="@container min-w-0 flex-1">
      <h3 className={className} title={displayName}>{displayName}</h3>
      {location && (
        <div
          className="truncate text-[10px] leading-3 text-muted-foreground"
          title={location}
          data-testid="media-card-location"
        >
          {status}<span className="hidden @min-[150px]:inline"> · {location}</span>
        </div>
      )}
    </div>
  )
}
