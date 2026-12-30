import { useTranslation } from 'react-i18next'
import { memo, useState } from 'react'
import { Film, MoreVertical, Plus, X } from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import { InlineNameField } from '@/shared/ui/property-controls'
import { useAfterMenu } from '@/shared/ui/use-after-menu'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { useSequencesStore } from '../stores/sequences-store'
import { useCompositionsStore } from '../stores/compositions-store'
import {
  useCompositionNavigationStore,
  getActiveTabId,
} from '../stores/composition-navigation-store'
import {
  closeSequenceTab,
  createSequence,
  deleteCompoundClips,
  renameCompoundClip,
} from '../stores/actions/composition-actions'

export const SequenceTabs = memo(function SequenceTabs() {
  const { t } = useTranslation()
  const topLevelSequenceIds = useSequencesStore((s) => s.topLevelSequenceIds)
  const compositionById = useCompositionsStore((s) => s.compositionById)
  const breadcrumbs = useCompositionNavigationStore((s) => s.breadcrumbs)
  const switchToSequence = useCompositionNavigationStore((s) => s.switchToSequence)
  const activeTabId = getActiveTabId(breadcrumbs)

  const [editingId, setEditingId] = useState<string | null>(null)
  const { afterMenu, onCloseAutoFocus } = useAfterMenu()
  const [deleteTarget, setDeleteTarget] = useState<{ id: string; name: string } | null>(null)

  const tabs = topLevelSequenceIds
    .map((id) => compositionById[id])
    .filter((comp): comp is NonNullable<typeof comp> => Boolean(comp))

  const isMainActive = activeTabId === null

  return (
    <div className="flex items-center gap-1 px-2 py-1 border-b border-border bg-background/60 backdrop-blur-sm text-xs overflow-x-auto">
      <button
        type="button"
        onClick={() => switchToSequence(null)}
        className={cn(
          'flex items-center gap-1.5 rounded-md px-2.5 py-1 whitespace-nowrap transition-colors cursor-pointer',
          isMainActive
            ? 'bg-accent text-foreground font-medium'
            : 'text-muted-foreground hover:text-foreground hover:bg-accent/50',
        )}
      >
        <Film className="h-3 w-3" />
        {t('timeline.sequenceTabs.main')}
      </button>

      {tabs.map((comp) => {
        const isActive = activeTabId === comp.id
        const isEditing = editingId === comp.id
        return (
          <div
            key={comp.id}
            className={cn(
              'group flex items-center gap-1 rounded-md pl-2.5 pr-1 py-1 whitespace-nowrap transition-colors',
              isActive
                ? 'bg-accent text-foreground font-medium'
                : 'text-muted-foreground hover:text-foreground hover:bg-accent/50',
            )}
          >
            {isEditing ? (
              <InlineNameField
                name={comp.name}
                onRename={(name) => renameCompoundClip(comp.id, name)}
                onClose={() => setEditingId(null)}
                className="w-24 bg-transparent outline-none border-b border-border"
              />
            ) : (
              <button
                type="button"
                onClick={() => switchToSequence(comp.id)}
                onDoubleClick={() => setEditingId(comp.id)}
                className="cursor-pointer max-w-[10rem] truncate"
                title={comp.name}
              >
                {comp.name}
              </button>
            )}

            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button
                  type="button"
                  aria-label={t('timeline.sequenceTabs.options')}
                  className="opacity-0 group-hover:opacity-100 data-[state=open]:opacity-100 rounded p-0.5 hover:bg-accent transition-opacity cursor-pointer"
                >
                  <MoreVertical className="h-3 w-3" />
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent
                align="start"
                className="text-xs"
                onCloseAutoFocus={onCloseAutoFocus}
              >
                <DropdownMenuItem onSelect={() => afterMenu(() => setEditingId(comp.id))}>
                  {t('timeline.sequenceTabs.rename')}
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => closeSequenceTab(comp.id)}>
                  {t('timeline.sequenceTabs.close')}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  className="text-destructive focus:text-destructive"
                  onSelect={() => setDeleteTarget({ id: comp.id, name: comp.name })}
                >
                  {t('timeline.sequenceTabs.delete')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>

            <button
              type="button"
              aria-label={t('timeline.sequenceTabs.close')}
              onClick={() => closeSequenceTab(comp.id)}
              className="opacity-0 group-hover:opacity-100 rounded p-0.5 hover:bg-accent transition-opacity cursor-pointer"
            >
              <X className="h-3 w-3" />
            </button>
          </div>
        )
      })}

      <button
        type="button"
        aria-label={t('timeline.sequenceTabs.new')}
        title={t('timeline.sequenceTabs.new')}
        onClick={() => createSequence()}
        className="ml-0.5 flex items-center rounded-md p-1 text-muted-foreground hover:text-foreground hover:bg-accent/50 transition-colors cursor-pointer"
      >
        <Plus className="h-3.5 w-3.5" />
      </button>

      <AlertDialog open={deleteTarget !== null} onOpenChange={(o) => !o && setDeleteTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('timeline.sequenceTabs.delete')}</AlertDialogTitle>
            <AlertDialogDescription>
              {t('timeline.sequenceTabs.confirm', { name: deleteTarget?.name })}{' '}
              {t('timeline.sequenceTabs.removedClips')}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
              onClick={() => {
                if (deleteTarget) deleteCompoundClips([deleteTarget.id])
                setDeleteTarget(null)
              }}
            >
              {t('common.delete')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
})
