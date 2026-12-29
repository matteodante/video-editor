import path from 'node:path'
import type { App } from 'electron'
import { installExampleProjects } from './example-projects'
import type { LiveLog } from './live-log'
import { WorkspaceFs } from './workspace-fs'

interface WorkspaceOptions {
  readonly scheme: string
  readonly appTitle: string
  readonly defaultWorkspace?: string
  readonly developmentExamples?: string
}

// Scripts and tests with an isolated workspace opt in explicitly.
export function resolveExamplesDir(env: NodeJS.ProcessEnv, bundled?: string): string | undefined {
  return env.EDITOR_EXAMPLES_DIR ?? (env.EDITOR_WORKSPACE ? undefined : bundled)
}

export async function openWorkspace(
  app: Pick<App, 'getPath' | 'isPackaged'>,
  options: WorkspaceOptions,
  log: Pick<LiveLog, 'write'>,
): Promise<WorkspaceFs> {
  const userDataDir = app.getPath('userData')
  const workspace = new WorkspaceFs({
    userDataDir,
    cacheDir: process.env.EDITOR_CACHE_DIR ?? path.join(app.getPath('appData'), `${options.scheme}-cache`),
    scheme: options.scheme,
    defaultWorkspace:
      options.defaultWorkspace ??
      process.env.EDITOR_WORKSPACE ??
      path.join(app.getPath('documents'), `${options.appTitle} Projects`),
  })
  const { activePath } = await workspace.ensureInitialized()
  const examplesDir = resolveExamplesDir(
    process.env,
    app.isPackaged ? path.join(process.resourcesPath, 'examples') : options.developmentExamples,
  )
  if (activePath && examplesDir) {
    workspace.trackBackgroundInit(
      installExampleProjects({ examplesDir, workspaceDir: activePath, userDataDir })
        .then((added) => {
          if (added.length > 0) log.write('main', 'examples.installed', { added })
        })
        .catch((error) => {
          log.write('main', 'examples.error', { message: String(error) }, 'warn')
        }),
    )
  }
  return workspace
}
