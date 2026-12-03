export const INTERRUPTED_JOB_ERROR =
  'interrupted: the app or its editor page stopped while this job was rendering (a crash, a reload or a quit), ' +
  'so it wrote no file; start the export again'

interface RestorableJob {
  readonly status: string
  readonly error?: string
}

export function failInterruptedJob<T extends RestorableJob>(job: T): T {
  if (job.status !== 'rendering') return job
  return { ...job, status: 'failed', error: INTERRUPTED_JOB_ERROR }
}
