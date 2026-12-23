import { memo } from 'react'
import { useTimelineSettingsStore } from '@/features/editor/deps/timeline-store'
import { useAutoSave } from '../hooks/use-auto-save'
import { useStorePendingDrafts } from '../hooks/use-store-pending-drafts'
import { useExternalProjectSyncStore } from '../services/external-project-sync'

/** Keeps the work of the open project in every workspace: what is being typed, and the file. */
export const AutoSaveController = memo(function AutoSaveController({
  projectId,
  onSave,
}: {
  projectId: string
  onSave: () => Promise<void>
}) {
  const isDirty = useTimelineSettingsStore((s) => s.isDirty)
  const hasExternalConflict = useExternalProjectSyncStore(
    (s) => s.status === 'conflict' && s.projectId === projectId,
  )
  useStorePendingDrafts()
  useAutoSave({ isDirty, onSave, enabled: !hasExternalConflict })
  return null
})
