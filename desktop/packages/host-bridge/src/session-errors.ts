export type SessionErrorKind =
  | 'engine_refusal'
  | 'revision_conflict'
  | 'projection'
  | 'transport_timeout'
  | 'worker_exited'

/**
 * Strips Electron's `Error invoking remote method '<channel>': ` wrapper and leading error class
 * prefixes so user-facing refusal notices show only the engine's sentence.
 */
export function stripSessionErrorPrefix(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error)
  return raw
    .replace(
      /^(?:(?:EngineRefusalError|RevisionConflictError|TransportTimeoutError|WorkerExitedError|ProjectionError|Error):\s*)+/,
      '',
    )
    .replace(/^Error invoking remote method '[^']*':\s*/, '')
    .replace(
      /^(?:(?:EngineRefusalError|RevisionConflictError|TransportTimeoutError|WorkerExitedError|ProjectionError|Error):\s*)+/,
      '',
    )
    .trim()
}

/** The engine session itself rejected the project or command (validation / reader / invariant refusal). */
export class EngineRefusalError extends Error {
  readonly kind = 'engine_refusal' as const

  constructor(message: string, options?: ErrorOptions) {
    super(message, options)
    this.name = 'EngineRefusalError'
  }
}

/** Optimistic concurrency rejection: Rust Session revision advanced past `expected`. */
export class RevisionConflictError extends Error {
  readonly kind = 'revision_conflict' as const
  readonly expected?: number
  readonly actual?: number

  constructor(message: string, options?: ErrorOptions & { expected?: number; actual?: number }) {
    super(message, options)
    this.name = 'RevisionConflictError'
    this.expected = options?.expected
    this.actual = options?.actual
  }
}

/** The engine applied the command, but projecting the canonical JSON into UI stores threw. */
export class ProjectionError extends Error {
  readonly kind = 'projection' as const

  constructor(message: string, options?: ErrorOptions) {
    super(message, options)
    this.name = 'ProjectionError'
  }
}

/** The worker RPC timed out; the engine may still have applied or opened the session. */
export class TransportTimeoutError extends Error {
  readonly kind = 'transport_timeout' as const
  readonly operation?: string
  readonly timeoutMs?: number

  constructor(message: string, options?: ErrorOptions & { operation?: string; timeoutMs?: number }) {
    super(message, options)
    this.name = 'TransportTimeoutError'
    this.operation = options?.operation
    this.timeoutMs = options?.timeoutMs
  }
}

/** The engine worker exited, is not running, or its IPC channel closed while a request was in flight. */
export class WorkerExitedError extends Error {
  readonly kind = 'worker_exited' as const
  readonly exitCode?: number

  constructor(message: string, options?: ErrorOptions & { exitCode?: number }) {
    super(message, options)
    this.name = 'WorkerExitedError'
    this.exitCode = options?.exitCode
  }
}

export type SessionError =
  | EngineRefusalError
  | RevisionConflictError
  | ProjectionError
  | TransportTimeoutError
  | WorkerExitedError

export function isTransportSessionError(
  error: unknown,
): error is TransportTimeoutError | WorkerExitedError {
  return error instanceof TransportTimeoutError || error instanceof WorkerExitedError
}

export function isRevisionConflictError(error: unknown): error is RevisionConflictError {
  return error instanceof RevisionConflictError
}

const REVISION_CONFLICT_RE = /revision conflict:\s*expected\s+(\d+),\s*(?:actual|found)\s+(\d+)/i

/**
 * Classifies an error from a session bridge call (including errors stringified across Electron IPC)
 * into a typed `SessionError` subclass.
 */
export function classifySessionError(error: unknown): SessionError {
  if (
    error instanceof EngineRefusalError ||
    error instanceof RevisionConflictError ||
    error instanceof ProjectionError ||
    error instanceof TransportTimeoutError ||
    error instanceof WorkerExitedError
  ) {
    return error
  }
  const raw = error instanceof Error ? error.message : String(error)
  const afterIpc = raw.replace(/^Error invoking remote method '[^']*':\s*/, '').trim()
  const clean = stripSessionErrorPrefix(error)
  const options: ErrorOptions | undefined = error instanceof Error ? { cause: error } : undefined

  if (/^TransportTimeoutError:\s*/.test(afterIpc) || /engine worker timed out/i.test(afterIpc)) {
    return new TransportTimeoutError(clean, options)
  }
  if (
    /^WorkerExitedError:\s*/.test(afterIpc) ||
    /engine worker exited|engine worker is not running|EngineHost is shutting down|channel closed/i.test(
      afterIpc,
    )
  ) {
    return new WorkerExitedError(clean, options)
  }
  if (/^ProjectionError:\s*/.test(afterIpc)) {
    return new ProjectionError(clean, options)
  }
  const conflictMatch = REVISION_CONFLICT_RE.exec(clean)
  if (/^RevisionConflictError:\s*/.test(afterIpc) || conflictMatch !== null) {
    const expected = conflictMatch ? Number(conflictMatch[1]) : undefined
    const actual = conflictMatch ? Number(conflictMatch[2]) : undefined
    return new RevisionConflictError(clean, { ...options, expected, actual })
  }
  return new EngineRefusalError(clean, options)
}
