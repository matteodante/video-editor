/**
 * One undo step per SDK call (design §4.4).
 *
 * The helper runs inside `useSessionStore.beginTransaction()` so intermediate store
 * mutations never flood Rust `Session` history, then commits ONE entry — only when the
 * structural diff of `changes.ts` is not empty. Nested calls are depth-counted.
 *
 * A callback that throws rolls back via `useSessionStore.rollbackTransaction()`, and nothing
 * is added to history: a failed call leaves the project exactly as it was.
 * The rethrown error is the `StudioError` the callback threw, or an `INTERNAL`
 * one carrying the original message.
 *
 * The commands a call ran are collected from the inner actions inside the transaction,
 * keeping their order when a script mixes its own edits with namespaced calls.
 */

import type { TimelineCommand } from '@/features/timeline/stores/commands/types'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import type { Changes, CommandInfo, TransactionResult } from './types'
import { captureChangeBaseline, diffChangeBaselines, type ChangeBaseline } from './changes'
import { throwIfAgentAborted } from './context'
import { StudioError } from './errors'

/** How many transactions are open; only the outermost one commits. */
let depth = 0

/** Who is told about every outermost transaction that ends (the async scopes). */
const observers = new Set<(changes: Changes) => void>()

/** Whether a callback's value is a promise the call must wait for. */
function isThenable(value: unknown): value is PromiseLike<unknown> {
  return (
    (typeof value === 'object' || typeof value === 'function') &&
    value !== null &&
    typeof (value as { then?: unknown }).then === 'function'
  )
}

/**
 * The changes of a whole async call: the diff from `baseline` to now once
 * `pending` settled, with the commands and undo entries the awaited calls
 * reported after the synchronous part. Never rejects; the caller sees the
 * failure through the value itself.
 */
function followAsyncCall(
  baseline: ChangeBaseline,
  synchronous: Changes,
  pending: PromiseLike<unknown>,
): Promise<Changes> {
  const later: Changes[] = []
  const observer = (changes: Changes): void => {
    later.push(changes)
  }
  observers.add(observer)
  const finish = (): Changes => {
    observers.delete(observer)
    const diff = diffChangeBaselines(baseline, captureChangeBaseline())
    const changed = diff.added.length > 0 || diff.removed.length > 0 || diff.updated.length > 0
    const commands = changed
      ? [...synchronous.commands, ...later.flatMap((changes) => changes.commands)]
      : []
    const undoSteps =
      synchronous.undoSteps + later.reduce((total, changes) => total + changes.undoSteps, 0)
    return { ...diff, commands, undoSteps }
  }
  return Promise.resolve(pending).then(finish, finish)
}

/**
 * A command's payload in the SDK's own terms.
 */
function sdkPayload(command: TimelineCommand): Record<string, unknown> | undefined {
  const payload = command.payload
  if (!payload) return undefined
  if (command.type === 'TRIM_ITEM_END' && typeof payload.trimAmount === 'number') {
    return { ...payload, trimAmount: -payload.trimAmount }
  }
  return payload
}

function toCommandInfos(recorded: readonly TimelineCommand[]): CommandInfo[] {
  return recorded.map((command) => {
    const payload = sdkPayload(command)
    return { type: command.type, ...(payload ? { payload } : {}) }
  })
}

/** The `StudioError` to rethrow: the callback's own, or an `INTERNAL` wrapper. */
function toStudioError(error: unknown, method?: string): StudioError {
  if (error instanceof StudioError) return error
  const message = error instanceof Error ? error.message : String(error)
  if (
    error !== null &&
    typeof error === 'object' &&
    'kind' in error &&
    ((error as { kind?: unknown }).kind === 'engine_refusal' ||
      (error as { kind?: unknown }).kind === 'revision_conflict')
  ) {
    return new StudioError({ code: 'CONFLICT', ...(method ? { method } : {}), message })
  }
  return new StudioError({ code: 'INTERNAL', ...(method ? { method } : {}), message })
}

/**
 * Run an authoritative async Rust `Session` command inside SDK abort checking, change-baseline
 * diffing, observer notification, and typed `StudioError` wrapping.
 */
export async function asyncTransaction<T>(
  label: string,
  method: string,
  fn: () => Promise<T>,
): Promise<TransactionResult<T>> {
  throwIfAgentAborted(label)
  const baseline = captureChangeBaseline()
  const undoBefore = useSessionStore.getState().undoDepth
  try {
    const value = await fn()
    const diff = diffChangeBaselines(baseline, captureChangeBaseline())
    const undoAfter = useSessionStore.getState().undoDepth
    const undoSteps = Math.max(0, undoAfter - undoBefore)
    const changed =
      undoSteps > 0 || diff.added.length > 0 || diff.removed.length > 0 || diff.updated.length > 0
    const commands: CommandInfo[] = changed ? [{ type: label }] : []
    const changes: Changes = { ...diff, commands, undoSteps }
    for (const observer of observers) observer(changes)
    return { value, changes }
  } catch (error) {
    throw toStudioError(error, method)
  }
}

/**
 * Run `fn` as one undo step and return its value and what it changed.
 *
 * `label` becomes the undo entry's command type and follows the SDK's rule
 * `<NAMESPACE>_<METHOD>` in upper snake case (`CLIPS_SPLIT`, `TRACKS_REMOVE`),
 * so it reads well in `studio.history.undoLabel()`. Read-only methods do not
 * call this helper.
 *
 * @internal Used by the namespace implementations; `studio.transaction` calls it.
 * @example transaction('CLIPS_UPDATE', () => updateItem('c1', { volume: -6 }))
 */
export function transaction<T>(label: string, fn: () => T): TransactionResult<T> {
  throwIfAgentAborted(label)
  const sessionStore = useSessionStore.getState()
  const baseline = captureChangeBaseline()
  sessionStore.beginTransaction()
  depth += 1

  try {
    const value = fn()
    const outermost = depth === 1
    const diff = diffChangeBaselines(baseline, captureChangeBaseline())
    const changed = diff.added.length > 0 || diff.removed.length > 0 || diff.updated.length > 0
    let commands: CommandInfo[] = []
    let committed = false
    if (outermost) {
      if (changed) {
        const result = useSessionStore.getState().commitTransaction({ type: label })
        committed = result.committed
        commands = toCommandInfos(result.commands)
      } else {
        useSessionStore.getState().cancelTransaction()
      }
    }
    const changes: Changes = { ...diff, commands, undoSteps: committed ? 1 : 0 }
    depth -= 1
    if (outermost) {
      for (const observer of observers) observer(changes)
    }
    if (outermost && isThenable(value)) {
      return { value, changes, settled: followAsyncCall(baseline, changes, value) }
    }
    return { value, changes }
  } catch (error) {
    depth -= 1
    useSessionStore.getState().rollbackTransaction()
    throw toStudioError(error)
  }
}
