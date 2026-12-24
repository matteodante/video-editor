import { toast } from 'sonner'
import { stripSessionErrorPrefix } from '@editor/host-bridge'
import { i18n } from '@/i18n'

/** The edits only the engine session applies; without a session they cannot run at all. */
export type SessionEditKind = 'ripple' | 'roll' | 'slip' | 'slide' | 'insert' | 'overwrite'

/**
 * The engine's own sentence from a session call it rejected. Electron wraps a rejected
 * `ipcRenderer.invoke` as `Error invoking remote method '<channel>': Error: <sentence>`, and the
 * engine repeats the sentence as JSON for an agent; the user needs only the sentence.
 */
export function sessionRefusalReason(error: unknown): string {
  const [sentence] = stripSessionErrorPrefix(error).split(' ({"error":')
  return sentence!.replace(/^invalid command: /, '')
}

/** The timeline item a refusal names (`the item \`id\` ...`), when it names one. */
export function refusedItemId(reason: string): string | null {
  return /\bthe (?:item|layer|text) `([^`]+)`/.exec(reason)?.[1] ?? null
}

/**
 * Refuses a session-only edit while the engine refuses the project (`refusal` is its reason, or
 * null when it did not refuse), telling the user why. Returns true when the edit must not run.
 */
export function refuseSessionEdit(kind: SessionEditKind, refusal: string | null): boolean {
  if (refusal === null) return false
  toast.warning(i18n.t(`sessionRefusal.edit.${kind}`, { reason: refusal }))
  return true
}

/** Tells the user a rolling edit has no clip on the other side of the cut. */
export function notifyNoRollingNeighbor(): void {
  toast.warning(i18n.t('timeline.rollingNeedsNeighbor'))
}

/** Tells the user the open session refused a change, which the timeline no longer shows. */
export function notifyRefusedChange(error: unknown): void {
  toast.warning(i18n.t('sessionRefusal.changeRefused', { reason: sessionRefusalReason(error) }))
}
