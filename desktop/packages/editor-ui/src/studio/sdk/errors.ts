/**
 * Structured error helpers for internal studio actions (`beats`, `smooth-edit`, `stabilization`).
 */

import type { EntityKind, EntityRef, StudioErrorCode, StudioErrorJson } from './types'

interface StudioErrorOptions {
  code: StudioErrorCode
  message: string
  argument?: string
  valid?: readonly string[]
  entity?: EntityRef
  hint?: string
}

interface StudioErrorInput extends Omit<StudioErrorOptions, 'message'> {
  method?: string
  message: string
}

interface ArgumentErrorOptions {
  method: string
  argument: string
  expectation: string
  value?: unknown
  valid?: readonly string[]
  validSource?: string
  hint?: string
}

const MAX_LISTED_VALUES = 10

export class StudioError extends Error {
  readonly code: StudioErrorCode
  readonly argument?: string
  readonly valid?: readonly string[]
  readonly entity?: EntityRef
  readonly hint?: string

  constructor(options: StudioErrorOptions) {
    super(options.message)
    this.name = 'StudioError'
    this.code = options.code
    this.argument = options.argument
    this.valid = options.valid
    this.entity = options.entity
    this.hint = options.hint
  }

  toJSON(): StudioErrorJson {
    return {
      name: 'StudioError',
      code: this.code,
      message: this.message,
      ...(this.argument !== undefined && { argument: this.argument }),
      ...(this.valid !== undefined && { valid: this.valid }),
      ...(this.entity !== undefined && { entity: this.entity }),
      ...(this.hint !== undefined && { hint: this.hint }),
    }
  }
}

function formatValue(value: unknown): string {
  if (typeof value === 'string') return JSON.stringify(value)
  if (value === undefined) return 'undefined'
  const json = JSON.stringify(value)
  return json === undefined ? String(value) : json
}

function formatValidValues(valid: readonly string[], source?: string): string {
  const listed = valid
    .slice(0, MAX_LISTED_VALUES)
    .map((value) => JSON.stringify(value))
    .join(', ')
  const remaining = valid.length - MAX_LISTED_VALUES
  if (remaining <= 0) return listed
  return `${listed}, … and ${remaining} more${source ? ` (${source})` : ''}`
}

function argumentMessage(options: ArgumentErrorOptions): string {
  const prefix = options.method ? `${options.method}: ` : ''
  const got = `(got ${formatValue(options.value)})`
  const valid =
    options.valid && options.valid.length > 0
      ? `; valid: ${formatValidValues(options.valid, options.validSource)}`
      : ''
  const argument = JSON.stringify(options.argument)
  return `${prefix}${argument} must be ${options.expectation} ${got}${valid}`
}

export function studioError(input: StudioErrorInput): StudioError {
  return new StudioError({
    code: input.code,
    message: input.method ? `${input.method}: ${input.message}` : input.message,
    argument: input.argument,
    valid: input.valid,
    entity: input.entity,
    hint: input.hint,
  })
}

export function notFoundError(
  options: Omit<ArgumentErrorOptions, 'value'> & { kind: EntityKind; id: string },
): StudioError {
  return new StudioError({
    code: 'NOT_FOUND',
    message: argumentMessage({ ...options, value: options.id }),
    argument: options.argument,
    valid: options.valid,
    entity: { kind: options.kind, id: options.id },
    hint: options.hint,
  })
}

export function invalidArgumentError(options: ArgumentErrorOptions): StudioError {
  return new StudioError({
    code: 'INVALID_ARGUMENT',
    message: argumentMessage(options),
    argument: options.argument,
    valid: options.valid,
    hint: options.hint,
  })
}
