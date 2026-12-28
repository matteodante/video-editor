import type { App, BrowserWindow } from 'electron'

export interface SingleInstanceAppLike {
  requestSingleInstanceLock?: () => boolean
  quit: () => void
  on: (event: 'second-instance', listener: () => void) => void
}

export interface SingleInstanceWindowLike {
  isDestroyed: () => boolean
  isMinimized: () => boolean
  restore: () => void
  show?: () => void
  focus: () => void
}

/**
 * Automated/headless runs (`EDITOR_SMOKE`, `EDITOR_TEST`, custom `--user-data-dir`,
 * `EDITOR_USER_DATA`, or `EDITOR_ALLOW_MULTI_INSTANCE`) must never collide with an open app.
 */
export function shouldUseSingleInstanceLock(
  env: NodeJS.ProcessEnv = process.env,
  argv: readonly string[] = process.argv,
): boolean {
  if (
    env.EDITOR_SMOKE === '1' ||
    env.EDITOR_TEST === '1' ||
    env.EDITOR_ALLOW_MULTI_INSTANCE === '1'
  ) {
    return false
  }
  if (env.EDITOR_USER_DATA?.trim()) {
    return false
  }
  if (argv.some((arg) => arg === '--user-data-dir' || arg.startsWith('--user-data-dir='))) {
    return false
  }
  return true
}

export function focusExistingWindow(win: SingleInstanceWindowLike | null | undefined): void {
  if (!win || win.isDestroyed()) return
  if (win.isMinimized()) win.restore()
  win.show?.()
  win.focus()
}

export function acquireSingleInstanceLock(options: {
  readonly app: Pick<App, 'quit' | 'on'> & { requestSingleInstanceLock?: () => boolean }
  readonly getMainWindow: () => BrowserWindow | SingleInstanceWindowLike | null
  readonly env?: NodeJS.ProcessEnv
  readonly argv?: readonly string[]
}): boolean {
  if (!shouldUseSingleInstanceLock(options.env, options.argv)) {
    return true
  }
  if (typeof options.app.requestSingleInstanceLock !== 'function') {
    return true
  }
  const acquired = options.app.requestSingleInstanceLock()
  if (!acquired) {
    options.app.quit()
    return false
  }
  options.app.on('second-instance', () => {
    focusExistingWindow(options.getMainWindow())
  })
  return true
}
