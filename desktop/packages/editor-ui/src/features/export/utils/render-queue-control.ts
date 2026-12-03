const controllers = new Map<string, AbortController>()

export function registerJobController(jobId: string, controller: AbortController): void {
  controllers.set(jobId, controller)
}

export function unregisterJobController(jobId: string): void {
  controllers.delete(jobId)
}

export function abortJob(jobId: string): void {
  controllers.get(jobId)?.abort()
}
