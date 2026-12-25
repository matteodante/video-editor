import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { storePendingDrafts } from '@/shared/ui/property-controls/pending-drafts'
import { formatTimelineCommandLabel } from './commands/labels'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { useSequencesStore } from './sequences-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { notifyRefusedChange, sessionRefusalReason } from './session-refusal'
import { ROOT_HISTORY_CONTEXT, useSessionStore } from './session-store'
import type { SessionHistoryEntry } from './session-store-types'

export interface UndoElsewhereTarget {
  readonly contextKey: string
  readonly compositionId: string | null
  readonly name: string
  readonly label: string
  readonly editSeq: number
}

interface HistoryContextLookup {
  readonly activeContextKey: string
  readonly historyByContext: Record<
    string,
    {
      readonly undoEntries: readonly SessionHistoryEntry[]
      readonly redoEntries: readonly SessionHistoryEntry[]
    }
  >
}

function getMainTimelineName(): string {
  return i18n.t('timeline.breadcrumbs.mainTimeline', { defaultValue: 'Main Timeline' })
}

export function findLatestUndoElsewhere(
  state: HistoryContextLookup,
  compositionById: Record<string, SubComposition | undefined>,
): UndoElsewhereTarget | null {
  let best: (UndoElsewhereTarget & { readonly timestamp: number }) | null = null

  for (const [contextKey, history] of Object.entries(state.historyByContext)) {
    if (contextKey === state.activeContextKey) continue
    if (!history || history.undoEntries.length === 0) continue

    const isRoot = contextKey === ROOT_HISTORY_CONTEXT
    const composition = isRoot ? undefined : compositionById[contextKey]
    if (!isRoot && !composition) continue

    const top = history.undoEntries[history.undoEntries.length - 1]!
    const editSeq = top.editSeq ?? 0
    const timestamp = top.timestamp ?? 0

    if (
      best === null ||
      editSeq > best.editSeq ||
      (editSeq === best.editSeq && timestamp > best.timestamp)
    ) {
      best = {
        contextKey,
        compositionId: isRoot ? null : contextKey,
        name: isRoot ? getMainTimelineName() : composition!.name,
        label: formatTimelineCommandLabel(top.command),
        editSeq,
        timestamp,
      }
    }
  }

  if (!best) return null
  return {
    contextKey: best.contextKey,
    compositionId: best.compositionId,
    name: best.name,
    label: best.label,
    editSeq: best.editSeq,
  }
}

export function getLatestUndoElsewhere(): UndoElsewhereTarget | null {
  const session = useSessionStore.getState()
  const compositionById = useCompositionsStore.getState().compositionById
  return findLatestUndoElsewhere(session, compositionById)
}

export function isNewerChangesElsewhereError(error: unknown): boolean {
  const reason = sessionRefusalReason(error).toLowerCase()
  return reason.includes('another timeline has newer changes')
}

export async function openAndUndoTarget(compositionId: string | null): Promise<void> {
  const nav = useCompositionNavigationStore.getState()
  if (compositionId === null) {
    nav.switchToSequence(null)
  } else {
    const comp = useCompositionsStore.getState().getComposition(compositionId)
    if (!comp) return
    const isTopLevel =
      comp.editorKind === 'composite-2d' ||
      useSequencesStore.getState().topLevelSequenceIds.includes(compositionId)
    if (isTopLevel) {
      nav.switchToSequence(compositionId)
    } else {
      nav.enterComposition(compositionId, comp.name)
    }
  }

  await useSessionStore.getState().undo().catch(notifyRefusedChange)
}

export function notifyUndoElsewhere(target: UndoElsewhereTarget): void {
  toast.info(
    i18n.t('timeline.undoElsewhere.message', {
      name: target.name,
      label: target.label,
      defaultValue: 'Nothing to undo here. The last change was in {{name}}: {{label}}',
    }),
    {
      action: {
        label: i18n.t('timeline.undoElsewhere.openAndUndo', { defaultValue: 'Open and undo' }),
        onClick: () => {
          void openAndUndoTarget(target.compositionId)
        },
      },
    },
  )
}

/**
 * User-triggered undo (Ctrl+Z or toolbar Undo button). Never runs during an active drag/transaction
 * and is never used by `studio.history.undo()`.
 */
export function formatUndoButtonCopy(
  t: (key: string, options?: Record<string, unknown>) => string,
  undoLabel: string | null,
  elsewhere: UndoElsewhereTarget | null,
): { ariaLabel: string; tooltip: string } {
  if (undoLabel) {
    return {
      ariaLabel: t('timeline.header.undoWithLabel', { label: undoLabel }),
      tooltip: t('timeline.header.undoWithLabelTooltip', { label: undoLabel }),
    }
  }
  if (elsewhere) {
    const msg = t('timeline.undoElsewhere.message', {
      name: elsewhere.name,
      label: elsewhere.label,
    })
    return { ariaLabel: msg, tooltip: msg }
  }
  return {
    ariaLabel: t('timeline.header.undo'),
    tooltip: t('timeline.header.undoTooltip'),
  }
}

export async function undoFromUi(): Promise<void> {
  storePendingDrafts()
  const state = useSessionStore.getState()
  if (state.transactionDepth > 0) return

  if (state.undoEntries.length === 0) {
    const elsewhere = getLatestUndoElsewhere()
    if (elsewhere) {
      notifyUndoElsewhere(elsewhere)
    }
    return
  }

  try {
    await state.undo()
  } catch (error) {
    if (isNewerChangesElsewhereError(error)) {
      const elsewhere = getLatestUndoElsewhere()
      if (elsewhere) {
        notifyUndoElsewhere(elsewhere)
        return
      }
    }
    notifyRefusedChange(error)
  }
}
