export type EventData = Record<string, unknown>

export interface WideEvent {
  set(key: string, value: unknown): void
  merge(data: EventData): void
  success(extra?: EventData): void
  failure(error: unknown, extra?: EventData): void
}

export interface Logger {
  debug(message: string, ...args: unknown[]): void
  info(message: string, ...args: unknown[]): void
  warn(message: string, ...args: unknown[]): void
  error(message: string, ...args: unknown[]): void
  event(name: string, data: EventData): void
  startEvent(name: string, operationId?: string): WideEvent
  child(prefix: string): Logger
  setLevel(level: number): void
}

function getDefaultLevel(): number {
  return typeof import.meta !== 'undefined' &&
    typeof import.meta.env !== 'undefined' &&
    import.meta.env.DEV
    ? 0
    : 2
}

function shouldLog(current: number, threshold: number): boolean {
  return current >= threshold
}

function formatMessage(prefix: string, message: string): string {
  return prefix ? `[${prefix}] ${message}` : message
}

function isDev(): boolean {
  return (
    typeof import.meta !== 'undefined' &&
    typeof import.meta.env !== 'undefined' &&
    !!import.meta.env.DEV
  )
}

export function createOperationId(): string {
  return crypto.randomUUID().slice(0, 8)
}

function makeLogger(prefix: string, level: number): Logger {
  let currentLevel = level

  function emitEvent(name: string, data: EventData): void {
    if (!shouldLog(1, currentLevel)) return
    // eslint-disable-next-line no-console
    console.info(formatMessage(prefix, name), data)
  }

  return {
    debug(message: string, ...args: unknown[]): void {
      if (shouldLog(0, currentLevel)) {
        // eslint-disable-next-line no-console
        console.log(formatMessage(prefix, message), ...args)
      }
    },
    info(message: string, ...args: unknown[]): void {
      if (shouldLog(1, currentLevel)) {
        // eslint-disable-next-line no-console
        console.info(formatMessage(prefix, message), ...args)
      }
    },
    warn(message: string, ...args: unknown[]): void {
      if (shouldLog(2, currentLevel)) {
        console.warn(formatMessage(prefix, message), ...args)
      }
    },
    error(message: string, ...args: unknown[]): void {
      if (shouldLog(3, currentLevel)) {
        console.error(formatMessage(prefix, message), ...args)
      }
    },
    event(name: string, data: EventData): void {
      emitEvent(name, data)
    },
    startEvent(name: string, operationId?: string): WideEvent {
      const startTime = Date.now()
      const eventData: EventData = {}
      if (operationId) {
        eventData.opId = operationId
      }
      if (isDev()) {
        eventData.env = 'development'
      }

      return {
        set(key: string, value: unknown): void {
          eventData[key] = value
        },
        merge(data: EventData): void {
          Object.assign(eventData, data)
        },
        success(extra?: EventData): void {
          eventData.outcome = 'success'
          eventData.duration_ms = Date.now() - startTime
          if (extra) Object.assign(eventData, extra)
          emitEvent(name, eventData)
        },
        failure(error: unknown, extra?: EventData): void {
          eventData.outcome = 'error'
          eventData.duration_ms = Date.now() - startTime
          if (error instanceof Error) {
            eventData.error = { message: error.message, name: error.name }
          } else {
            eventData.error = String(error)
          }
          if (extra) Object.assign(eventData, extra)
          if (shouldLog(3, currentLevel)) {
            console.error(formatMessage(prefix, name), eventData)
          } else {
            emitEvent(name, eventData)
          }
        },
      }
    },
    child(childPrefix: string): Logger {
      return makeLogger(prefix ? `${prefix}:${childPrefix}` : childPrefix, currentLevel)
    },
    setLevel(newLevel: number): void {
      currentLevel = newLevel
    },
  }
}

export function createLogger(module: string): Logger {
  return makeLogger(module, getDefaultLevel())
}
