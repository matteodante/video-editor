import type { EditorCommand } from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import type {
  CompositionControlDefinition,
  CompositionControlProperty,
  CompositionControlValue,
} from '@/types/composition-controls'
import {
  buildCompositionControlOverrideCommand,
  buildSetCompositionControlsCommand,
  type CompositionControlPromotion,
} from '@/shared/utils/composition-controls'
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { useCompositionsStore } from '../compositions-store'
import { useSessionStore } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { recordUi, submitTyped } from './shared'

export interface AddCompositionControlInput {
  name: string
  targetItemId: string
  property: CompositionControlProperty
}

/**
 * Applies a template command in the session (it re-projects the stores; undo comes with it). The
 * session's refusal reaches the user as a toast; resolves whether the command applied.
 */
async function runTemplateCommand(command: EditorCommand, label: string): Promise<boolean> {
  try {
    await useSessionStore.getState().dispatchCommand(command, { type: label })
    useTimelineSettingsStore.getState().markDirty()
    return true
  } catch (error) {
    toast.error(i18n.t('templates.errors.commandFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
    return false
  }
}

function promotedControls(compositionId: string): CompositionControlDefinition[] {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition || composition.editorKind !== 'composite-2d') return []
  return composition.compositionControls?.controls ?? []
}

/** The current controls as promotions, defaults kept so the session does not read them again. */
function asPromotions(controls: readonly CompositionControlDefinition[]): CompositionControlPromotion[] {
  return controls.map(({ id, name, targetItemId, property, defaultValue }) => ({
    id,
    name,
    targetItemId,
    property,
    defaultValue,
  }))
}

/** Promotes a property of one of the composition's layers; resolves the new control's id. */
export async function addCompositionControl(
  compositionId: string,
  input: AddCompositionControlInput,
): Promise<string | null> {
  const name = input.name.trim()
  const controls = promotedControls(compositionId)
  if (!name) return null
  if (
    controls.some(
      (control) => control.targetItemId === input.targetItemId && control.property === input.property,
    )
  ) {
    return null
  }
  const id = crypto.randomUUID()
  const applied = await runTemplateCommand(
    buildSetCompositionControlsCommand(compositionId, [
      ...asPromotions(controls),
      { id, name, targetItemId: input.targetItemId, property: input.property },
    ]),
    'ADD_COMPOSITION_CONTROL',
  )
  return applied ? id : null
}

export async function renameCompositionControl(
  compositionId: string,
  controlId: string,
  name: string,
): Promise<boolean> {
  const trimmedName = name.trim()
  const controls = promotedControls(compositionId)
  const control = controls.find((candidate) => candidate.id === controlId)
  if (!trimmedName || !control || control.name === trimmedName) return false
  return runTemplateCommand(
    buildSetCompositionControlsCommand(
      compositionId,
      asPromotions(controls).map((candidate) =>
        candidate.id === controlId ? { ...candidate, name: trimmedName } : candidate,
      ),
    ),
    'RENAME_COMPOSITION_CONTROL',
  )
}

export async function removeCompositionControl(
  compositionId: string,
  controlId: string,
): Promise<boolean> {
  const controls = promotedControls(compositionId)
  if (!controls.some((control) => control.id === controlId)) return false
  return runTemplateCommand(
    buildSetCompositionControlsCommand(
      compositionId,
      asPromotions(controls.filter((control) => control.id !== controlId)),
    ),
    'REMOVE_COMPOSITION_CONTROL',
  )
}

/**
 * Imports a Motion Graphics Template package; resolves the template's composition id (renamed by
 * the session when the project already uses it). The session keeps no editor kind or display
 * name, so the imported compositions are marked as motion compositions and the template takes
 * the package's name. The import runs on the root timeline, where the session records its undo.
 */
export async function importTemplatePackage(
  packageJson: string,
  name: string,
): Promise<string | null> {
  // The session keeps an import's undo on the root timeline: run it there so its history entry matches.
  if (useCompositionNavigationStore.getState().activeCompositionId !== null) {
    useCompositionNavigationStore.getState().switchToSequence(null)
  }
  let compositionIds: readonly string[]
  try {
    const delta = await useSessionStore
      .getState()
      .dispatchCommand({ op: 'importTemplatePackage', package_json: packageJson }, { type: 'IMPORT_TEMPLATE_PACKAGE' })
    compositionIds = delta?.affectedItemIds ?? []
  } catch (error) {
    toast.error(i18n.t('templates.errors.importFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
    return null
  }
  const rootId = compositionIds[0]
  if (!rootId) return null
  const displayName = name.trim()
  const applyTemplateNames = () => {
    const store = useCompositionsStore.getState()
    for (const id of compositionIds) {
      if (!store.getComposition(id)) continue
      store.updateComposition(id, {
        editorKind: 'composite-2d',
        ...(id === rootId && displayName ? { name: displayName } : {}),
      })
    }
    useTimelineSettingsStore.getState().markDirty()
  }
  const store = useCompositionsStore.getState()
  const commands: EditorCommand[] = compositionIds
    .filter((id) => Boolean(store.getComposition(id)))
    .map((id) => ({
      op: 'setUiMeta',
      composition_id: id,
      composition_json: JSON.stringify({
        editorKind: 'composite-2d',
        ...(id === rootId && displayName ? { name: displayName } : {}),
      }),
    }))
  if (commands.length > 0 && useSessionStore.getState().sessionOpen) {
    submitTyped('NAME_IMPORTED_TEMPLATE', commands, {
      crossScope: true,
      payload: { compositionId: rootId },
      optimisticApply: applyTemplateNames,
    })
  } else {
    recordUi('NAME_IMPORTED_TEMPLATE', applyTemplateNames, { compositionId: rootId })
  }
  return rootId
}

/**
 * Sets one template control's value on an instance (a composition layer in the open timeline);
 * `null` clears it so the instance shows the template's own value.
 */
export function setCompositionControlOverride(
  itemId: string,
  controlId: string,
  value: CompositionControlValue | null,
): Promise<boolean> {
  return runTemplateCommand(
    buildCompositionControlOverrideCommand({
      scopeCompositionId: useCompositionNavigationStore.getState().activeCompositionId,
      itemId,
      controlId,
      value,
    }),
    value === null ? 'RESET_COMPOSITION_CONTROL_OVERRIDE' : 'SET_COMPOSITION_CONTROL_OVERRIDE',
  )
}
