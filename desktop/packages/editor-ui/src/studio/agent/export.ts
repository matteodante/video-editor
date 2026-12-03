import type { ExportJobJson, ExportRequest } from './protocol'
import type { ExportJobInfo, ExportStartInput, Studio } from '../sdk/types'
import {
  StudioError,
  formatValidValues,
  formatValue,
  invalidArgumentError,
  studioError,
} from '../sdk/errors'

const MAX_WAIT_MS = 240_000

interface AgentExportBridge {
  export(request: ExportRequest): Promise<ExportJobJson>
}

type AgentGlobal = typeof globalThis & {
  studioAgent?: Partial<AgentExportBridge>
}

type StudioGlobal = typeof globalThis & { studio?: Studio }

function currentProjectId(studio: Studio): string | undefined {
  return studio.project.current()?.id
}

function runningJobFor(studio: Studio, projectId: string): ExportJobInfo | undefined {
  return studio.export
    .jobs()
    .find(
      (job) =>
        job.projectId === projectId && (job.status === 'queued' || job.status === 'rendering'),
    )
}

function conflictError(running: ExportJobInfo): StudioError {
  return studioError({
    code: 'CONFLICT',
    method: 'export.start',
    message:
      `job ${formatValue(running.id)} is already ${running.status} for this project ` +
      `(${Math.round(running.progress)}%); one export runs at a time`,
    hint: 'export({ jobId }) reports it; export({ jobId, cancel: true }) stops it before starting another.',
  })
}

function requireJob(studio: Studio, jobId: string): ExportJobInfo {
  const job = studio.export.status(jobId)
  if (job) return job
  const valid = studio.export.jobs().map((candidate) => candidate.id)
  throw studioError({
    code: 'NOT_FOUND',
    method: 'export',
    argument: 'jobId',
    valid,
    message: `"jobId" must be an existing export job id (got ${formatValue(jobId)})${
      valid.length > 0 ? `; valid: ${formatValidValues(valid)}` : '; the queue is empty'
    }`,
    hint: 'studio.export.jobs() lists the queue.',
  })
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function invalid(
  argument: string,
  expectation: string,
  value: unknown,
  hint?: string,
): StudioError {
  return invalidArgumentError({
    method: 'export',
    argument,
    expectation,
    value,
    ...(hint !== undefined && { hint }),
  })
}

type ExportCall =
  | {
      form: 'start'
      start: Record<string, unknown>
      waitMs?: number
    }
  | {
      form: 'read'
      jobId: string
      waitMs?: number
    }
  | {
      form: 'cancel'
      jobId: string
      waitMs?: number
    }

interface ExportFields {
  start?: Record<string, unknown>
  jobId?: string
  cancel: boolean
  waitMs?: number
}

function requireWaitMs(value: unknown): number | undefined {
  if (value === undefined) return undefined
  if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= MAX_WAIT_MS) {
    return value
  }
  throw invalid(
    'waitMs',
    `an integer from 0 to ${MAX_WAIT_MS}`,
    value,
    'Without waitMs the call answers as soon as the job is queued or read.',
  )
}

function requireStart(value: unknown): Record<string, unknown> | undefined {
  if (value === undefined) return undefined
  if (!isRecord(value)) throw invalid('start', 'an object of export.start options', value)
  return value
}

function requireJobId(value: unknown): string | undefined {
  if (value === undefined) return undefined
  if (typeof value !== 'string' || value === '') {
    throw invalid('jobId', 'a non-empty job id', value)
  }
  return value
}

function requireCancel(value: unknown): boolean {
  if (value === undefined) return false
  if (typeof value !== 'boolean') throw invalid('cancel', 'a boolean', value)
  return value
}

function requireFields(request: unknown): ExportFields {
  if (!isRecord(request)) {
    throw invalid('request', 'an object with start, jobId or both jobId and cancel', request)
  }
  const start = requireStart(request.start)
  const jobId = requireJobId(request.jobId)
  const cancel = requireCancel(request.cancel)
  const waitMs = requireWaitMs(request.waitMs)
  return {
    ...(start !== undefined && { start }),
    ...(jobId !== undefined && { jobId }),
    cancel,
    ...(waitMs !== undefined && { waitMs }),
  }
}

function requireCall(request: unknown): ExportCall {
  const { start, jobId, cancel, waitMs } = requireFields(request)
  const wait = waitMs === undefined ? {} : { waitMs }
  if (start !== undefined) {
    if (jobId !== undefined) {
      throw invalid(
        'jobId',
        'absent from a call that starts a job',
        jobId,
        'A call starts one job or reads one; use the jobId that start returned.',
      )
    }
    return { form: 'start', start, ...wait }
  }
  if (jobId === undefined) {
    if (cancel) {
      throw invalid(
        'jobId',
        'given when "cancel" is true',
        jobId,
        'Pass the jobId a start returned, then cancel that job.',
      )
    }
    throw studioError({
      code: 'INVALID_ARGUMENT',
      method: 'export',
      message:
        'nothing to do: pass "start" to queue a job, "jobId" to read one, or "jobId" with "cancel": true to stop one',
      hint: 'export({ start: {} }) queues; export({ jobId }) reports; export({ jobId, cancel: true }) stops.',
    })
  }
  return cancel ? { form: 'cancel', jobId, ...wait } : { form: 'read', jobId, ...wait }
}

function requireStartable(studio: Studio): void {
  const projectId = currentProjectId(studio)
  const running = projectId === undefined ? undefined : runningJobFor(studio, projectId)
  if (running) throw conflictError(running)
}

async function waitForJob(
  studio: Studio,
  jobId: string,
  waitMs: number | undefined,
): Promise<ExportJobInfo> {
  if (waitMs === undefined) return requireJob(studio, jobId)
  try {
    return await studio.export.wait(jobId, { timeoutMs: waitMs })
  } catch (error) {
    if (error instanceof StudioError && error.code === 'EXPORT_FAILED') {
      return requireJob(studio, jobId)
    }
    throw error
  }
}

export async function exportOnPage(studio: Studio, request: unknown): Promise<ExportJobJson> {
  const call = requireCall(request)
  if (call.form === 'start') {
    requireStartable(studio)
    if (studio.project.current() !== null) await studio.project.save()
    const started = await studio.export.start(call.start as ExportStartInput)
    return call.waitMs === undefined ? started : waitForJob(studio, started.id, call.waitMs)
  }
  if (call.form === 'cancel') {
    requireJob(studio, call.jobId)
    studio.export.cancel(call.jobId)
  }
  return waitForJob(studio, call.jobId, call.waitMs)
}

function pageStudio(): Studio {
  const { studio } = globalThis as StudioGlobal
  if (!studio) {
    throw studioError({
      code: 'UNSUPPORTED',
      method: 'export',
      message: 'the editor SDK is not installed on this page yet',
      hint: 'Wait for the editor to finish loading and call export again.',
    })
  }
  return studio
}

export function installAgentExport(): void {
  const page = globalThis as AgentGlobal
  page.studioAgent = {
    ...page.studioAgent,
    export: (request: ExportRequest) => exportOnPage(pageStudio(), request),
  }
}
